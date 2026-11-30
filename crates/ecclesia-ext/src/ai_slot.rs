//! Strictly disabled-by-default optional AI / Local LLM / MCP extension slot.
//!
//! Ecclesia ships with [`AiSlotConfig::Disabled`] as the default and guarantees zero
//! network or subprocess activity unless the user explicitly opts in **and** both
//! [`EnterpriseAiPolicy`] and [`NetGate`] permit the configured provider.

use std::net::IpAddr;
use std::path::{Component, Path};

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Loopback hosts permitted for [`AiSlotConfig::LocalOllama`].
const LOOPBACK_HOSTS: &[&str] = &["localhost", "127.0.0.1", "[::1]"];

/// Shell interpreter executables disallowed as direct [`AiSlotConfig::LocalMcp`] targets.
const DISALLOWED_MCP_SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
    "wscript",
    "wscript.exe",
    "cscript",
    "cscript.exe",
    "mshta",
    "mshta.exe",
];

/// Raw secret prefixes rejected in [`AiSlotConfig::ByokProvider::key_ref`] so credentials
/// remain in the OS keychain rather than plaintext settings files.
const RAW_SECRET_PREFIXES: &[&str] = &["sk-", "sk_", "ghp_", "glpat-", "xoxb-", "AIza", "AKIA"];

/// Enterprise policy decision for an optional AI capability category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAllowance {
    /// Permitted when the user explicitly opts in.
    #[default]
    Allowed,
    /// Hard-blocked by enterprise policy regardless of user settings.
    Blocked,
}

/// Organization-level guardrails governing optional AI / LLM / MCP integrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct EnterpriseAiPolicy {
    /// Whether loopback local LLM providers (e.g., Ollama) may be enabled by the user.
    pub allow_local_llm: PolicyAllowance,
    /// Whether remote Bring-Your-Own-Key (BYOK) endpoints may be enabled by the user.
    pub allow_byok_remote: PolicyAllowance,
    /// Whether local stdio Model Context Protocol (MCP) servers may be enabled by the user.
    pub allow_local_mcp: PolicyAllowance,
}

impl EnterpriseAiPolicy {
    /// Creates the default enterprise policy (allows explicit user opt-in while staying disabled by default).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allow_local_llm: PolicyAllowance::Allowed,
            allow_byok_remote: PolicyAllowance::Allowed,
            allow_local_mcp: PolicyAllowance::Allowed,
        }
    }

    /// Creates a strict lockdown policy blocking every AI, local LLM, and MCP integration.
    #[must_use]
    pub const fn locked_down() -> Self {
        Self {
            allow_local_llm: PolicyAllowance::Blocked,
            allow_byok_remote: PolicyAllowance::Blocked,
            allow_local_mcp: PolicyAllowance::Blocked,
        }
    }

    /// Creates an air-gap-friendly policy permitting only local Ollama / local MCP and blocking remote BYOK.
    #[must_use]
    pub const fn local_only() -> Self {
        Self {
            allow_local_llm: PolicyAllowance::Allowed,
            allow_byok_remote: PolicyAllowance::Blocked,
            allow_local_mcp: PolicyAllowance::Allowed,
        }
    }
}

/// User configuration for the optional AI / Local LLM / MCP slot.
///
/// Defaults strictly to [`AiSlotConfig::Disabled`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AiSlotConfig {
    /// Completely disabled (the default); zero network or subprocess activity occurs.
    #[default]
    Disabled,
    /// Local loopback Ollama-compatible endpoint (works in Offline Mode on loopback only).
    LocalOllama {
        /// Loopback HTTP(S) base URL (e.g., `"http://127.0.0.1:11434"`).
        endpoint: String,
        /// Local model identifier (e.g., `"qwen2.5-coder:7b"`).
        model: String,
    },
    /// User-supplied Bring-Your-Own-Key provider referencing an OS keychain secret handle.
    ByokProvider {
        /// Provider API endpoint URL.
        endpoint: String,
        /// Model name requested from the provider.
        model: String,
        /// OS keychain lookup key (never a raw inline API secret).
        key_ref: String,
    },
    /// Local Model Context Protocol (MCP) subprocess communicated with over stdio.
    LocalMcp {
        /// Executable binary path or command name.
        command: String,
        /// Command-line arguments passed directly without shell interpolation.
        #[serde(default)]
        args: Vec<String>,
    },
}

/// Active provider kind returned in an [`AiSlotApproval`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiSlotKind {
    /// Local loopback Ollama-compatible LLM server.
    LocalOllama,
    /// Bring-Your-Own-Key remote API provider.
    ByokProvider,
    /// Local stdio MCP server process.
    LocalMcp,
}

/// Proof token returned by [`AiSlotGate::authorize`] confirming all checks passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSlotApproval {
    /// Authorized provider category.
    pub kind: AiSlotKind,
    /// Verified URL or executable target.
    pub target: String,
}

/// Errors returned when [`AiSlotGate`] refuses an AI / LLM / MCP invocation.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AiSlotError {
    /// The AI slot is disabled (the default); no network or process activity was attempted.
    #[error("AI extension slot is disabled; explicit opt-in is required")]
    Disabled,
    /// Enterprise policy prohibits this AI provider category.
    #[error("AI slot mode `{mode}` is blocked by enterprise policy")]
    BlockedByEnterprisePolicy {
        /// Policy-blocked mode name.
        mode: &'static str,
    },
    /// A `LocalOllama` configuration pointed at a non-loopback host.
    #[error("local Ollama endpoint `{endpoint}` must target a loopback host")]
    NonLoopbackLocalEndpoint {
        /// Rejected endpoint URL.
        endpoint: String,
    },
    /// The opt-in configuration was incomplete or contained unsafe values.
    #[error("invalid AI slot configuration: {reason}")]
    InvalidConfiguration {
        /// Human-readable validation failure reason.
        reason: String,
    },
    /// Outbound endpoint was rejected by [`NetGate`] (e.g., Offline Mode or allowlist).
    #[error("AI slot blocked by NetGate: {0}")]
    BlockedByNetGate(#[from] NetGateError),
}

/// Gatekeeper enforcing default-off posture, [`EnterpriseAiPolicy`], and [`NetGate`]
/// before any AI, local LLM, or MCP activity may occur.
#[derive(Debug, Clone)]
pub struct AiSlotGate {
    config: AiSlotConfig,
    net_gate: NetGate,
    policy: EnterpriseAiPolicy,
    byok_allowlist: Vec<String>,
}

impl AiSlotGate {
    /// Creates a new AI slot gate bound to `config`, `net_gate`, and `policy`.
    #[must_use]
    pub fn new(config: AiSlotConfig, net_gate: NetGate, policy: EnterpriseAiPolicy) -> Self {
        Self {
            config,
            net_gate,
            policy,
            byok_allowlist: Vec::new(),
        }
    }

    /// Creates a gate in the default [`AiSlotConfig::Disabled`] state.
    #[must_use]
    pub fn disabled(net_gate: NetGate) -> Self {
        Self::new(
            AiSlotConfig::Disabled,
            net_gate,
            EnterpriseAiPolicy::default(),
        )
    }

    /// Restricts [`AiSlotConfig::ByokProvider`] endpoints to an explicit domain allowlist.
    #[must_use]
    pub fn with_byok_allowlist(mut self, hosts: Vec<String>) -> Self {
        self.byok_allowlist = hosts;
        self
    }

    /// Returns the configured [`AiSlotConfig`].
    #[must_use]
    pub fn config(&self) -> &AiSlotConfig {
        &self.config
    }

    /// Returns the active [`EnterpriseAiPolicy`].
    #[must_use]
    pub const fn policy(&self) -> EnterpriseAiPolicy {
        self.policy
    }

    /// Returns `true` only when the user explicitly opted into a provider **and**
    /// enterprise policy allows that provider category.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        match &self.config {
            AiSlotConfig::Disabled => false,
            AiSlotConfig::LocalOllama { .. } => {
                self.policy.allow_local_llm == PolicyAllowance::Allowed
            }
            AiSlotConfig::ByokProvider { .. } => {
                self.policy.allow_byok_remote == PolicyAllowance::Allowed
            }
            AiSlotConfig::LocalMcp { .. } => {
                self.policy.allow_local_mcp == PolicyAllowance::Allowed
            }
        }
    }

    /// Authorizes an AI / LLM / MCP request, verifying explicit opt-in, enterprise policy,
    /// configuration hygiene, and [`NetGate`] constraints.
    ///
    /// When [`AiSlotConfig::Disabled`] is active, this method returns
    /// `Err(AiSlotError::Disabled)` immediately without invoking [`NetGate`] or any OS API.
    ///
    /// # Errors
    ///
    /// Returns [`AiSlotError`] if the slot is disabled, blocked by policy, misconfigured,
    /// or rejected by [`NetGate`].
    pub fn authorize(&self) -> Result<AiSlotApproval, AiSlotError> {
        match &self.config {
            AiSlotConfig::Disabled => Err(AiSlotError::Disabled),
            AiSlotConfig::LocalOllama { endpoint, model } => {
                if self.policy.allow_local_llm != PolicyAllowance::Allowed {
                    return Err(AiSlotError::BlockedByEnterprisePolicy {
                        mode: "local_ollama",
                    });
                }
                if model.trim().is_empty() {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "local Ollama model name must not be empty".to_owned(),
                    });
                }

                let checked = self
                    .net_gate
                    .check_url(endpoint, "ai:local_ollama", Some(LOOPBACK_HOSTS))
                    .map_err(|err| match err {
                        NetGateError::BlockedByAllowlist { .. } => {
                            AiSlotError::NonLoopbackLocalEndpoint {
                                endpoint: endpoint.clone(),
                            }
                        }
                        other => AiSlotError::BlockedByNetGate(other),
                    })?;

                if !matches!(checked.scheme(), "http" | "https") {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: format!(
                            "local Ollama endpoint must use http or https scheme, got `{}`",
                            checked.scheme()
                        ),
                    });
                }

                Ok(AiSlotApproval {
                    kind: AiSlotKind::LocalOllama,
                    target: checked.into(),
                })
            }
            AiSlotConfig::ByokProvider {
                endpoint,
                model,
                key_ref,
            } => {
                if self.policy.allow_byok_remote != PolicyAllowance::Allowed {
                    return Err(AiSlotError::BlockedByEnterprisePolicy {
                        mode: "byok_provider",
                    });
                }
                if model.trim().is_empty() {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "BYOK model name must not be empty".to_owned(),
                    });
                }
                let trimmed_key_ref = key_ref.trim();
                if trimmed_key_ref.is_empty() {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "BYOK key_ref must name an OS keychain entry".to_owned(),
                    });
                }
                if RAW_SECRET_PREFIXES
                    .iter()
                    .any(|prefix| trimmed_key_ref.starts_with(prefix))
                {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "BYOK key_ref appears to contain a raw inline API secret; store secrets in the OS keychain".to_owned(),
                    });
                }

                let allowlist_refs: Vec<&str> =
                    self.byok_allowlist.iter().map(String::as_str).collect();
                let allowlist_opt = if allowlist_refs.is_empty() {
                    None
                } else {
                    Some(allowlist_refs.as_slice())
                };

                let checked = self
                    .net_gate
                    .check_url(endpoint, "ai:byok", allowlist_opt)?;

                let is_loopback = checked.host_str().is_some_and(is_loopback_host);
                match checked.scheme() {
                    "https" => {}
                    "http" if is_loopback => {}
                    other => {
                        return Err(AiSlotError::InvalidConfiguration {
                            reason: format!(
                                "BYOK endpoint must use https (or http on loopback), got `{other}`"
                            ),
                        });
                    }
                }

                Ok(AiSlotApproval {
                    kind: AiSlotKind::ByokProvider,
                    target: checked.into(),
                })
            }
            AiSlotConfig::LocalMcp { command, args } => {
                if self.policy.allow_local_mcp != PolicyAllowance::Allowed {
                    return Err(AiSlotError::BlockedByEnterprisePolicy { mode: "local_mcp" });
                }
                let trimmed_cmd = command.trim();
                if trimmed_cmd.is_empty() {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "local MCP command must not be empty".to_owned(),
                    });
                }
                if trimmed_cmd.starts_with('-')
                    || trimmed_cmd.chars().any(|c| {
                        c.is_control()
                            || matches!(
                                c,
                                ';' | '|'
                                    | '&'
                                    | '`'
                                    | '$'
                                    | '>'
                                    | '<'
                                    | '('
                                    | ')'
                                    | '{'
                                    | '}'
                                    | '\''
                                    | '"'
                                    | '!'
                                    | '*'
                                    | '?'
                            )
                    })
                {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "local MCP command contains forbidden shell metacharacters or unsafe prefix"
                            .to_owned(),
                    });
                }
                let cmd_path = Path::new(trimmed_cmd);
                if cmd_path
                    .components()
                    .any(|comp| matches!(comp, Component::ParentDir))
                {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "local MCP command path must not contain `..` traversal".to_owned(),
                    });
                }
                if let Some(bin_name) = cmd_path.file_name().and_then(|n| n.to_str())
                    && DISALLOWED_MCP_SHELLS
                        .iter()
                        .any(|shell| bin_name.eq_ignore_ascii_case(shell))
                {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: format!(
                            "local MCP command `{bin_name}` must invoke an MCP server directly rather than a shell interpreter"
                        ),
                    });
                }
                if args.iter().any(|arg| arg.contains('\0')) {
                    return Err(AiSlotError::InvalidConfiguration {
                        reason: "local MCP argument contains a NUL byte".to_owned(),
                    });
                }

                Ok(AiSlotApproval {
                    kind: AiSlotKind::LocalMcp,
                    target: trimmed_cmd.to_owned(),
                })
            }
        }
    }
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::NetworkMode;

    #[test]
    fn default_config_is_disabled_with_zero_network_activity() {
        assert_eq!(AiSlotConfig::default(), AiSlotConfig::Disabled);

        let net_gate = NetGate::new(NetworkMode::Online);
        let gate = AiSlotGate::disabled(net_gate.clone());
        assert!(!gate.is_enabled());
        assert_eq!(gate.authorize(), Err(AiSlotError::Disabled));
        assert!(
            net_gate.recent_activity().is_empty(),
            "disabled AI slot must record zero NetGate activity"
        );
    }

    #[test]
    fn local_ollama_allows_loopback_even_in_offline_mode_and_blocks_remote() {
        let net_gate = NetGate::new(NetworkMode::Offline);
        let local = AiSlotGate::new(
            AiSlotConfig::LocalOllama {
                endpoint: "http://127.0.0.1:11434".to_owned(),
                model: "qwen2.5-coder:7b".to_owned(),
            },
            net_gate.clone(),
            EnterpriseAiPolicy::local_only(),
        );
        assert!(local.is_enabled());
        let approval = local.authorize().unwrap();
        assert_eq!(approval.kind, AiSlotKind::LocalOllama);

        let online_gate = NetGate::new(NetworkMode::Online);
        let remote = AiSlotGate::new(
            AiSlotConfig::LocalOllama {
                endpoint: "https://remote.example.com".to_owned(),
                model: "llama3".to_owned(),
            },
            online_gate,
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            remote.authorize(),
            Err(AiSlotError::NonLoopbackLocalEndpoint { .. })
        ));
    }

    #[test]
    fn byok_enforces_offline_mode_enterprise_policy_and_keychain_refs() {
        let net_gate = NetGate::new(NetworkMode::Offline);
        let byok = AiSlotGate::new(
            AiSlotConfig::ByokProvider {
                endpoint: "https://api.example.com/v1/chat".to_owned(),
                model: "model-x".to_owned(),
                key_ref: "ecclesia.byok.primary".to_owned(),
            },
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            byok.authorize(),
            Err(AiSlotError::BlockedByNetGate(
                NetGateError::BlockedOffline { .. }
            ))
        ));

        net_gate.set_mode(NetworkMode::Online);
        assert!(byok.authorize().is_ok());

        let locked = AiSlotGate::new(
            byok.config().clone(),
            net_gate.clone(),
            EnterpriseAiPolicy::locked_down(),
        );
        assert!(!locked.is_enabled());
        assert!(matches!(
            locked.authorize(),
            Err(AiSlotError::BlockedByEnterprisePolicy { .. })
        ));

        let raw_secret = AiSlotGate::new(
            AiSlotConfig::ByokProvider {
                endpoint: "https://api.example.com/v1/chat".to_owned(),
                model: "model-x".to_owned(),
                key_ref: "sk-live-secret".to_owned(),
            },
            net_gate,
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            raw_secret.authorize(),
            Err(AiSlotError::InvalidConfiguration { .. })
        ));
    }

    #[test]
    fn local_mcp_validates_command_and_respects_policy() {
        let gate = AiSlotGate::new(
            AiSlotConfig::LocalMcp {
                command: "mcp-rust-analyzer".to_owned(),
                args: vec!["--stdio".to_owned()],
            },
            NetGate::new(NetworkMode::Offline),
            EnterpriseAiPolicy::local_only(),
        );
        assert!(gate.is_enabled());
        assert_eq!(
            gate.authorize().unwrap(),
            AiSlotApproval {
                kind: AiSlotKind::LocalMcp,
                target: "mcp-rust-analyzer".to_owned(),
            }
        );

        let unsafe_cmd = AiSlotGate::new(
            AiSlotConfig::LocalMcp {
                command: "mcp; rm -rf /".to_owned(),
                args: Vec::new(),
            },
            NetGate::new(NetworkMode::Offline),
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            unsafe_cmd.authorize(),
            Err(AiSlotError::InvalidConfiguration { .. })
        ));
    }

    #[test]
    fn enforces_http_https_schemes_and_rejects_shell_mcp_commands() {
        let net_gate = NetGate::new(NetworkMode::Online);

        let bad_ollama = AiSlotGate::new(
            AiSlotConfig::LocalOllama {
                endpoint: "ssh://127.0.0.1:11434".to_owned(),
                model: "llama3".to_owned(),
            },
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            bad_ollama.authorize(),
            Err(AiSlotError::InvalidConfiguration { .. })
        ));

        // Remote BYOK must use https (cleartext http rejected).
        let cleartext_byok = AiSlotGate::new(
            AiSlotConfig::ByokProvider {
                endpoint: "http://api.example.com/v1".to_owned(),
                model: "m".to_owned(),
                key_ref: "ecclesia.byok".to_owned(),
            },
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );
        assert!(matches!(
            cleartext_byok.authorize(),
            Err(AiSlotError::InvalidConfiguration { .. })
        ));

        // Loopback BYOK permits http.
        let local_byok = AiSlotGate::new(
            AiSlotConfig::ByokProvider {
                endpoint: "http://127.0.0.1:8080/v1".to_owned(),
                model: "m".to_owned(),
                key_ref: "ecclesia.byok".to_owned(),
            },
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );
        assert!(local_byok.authorize().is_ok());

        for bad_cmd in ["/bin/sh", "cmd.exe", "powershell.exe", "../evil", "-x"] {
            let mcp = AiSlotGate::new(
                AiSlotConfig::LocalMcp {
                    command: bad_cmd.to_owned(),
                    args: Vec::new(),
                },
                net_gate.clone(),
                EnterpriseAiPolicy::default(),
            );
            assert!(
                matches!(
                    mcp.authorize(),
                    Err(AiSlotError::InvalidConfiguration { .. })
                ),
                "expected MCP command `{bad_cmd}` to be rejected"
            );
        }
    }
}
