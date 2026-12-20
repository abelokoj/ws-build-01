//! Remote workspace engine for Ecclesia Editor (SSH, WSL2, and DevContainers).
//!
//! Provides:
//! - [`protocol`]: Versioned binary-framed JSON multiplexed RPC envelopes, request/response
//!   types, and session-token [`ReconnectState`] with capped exponential backoff.
//! - [`ssh`]: `ssh://` target parsing, `~/.ssh/config`-respecting multiplexed OpenSSH CLI
//!   argument construction, and [`ecclesia_net::NetGate`] Offline Mode enforcement.
//! - [`wsl`]: UTF-16LE/UTF-8 `wsl -l -v` parsing, bidirectional Windows/WSL path conversion,
//!   and WSL stdio bridge CLI arguments.
//! - [`devcontainer`]: JSONC-tolerant `.devcontainer/devcontainer.json` parsing and Docker
//!   attach CLI argument construction.

#![forbid(unsafe_code)]

pub mod devcontainer;
pub mod protocol;
pub mod ssh;
pub mod wsl;

pub use devcontainer::{
    CommandEntry, DEFAULT_DEVCONTAINER_WORKSPACE, DevContainerBuild, DevContainerError,
    DevContainerSpec, DockerComposeFiles, LifecycleCommand, MountSpec, PortSpec,
    build_docker_attach_args, strip_jsonc,
};
pub use protocol::{
    DEFAULT_BASE_BACKOFF_MS, DEFAULT_MAX_BACKOFF_MS, DEFAULT_MAX_RECONNECT_ATTEMPTS,
    HiddenFilesPolicy, MAX_REMOTE_FRAME_BYTES, ParentDirPolicy, ProtocolError,
    REMOTE_FRAME_HEADER_LEN, REMOTE_FRAME_MAGIC, REMOTE_PROTOCOL_VERSION, ReconnectPhase,
    ReconnectState, RemoteDirEntry, RemoteEntryKind, RemoteErrorCode, RemoteRequest,
    RemoteResponse, RemoteSearchMatch, RemoteTarget, ResultCompleteness, RpcEnvelope,
    SearchCaseMode,
};
pub use ssh::{
    DEFAULT_SSH_PORT, SshError, SshTarget, build_ssh_command_args,
    build_ssh_command_args_with_gate, check_proxy_jump_allowed, check_remote_allowed,
    check_ssh_allowed, check_ssh_with_proxy_jump_allowed,
};
pub use wsl::{
    WslDistro, WslError, WslState, build_wsl_bridge_args, decode_wsl_output,
    parse_wsl_list_verbose, parse_wsl_list_verbose_bytes, windows_to_wsl_path, wsl_to_windows_path,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::{NetGate, NetGateError, NetworkMode};

    #[test]
    fn rpc_frame_roundtrip_and_version_guard() {
        let req = RpcEnvelope::new(
            42,
            Some("sess-abc-123".to_owned()),
            RemoteRequest::WriteFile {
                path: "/home/dev/main.rs".to_owned(),
                contents_base64: "Zm4gbWFpbigpIHt9".to_owned(),
                parent_dirs: ParentDirPolicy::CreateMissing,
            },
        );
        let mut frame = req.encode_frame().unwrap();
        let (decoded, consumed) = RpcEnvelope::<RemoteRequest>::decode_frame(&frame).unwrap();
        assert_eq!(consumed, frame.len());
        assert_eq!(decoded, req);

        // Tamper version field to trigger UnsupportedVersion.
        frame[4..8].copy_from_slice(&99u32.to_be_bytes());
        assert!(matches!(
            RpcEnvelope::<RemoteRequest>::decode_frame(&frame),
            Err(ProtocolError::UnsupportedVersion {
                found: 99,
                expected: REMOTE_PROTOCOL_VERSION
            })
        ));
    }

    #[test]
    fn reconnect_state_backoff_and_session_resume() {
        let target = RemoteTarget::Ssh {
            user: Some("dev".to_owned()),
            host: "build.example.com".to_owned(),
            port: Some(2222),
            path: "/srv/app".to_owned(),
        };
        let mut state = ReconnectState::new(target, "tok-999").with_policy(3, 100, 350);
        state.mark_connected();
        state.record_ack(17);
        state.record_ack(12); // Out-of-order lower ack must not regress watermark.
        assert_eq!(state.last_acked_seq(), 17);

        assert_eq!(
            state.on_disconnect(),
            ReconnectPhase::Reconnecting {
                attempt: 1,
                backoff_ms: 100
            }
        );
        assert_eq!(
            state.on_disconnect(),
            ReconnectPhase::Reconnecting {
                attempt: 2,
                backoff_ms: 200
            }
        );
        assert_eq!(
            state.on_disconnect(),
            ReconnectPhase::Reconnecting {
                attempt: 3,
                backoff_ms: 350
            }
        );
        assert_eq!(state.on_disconnect(), ReconnectPhase::Exhausted);

        assert_eq!(
            state.build_resume_request(),
            RemoteRequest::ResumeSession {
                session_token: "tok-999".to_owned(),
                last_seen_seq: 17,
            }
        );
    }

    #[test]
    fn ssh_uri_parse_args_and_netgate_offline_enforcement() {
        let target = SshTarget::parse("ssh://user@host:2222/home/dev/proj").unwrap();
        assert_eq!(target.user.as_deref(), Some("user"));
        assert_eq!(target.host, "host");
        assert_eq!(target.port, Some(2222));
        assert_eq!(target.path, "/home/dev/proj");
        assert_eq!(target.to_uri(), "ssh://user@host:2222/home/dev/proj");

        let args = build_ssh_command_args(&target, Some("/tmp/ecclesia-%C"), Some("bastion.corp"))
            .unwrap();
        assert!(args.windows(2).any(|w| w == ["-o", "ControlMaster=auto"]));
        assert!(args.windows(2).any(|w| w == ["-o", "ControlPersist=10m"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["-o", "ControlPath=/tmp/ecclesia-%C"])
        );
        assert!(args.windows(2).any(|w| w == ["-J", "bastion.corp"]));
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]));
        assert_eq!(args.last().map(String::as_str), Some("user@host"));
        assert!(!args.iter().any(|a| a == "-F"));

        // Reject option injection via leading `-`.
        assert!(SshTarget::parse("ssh://-oProxyCommand=evil/proj").is_err());

        // Offline Mode blocks external SSH targets but permits loopback SSH and local WSL.
        let offline_gate = NetGate::new(NetworkMode::Offline);
        let remote_external = target.into_remote_target();
        assert!(matches!(
            check_remote_allowed(&remote_external, &offline_gate),
            Err(SshError::Gate(NetGateError::BlockedOffline { .. }))
        ));

        let local_ssh = SshTarget::parse("ssh://dev@[::1]:2222/work").unwrap();
        assert!(check_ssh_allowed(&local_ssh, &offline_gate).is_ok());

        let wsl_target = RemoteTarget::Wsl {
            distro: "Ubuntu-24.04".to_owned(),
            path: "/home/dev/app".to_owned(),
        };
        assert!(check_remote_allowed(&wsl_target, &offline_gate).is_ok());

        // Reject unsafe characters in host, user, and ProxyJump.
        assert!(SshTarget::parse("ssh://127.0.0.1?evil/proj").is_err());
        assert!(SshTarget::parse("ssh://host%n/proj").is_err());
        assert!(SshTarget::parse("ssh://user;id@host/proj").is_err());
        assert!(build_ssh_command_args(&local_ssh, None, Some("bastion;id")).is_err());
        assert!(build_ssh_command_args(&local_ssh, None, Some("bastion?x")).is_err());

        // ProxyJump hops are validated through NetGate.
        assert!(matches!(
            check_ssh_with_proxy_jump_allowed(&local_ssh, Some("bastion.corp"), &offline_gate),
            Err(SshError::Gate(NetGateError::BlockedOffline { .. }))
        ));

        // Offline SSH args harden against ~/.ssh/config ProxyCommand / ProxyJump pivoting.
        let offline_args =
            build_ssh_command_args_with_gate(&local_ssh, None, None, &offline_gate).unwrap();
        assert!(offline_args.windows(2).any(|w| w == ["-F", "none"]));
        assert!(
            offline_args
                .windows(2)
                .any(|w| w == ["-o", "ProxyCommand=none"])
        );
        assert!(
            offline_args
                .windows(2)
                .any(|w| w == ["-o", "ProxyJump=none"])
        );
    }

    #[test]
    fn wsl_rejects_dot_distros_and_traversal_or_backslash_paths() {
        assert!(matches!(
            wsl_to_windows_path(".", "/home/dev"),
            Err(WslError::InvalidDistro(_))
        ));
        assert!(matches!(
            wsl_to_windows_path("..", "/home/dev"),
            Err(WslError::InvalidDistro(_))
        ));
        assert!(matches!(
            wsl_to_windows_path("Ubuntu", "/home/dev/../../etc/passwd"),
            Err(WslError::InvalidWslPath(_))
        ));
        assert!(matches!(
            wsl_to_windows_path("Ubuntu", "/home/dev\\..\\other"),
            Err(WslError::InvalidWslPath(_))
        ));
    }

    #[test]
    fn wsl_list_utf16_and_path_roundtrips() {
        let text = "  NAME            STATE           VERSION\r\n* Ubuntu-24.04    Running         2\r\n  Debian          Stopped         2\r\n";
        let mut utf16_bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }

        let distros = parse_wsl_list_verbose_bytes(&utf16_bytes);
        assert_eq!(distros.len(), 2);
        assert_eq!(
            distros[0],
            WslDistro {
                name: "Ubuntu-24.04".to_owned(),
                state: WslState::Running,
                version: 2,
                is_default: true,
            }
        );
        assert_eq!(
            distros[1],
            WslDistro {
                name: "Debian".to_owned(),
                state: WslState::Stopped,
                version: 2,
                is_default: false,
            }
        );

        assert_eq!(
            windows_to_wsl_path(r"C:\Projects\SampleWorkspace").unwrap(),
            "/mnt/c/Projects/SampleWorkspace"
        );
        assert_eq!(
            windows_to_wsl_path(r"\\wsl.localhost\Ubuntu-24.04\home\dev\proj").unwrap(),
            "/home/dev/proj"
        );
        assert_eq!(
            wsl_to_windows_path("Ubuntu-24.04", "/mnt/c/Projects/demo").unwrap(),
            r"C:\Projects\demo"
        );
        assert_eq!(
            wsl_to_windows_path("Ubuntu-24.04", "/home/dev/proj").unwrap(),
            r"\\wsl.localhost\Ubuntu-24.04\home\dev\proj"
        );

        let args = build_wsl_bridge_args("Ubuntu-24.04", Some("/home/dev/proj")).unwrap();
        assert_eq!(
            args,
            vec![
                "-d",
                "Ubuntu-24.04",
                "--cd",
                "/home/dev/proj",
                "--",
                "ecclesia-remote-agent",
                "--stdio",
            ]
        );
    }

    #[test]
    fn devcontainer_jsonc_parser_and_docker_attach_args() {
        let jsonc = r#"{
            // Main Rust devcontainer
            "name": "Ecclesia Rust",
            "image": "mcr.microsoft.com/devcontainers/rust:1",
            /* Build override with trailing comma */
            "build": {
                "dockerfile": "Dockerfile",
                "context": "..",
                "args": {
                    "VARIANT": "bookworm",
                },
            },
            "workspaceFolder": "/workspaces/ecclesia",
            "forwardPorts": [8080, "5432:5432",],
            "mounts": [
                "source=cargo-cache,target=/usr/local/cargo,type=volume",
            ],
            "postCreateCommand": "cargo --version // keep inside string",
            "remoteUser": "devuser",
            "features": {
                "ghcr.io/devcontainers/features/git:1": {},
            },
        }"#;

        let spec = DevContainerSpec::parse_jsonc(jsonc).unwrap();
        assert_eq!(spec.name.as_deref(), Some("Ecclesia Rust"));
        assert_eq!(
            spec.image.as_deref(),
            Some("mcr.microsoft.com/devcontainers/rust:1")
        );
        assert_eq!(spec.effective_workspace_folder(), "/workspaces/ecclesia");
        assert_eq!(spec.forward_ports.len(), 2);
        assert_eq!(spec.mounts.len(), 1);
        assert_eq!(
            spec.post_create_command,
            Some(LifecycleCommand::Shell(
                "cargo --version // keep inside string".to_owned()
            ))
        );
        assert_eq!(spec.remote_user.as_deref(), Some("devuser"));
        assert!(
            spec.features
                .contains_key("ghcr.io/devcontainers/features/git:1")
        );

        let args = build_docker_attach_args(
            "abc123def456",
            spec.effective_workspace_folder(),
            spec.remote_user.as_deref(),
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                "exec",
                "-i",
                "-w",
                "/workspaces/ecclesia",
                "-u",
                "devuser",
                "abc123def456",
                "ecclesia-remote-agent",
                "--stdio",
            ]
        );
    }
}
