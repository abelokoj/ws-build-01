//! Debug Adapter Protocol (DAP) framing, breakpoint/logpoint engine, variable inspector,
//! Memory View bridge, and JSONC `launch.json` support for Ecclesia Editor.

pub mod breakpoints;
pub mod inspector;
pub mod launch;
pub mod protocol;

pub use breakpoints::{
    Breakpoint, BreakpointId, BreakpointKind, BreakpointState, BreakpointStore, ToggleOutcome,
    extract_logpoint_expressions, interpolate_logpoint, interpolate_logpoint_map,
};
pub use inspector::{
    DebugVariable, DisplayRadix, MemoryRangeRequest, StackFrame, format_integer_radix,
};
pub use launch::{
    LaunchConfig, LaunchError, LaunchFile, LaunchRequestKind, VariableContext,
    discover_launch_file, parse_launch_json, read_launch_file, strip_jsonc,
};
pub use protocol::{
    DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_PAYLOAD_BYTES, DapEvent, DapFrameDecoder, DapMessage,
    DapProtocolError, DapRequest, DapResponse, DapTransport, encode_dap_frame,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use ecclesia_net::{NetGate, NetGateError, NetworkMode};
    use serde_json::json;

    #[test]
    fn dap_framing_roundtrips_request_response_event_with_partial_chunks() {
        let req = DapMessage::request(1, "initialize", Some(json!({ "adapterID": "codelldb" })));
        let resp = DapMessage::response_ok(
            2,
            1,
            "initialize",
            Some(json!({ "supportsReadMemoryRequest": true })),
        );
        let ev = DapMessage::event(
            3,
            "stopped",
            Some(json!({ "reason": "breakpoint", "threadId": 1 })),
        );

        let mut wire = Vec::new();
        wire.extend_from_slice(&encode_dap_frame(&req).unwrap());
        wire.extend_from_slice(&encode_dap_frame(&resp).unwrap());
        wire.extend_from_slice(&encode_dap_frame(&ev).unwrap());

        let mut decoder = DapFrameDecoder::new();
        let mut received = Vec::new();
        for chunk in wire.chunks(7) {
            for res in decoder.push(chunk) {
                received.push(res.unwrap());
            }
        }
        assert_eq!(received, vec![req, resp, ev]);
        assert_eq!(decoder.pending_bytes(), 0);
    }

    #[test]
    fn dap_tcp_transport_enforces_netgate_offline_mode() {
        let offline = NetGate::new(NetworkMode::Offline);
        let online = NetGate::new(NetworkMode::Online);

        let stdio = DapTransport::Stdio {
            command: "codelldb".to_owned(),
            args: Vec::new(),
        };
        assert!(stdio.validate(&offline).is_ok());

        let unix = DapTransport::UnixSocket(PathBuf::from("/tmp/dap.sock"));
        assert!(unix.validate(&offline).is_ok());

        let local_v4 = DapTransport::Tcp {
            host: "127.0.0.1".to_owned(),
            port: 13000,
        };
        let local_v6 = DapTransport::Tcp {
            host: "::1".to_owned(),
            port: 13000,
        };
        let localhost = DapTransport::Tcp {
            host: "localhost".to_owned(),
            port: 13000,
        };
        assert!(local_v4.validate(&offline).is_ok());
        assert!(local_v6.validate(&offline).is_ok());
        assert!(localhost.validate(&offline).is_ok());

        let remote_ip = DapTransport::Tcp {
            host: "198.51.100.10".to_owned(),
            port: 5678,
        };
        assert!(matches!(
            remote_ip.validate(&offline),
            Err(DapProtocolError::NetworkBlocked(
                NetGateError::BlockedOffline { .. }
            ))
        ));
        assert!(remote_ip.validate(&online).is_ok());

        let remote_host = DapTransport::Tcp {
            host: "debug.example.com".to_owned(),
            port: 5678,
        };
        assert!(matches!(
            remote_host.validate(&offline),
            Err(DapProtocolError::NetworkBlocked(
                NetGateError::BlockedOffline { .. }
            ))
        ));
        assert!(remote_host.validate(&online).is_ok());
    }

    #[test]
    fn breakpoint_store_supports_all_six_kinds_toggle_and_enable_disable() {
        let mut store = BreakpointStore::new();
        let main_rs = PathBuf::from("src/main.rs");

        let line_id = store.add_line(&main_rs, 12);
        let cond_id = store.add(
            Some(main_rs.clone()),
            Some(25),
            BreakpointKind::Conditional("count > 10".to_owned()),
        );
        let hit_id = store.add(
            Some(main_rs.clone()),
            Some(30),
            BreakpointKind::HitCount(">= 3".to_owned()),
        );
        let log_id = store.add(
            Some(main_rs.clone()),
            Some(42),
            BreakpointKind::Logpoint("item={item}, len={items.len()}".to_owned()),
        );
        let fn_id = store.add(
            None,
            None,
            BreakpointKind::Function("parse_frame".to_owned()),
        );
        let watch_id = store.add(
            None,
            None,
            BreakpointKind::DataWatch("*0x7ffde400".to_owned()),
        );

        assert_eq!(store.len(), 6);
        assert_eq!(store.for_file(Path::new("src/main.rs")).len(), 4);
        assert_eq!(store.function_breakpoints().len(), 1);
        assert_eq!(store.data_watch_breakpoints().len(), 1);
        assert_eq!(
            store.get(fn_id).unwrap().kind,
            BreakpointKind::Function("parse_frame".to_owned())
        );
        assert_eq!(
            store.get(watch_id).unwrap().kind,
            BreakpointKind::DataWatch("*0x7ffde400".to_owned())
        );

        assert!(store.disable(cond_id));
        assert_eq!(store.enabled_for_file(Path::new("src/main.rs")).len(), 3);
        assert!(store.enable(cond_id));
        assert_eq!(store.enabled_for_file(Path::new("src/main.rs")).len(), 4);

        // Toggling existing line 12 removes it; toggling again re-adds it.
        assert!(matches!(
            store.toggle_line(&main_rs, 12),
            ToggleOutcome::Removed(bp) if bp.id == line_id
        ));
        assert!(matches!(
            store.toggle_line(&main_rs, 12),
            ToggleOutcome::Added(_)
        ));

        assert!(store.remove(hit_id).is_some());
        assert!(store.get(log_id).is_some());
    }

    #[test]
    fn logpoint_template_interpolation_handles_expressions_escapes_and_errors() {
        let template =
            "User {{id}}={user.id}, count={items.len()}, missing={unknown}, raw={Point { x: 1 }}";
        let exprs = extract_logpoint_expressions(template);
        assert_eq!(
            exprs,
            vec!["user.id", "items.len()", "unknown", "Point { x: 1 }"]
        );

        let mut values = BTreeMap::new();
        values.insert("user.id".to_owned(), "42".to_owned());
        values.insert("items.len()".to_owned(), "7".to_owned());
        values.insert("Point { x: 1 }".to_owned(), "Point(1)".to_owned());

        let rendered = interpolate_logpoint_map(template, &values);
        assert_eq!(
            rendered,
            "User {id}=42, count=7, missing=<error: undefined `unknown`>, raw=Point(1)"
        );
    }

    #[test]
    fn inspector_radix_formatting_and_memory_view_bridge() {
        assert_eq!(format_integer_radix(42, DisplayRadix::Decimal), "42");
        assert_eq!(format_integer_radix(42, DisplayRadix::Hex), "0x2a");
        assert_eq!(format_integer_radix(42, DisplayRadix::Octal), "0o52");
        assert_eq!(format_integer_radix(42, DisplayRadix::Binary), "0b101010");

        assert_eq!(format_integer_radix(-255, DisplayRadix::Hex), "-0xff");
        assert_eq!(format_integer_radix(0, DisplayRadix::Binary), "0b0");
        assert_eq!(
            format_integer_radix(i128::MIN, DisplayRadix::Hex),
            "-0x80000000000000000000000000000000"
        );

        let var = DebugVariable {
            name: "buffer_ptr".to_owned(),
            value: "4096".to_owned(),
            type_name: Some("*const u8".to_owned()),
            variables_reference: 0,
            memory_reference: Some("0x00007ffde400".to_owned()),
            evaluate_name: Some("buffer_ptr".to_owned()),
            integer_value: Some(4096),
        };
        assert!(!var.is_expandable());
        assert_eq!(var.formatted_value(DisplayRadix::Hex), "0x1000");

        let mem_req = MemoryRangeRequest::from_variable(&var, 256).unwrap();
        assert_eq!(
            mem_req.to_dap_arguments(),
            json!({
                "memoryReference": "0x00007ffde400",
                "offset": 0,
                "count": 256,
            })
        );
    }

    #[test]
    fn jsonc_launch_file_parsing_and_variable_expansion() {
        let jsonc = r#"
        {
            // Ecclesia & VSCode compatible launch configuration
            "version": "0.2.0",
            "configurations": [
                {
                    /* Block comment with trailing commas below */
                    "name": "Debug Ecclesia",
                    "type": "codelldb",
                    "request": "launch",
                    "program": "${workspaceFolder}/target/debug/${fileBasenameNoExtension}",
                    "args": ["--file", "${file}", "--name", "${fileBasename}", "https://example.com//keep"],
                    "cwd": "${workspaceFolder}",
                    "env": {
                        "RUST_LOG": "${env:TEST_LOG_LEVEL}",
                        "UNSET_INHERITED": null,
                    },
                    "stopOnEntry": true,
                },
            ],
        }
        "#;

        let launch_file = parse_launch_json(jsonc).unwrap();
        assert_eq!(launch_file.version.as_deref(), Some("0.2.0"));
        assert_eq!(launch_file.configurations.len(), 1);

        let ctx = VariableContext::new("/workspace/ecclesia")
            .with_file("/workspace/ecclesia/src/main.rs")
            .with_env("TEST_LOG_LEVEL", "debug");

        let expanded = ctx.expand_config(&launch_file.configurations[0]);
        assert_eq!(expanded.name, "Debug Ecclesia");
        assert_eq!(expanded.adapter_type, "codelldb");
        assert_eq!(expanded.request, LaunchRequestKind::Launch);
        assert_eq!(
            expanded.program.as_deref(),
            Some("/workspace/ecclesia/target/debug/main")
        );
        assert_eq!(
            expanded.args,
            vec![
                "--file",
                "/workspace/ecclesia/src/main.rs",
                "--name",
                "main.rs",
                "https://example.com//keep",
            ]
        );
        assert_eq!(expanded.cwd.as_deref(), Some("/workspace/ecclesia"));
        assert_eq!(
            expanded.env.get("RUST_LOG").and_then(|v| v.as_deref()),
            Some("debug")
        );
        assert_eq!(expanded.env.get("UNSET_INHERITED"), Some(&None));
        assert!(expanded.stop_on_entry);
    }

    #[test]
    fn dap_decoder_hardening_and_tcp_delimiter_rejection() {
        let mut decoder = DapFrameDecoder::with_max_payload(64);
        let follow = DapMessage::event(9, "terminated", None);
        let follow_wire = encode_dap_frame(&follow).unwrap();

        // Oversized payload is drained across chunks without desynchronizing the next message.
        let mut first_chunk = b"Content-Length: 80\r\n\r\n".to_vec();
        first_chunk.extend_from_slice(&[b'A'; 30]);
        let r1 = decoder.push(&first_chunk);
        assert!(matches!(
            r1.first(),
            Some(Err(DapProtocolError::PayloadTooLarge {
                length: 80,
                limit: 64
            }))
        ));
        let mut rest = vec![b'B'; 50];
        rest.extend_from_slice(&follow_wire);
        let r2 = decoder.push(&rest);
        assert_eq!(r2.len(), 1);
        assert_eq!(r2[0].as_ref().unwrap(), &follow);

        // Headerless noise exceeding DEFAULT_MAX_HEADER_BYTES is bounded.
        let noise = vec![b'X'; DEFAULT_MAX_HEADER_BYTES + 512];
        let r_noise = decoder.push(&noise);
        assert!(matches!(
            r_noise.first(),
            Some(Err(DapProtocolError::InvalidHeader(_)))
        ));
        assert!(decoder.pending_bytes() <= DEFAULT_MAX_HEADER_BYTES);

        // Duplicate Content-Length and signed `+10` are rejected.
        decoder.clear();
        let dup = decoder.push(b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}");
        assert!(matches!(
            dup.first(),
            Some(Err(DapProtocolError::InvalidHeader(_)))
        ));
        decoder.clear();
        let signed = decoder.push(b"Content-Length: +2\r\n\r\n{}");
        assert!(matches!(
            signed.first(),
            Some(Err(DapProtocolError::InvalidHeader(_)))
        ));

        // TCP host validation rejects whitespace and URL delimiters before formatting synthetic URL.
        let online = NetGate::new(NetworkMode::Online);
        for bad_host in [
            "127.0.0.1@evil.com",
            "evil.com/path",
            "evil.com?q=1",
            "evil.com#frag",
            "evil.com:9999",
            "bad host",
            "evil\\host",
            "[not-an-ip",
            "evil]host",
        ] {
            let transport = DapTransport::Tcp {
                host: bad_host.to_owned(),
                port: 5678,
            };
            assert!(
                matches!(
                    transport.validate(&online),
                    Err(DapProtocolError::InvalidTcpTarget { .. })
                ),
                "expected InvalidTcpTarget for `{bad_host}`"
            );
        }
    }
}
