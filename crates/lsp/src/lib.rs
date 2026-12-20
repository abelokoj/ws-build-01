//! LSP 3.17/3.18 client protocol, multi-server multiplexer, managed toolchain registry,
//! and multi-stage formatter pipeline for Ecclesia Editor.

pub mod client;
pub mod codec;
pub mod toolchain;

pub use client::{
    AttachedServer, CodeAction, CodeActionKind, CompletionItem, CompletionItemKind, DiagnosticCode,
    DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag, InlayHint, InlayHintKind,
    InlayHintLabel, InlayHintLabelPart, InlineCompletionItem, InlineInsertText, InsertTextFormat,
    LspCommand, LspDiagnostic, LspLocation, LspPosition, LspRange, MarkupContent, MarkupKind,
    MarkupOrString, MultiServerHub, PositionEncodingKind, SemanticToken, ServerCapabilities,
    ServerState, StringValue, TextDocumentEdit, TextDocumentSyncKind, TextEdit, WorkspaceEdit,
    decode_semantic_tokens,
};
pub use codec::{
    CodecError, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_PAYLOAD_BYTES, FrameDecoder, JSONRPC_VERSION,
    RpcError, RpcId, RpcMessage, RpcNotification, RpcRequest, RpcResponse, encode_frame,
    error_codes,
};
pub use toolchain::{
    BUILTIN_TOOLCHAINS, ChecksumVerification, FiletypeChain, FormatterPipeline, FormatterStep,
    InjectedBlock, PipelineStageKind, PlannedInvocation, StopPolicy, ToolchainError, ToolchainKind,
    ToolchainRegistry, ToolchainSpec, detect_in_paths, detect_on_path, validate_download_url,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::{NetGate, NetGateError, NetworkMode};
    use serde_json::json;

    #[test]
    fn streaming_partial_and_multi_message_frames_decode_cleanly() {
        let req = RpcMessage::request(1, "initialize", Some(json!({ "processId": 42 })));
        let resp = RpcMessage::response_ok(1, json!({ "capabilities": {} }));
        let notif = RpcMessage::notification("initialized", Some(json!({})));

        let mut combined = Vec::new();
        combined.extend_from_slice(&encode_frame(&req).unwrap());
        combined.extend_from_slice(&encode_frame(&resp).unwrap());
        combined.extend_from_slice(&encode_frame(&notif).unwrap());

        // Feed byte-by-byte to stress partial header & partial payload reads.
        let mut decoder = FrameDecoder::new();
        let mut decoded = Vec::new();
        for byte in &combined {
            for item in decoder.push(std::slice::from_ref(byte)) {
                decoded.push(item.unwrap());
            }
        }
        assert_eq!(decoded, vec![req.clone(), resp.clone(), notif.clone()]);
        assert_eq!(decoder.pending_bytes(), 0);

        // Feed all three messages in a single chunk.
        let mut batch_decoder = FrameDecoder::new();
        let batch: Vec<RpcMessage> = batch_decoder
            .push(&combined)
            .into_iter()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(batch, vec![req, resp, notif]);
    }

    #[test]
    fn lf_only_headers_and_malformed_header_recovery() {
        let valid_msg =
            RpcMessage::notification("window/logMessage", Some(json!({ "message": "ok" })));
        let valid_json = serde_json::to_vec(&valid_msg).unwrap();

        // LF-only header frame preceded by two malformed header blocks.
        let mut stream = Vec::new();
        stream.extend_from_slice(b"GARBAGE_NO_COLON\r\n\r\n");
        stream.extend_from_slice(b"Content-Type: application/jsonrpc; charset=utf-8\n\n");
        stream.extend_from_slice(format!("Content-Length: {}\n\n", valid_json.len()).as_bytes());
        stream.extend_from_slice(&valid_json);

        let mut decoder = FrameDecoder::new();
        let items = decoder.push(&stream);
        assert_eq!(items.len(), 3);
        assert!(matches!(items[0], Err(CodecError::InvalidHeader(_))));
        assert!(matches!(items[1], Err(CodecError::MissingContentLength)));
        assert_eq!(items[2].as_ref().unwrap(), &valid_msg);
    }

    #[test]
    fn lsp_318_markup_diagnostic_and_inline_completion_roundtrip() {
        let diag = LspDiagnostic {
            range: LspRange::new(LspPosition::new(4, 0), LspPosition::new(4, 12)),
            severity: Some(DiagnosticSeverity::Error),
            code: Some(DiagnosticCode::String("E0382".to_owned())),
            source: Some("rustc".to_owned()),
            message: MarkupOrString::Markup(MarkupContent::markdown(
                "use of moved value: **`buf`**",
            )),
            tags: vec![DiagnosticTag::Unnecessary],
            related_information: Vec::new(),
            server_id: None,
        };
        let encoded = serde_json::to_string(&diag).unwrap();
        let decoded: LspDiagnostic = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, diag);
        assert!(decoded.message.is_markup());
        assert_eq!(decoded.message.as_str(), "use of moved value: **`buf`**");

        let inline = InlineCompletionItem {
            insert_text: InlineInsertText::Snippet(StringValue {
                kind: "snippet".to_owned(),
                value: "fn ${1:name}() {}".to_owned(),
            }),
            filter_text: Some("fn".to_owned()),
            range: Some(LspRange::new(
                LspPosition::new(10, 0),
                LspPosition::new(10, 2),
            )),
            command: None,
        };
        let inline_json = serde_json::to_string(&inline).unwrap();
        let inline_back: InlineCompletionItem = serde_json::from_str(&inline_json).unwrap();
        assert_eq!(inline_back, inline);
    }

    #[test]
    fn multi_server_hub_attaches_and_deduplicates_diagnostics_and_completions() {
        let mut hub = MultiServerHub::new();
        hub.register_server(AttachedServer {
            id: "rust-analyzer".to_owned(),
            name: "rust-analyzer".to_owned(),
            languages: vec!["rust".to_owned()],
            priority: 10,
            state: ServerState::Ready,
            capabilities: ServerCapabilities {
                position_encoding: PositionEncodingKind::Utf8,
                hover_provider: true,
                completion_provider: true,
                inline_completion_provider: true,
                inlay_hint_provider: true,
                semantic_tokens_provider: true,
                diagnostic_provider: true,
                ..ServerCapabilities::default()
            },
        });
        hub.register_server(AttachedServer {
            id: "typos-lsp".to_owned(),
            name: "typos-lsp".to_owned(),
            languages: vec!["*".to_owned()],
            priority: 50,
            state: ServerState::Ready,
            capabilities: ServerCapabilities {
                code_action_provider: true,
                ..ServerCapabilities::default()
            },
        });

        let uri = "file:///workspace/src/main.rs";
        let attached = hub.attach_buffer(uri, "rust");
        assert_eq!(attached, vec!["rust-analyzer", "typos-lsp"]);

        let shared_range = LspRange::new(LspPosition::new(2, 4), LspPosition::new(2, 10));
        let typo_range = LspRange::new(LspPosition::new(8, 0), LspPosition::new(8, 6));

        // Both servers emit the same diagnostic on shared_range; rust-analyzer has richer MarkupContent
        // and higher priority, while typos-lsp also adds a unique spelling diagnostic.
        hub.publish_diagnostics(
            "typos-lsp",
            uri,
            vec![
                LspDiagnostic {
                    range: shared_range,
                    severity: Some(DiagnosticSeverity::Warning),
                    code: None,
                    source: Some("typos".to_owned()),
                    message: MarkupOrString::Plain("unused   variable `x`".to_owned()),
                    tags: Vec::new(),
                    related_information: Vec::new(),
                    server_id: None,
                },
                LspDiagnostic {
                    range: typo_range,
                    severity: Some(DiagnosticSeverity::Information),
                    code: None,
                    source: Some("typos".to_owned()),
                    message: MarkupOrString::Plain("`teh` should be `the`".to_owned()),
                    tags: Vec::new(),
                    related_information: Vec::new(),
                    server_id: None,
                },
            ],
        );

        hub.publish_diagnostics(
            "rust-analyzer",
            uri,
            vec![LspDiagnostic {
                range: shared_range,
                severity: Some(DiagnosticSeverity::Warning),
                code: Some(DiagnosticCode::String("unused_variables".to_owned())),
                source: Some("rustc".to_owned()),
                message: MarkupOrString::Markup(MarkupContent::markdown("unused variable `x`")),
                tags: vec![DiagnosticTag::Unnecessary],
                related_information: Vec::new(),
                server_id: None,
            }],
        );

        let merged = hub.merged_diagnostics(uri);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].server_id.as_deref(), Some("rust-analyzer"));
        assert!(merged[0].message.is_markup());
        assert_eq!(merged[1].server_id.as_deref(), Some("typos-lsp"));

        let merged_completions = hub.merge_completions(vec![
            (
                "typos-lsp".to_owned(),
                vec![CompletionItem {
                    label: "println!".to_owned(),
                    kind: Some(CompletionItemKind::Function),
                    detail: None,
                    documentation: None,
                    sort_text: None,
                    filter_text: None,
                    insert_text: None,
                    insert_text_format: None,
                    text_edit: None,
                    additional_text_edits: Vec::new(),
                    server_id: None,
                }],
            ),
            (
                "rust-analyzer".to_owned(),
                vec![CompletionItem {
                    label: "println!".to_owned(),
                    kind: Some(CompletionItemKind::Function),
                    detail: Some("macro_rules! println".to_owned()),
                    documentation: Some(MarkupOrString::Plain("Prints to stdout".to_owned())),
                    sort_text: None,
                    filter_text: None,
                    insert_text: None,
                    insert_text_format: None,
                    text_edit: None,
                    additional_text_edits: Vec::new(),
                    server_id: None,
                }],
            ),
        ]);
        assert_eq!(merged_completions.len(), 1);
        assert_eq!(
            merged_completions[0].server_id.as_deref(),
            Some("rust-analyzer")
        );
        assert_eq!(
            merged_completions[0].detail.as_deref(),
            Some("macro_rules! println")
        );
    }

    #[test]
    fn semantic_tokens_delta_decoding_handles_same_and_new_lines() {
        let raw = [0, 4, 3, 1, 0, 0, 5, 4, 2, 1, 2, 2, 6, 3, 0];
        let decoded = decode_semantic_tokens(&raw);
        assert_eq!(decoded.len(), 3);
        assert_eq!(
            decoded[0],
            SemanticToken {
                line: 0,
                start_char: 4,
                length: 3,
                token_type: 1,
                token_modifiers_bitset: 0
            }
        );
        assert_eq!(
            decoded[1],
            SemanticToken {
                line: 0,
                start_char: 9,
                length: 4,
                token_type: 2,
                token_modifiers_bitset: 1
            }
        );
        assert_eq!(
            decoded[2],
            SemanticToken {
                line: 2,
                start_char: 2,
                length: 6,
                token_type: 3,
                token_modifiers_bitset: 0
            }
        );
    }

    #[test]
    fn mason_registry_lookup_and_netgate_offline_enforcement() {
        let registry = ToolchainRegistry::builtin();
        assert!(registry.all().len() >= 32);

        for required in [
            "rust-analyzer",
            "tinymist",
            "clangd",
            "basedpyright",
            "ruff",
            "vtsls",
            "gopls",
            "zls",
            "lua-language-server",
            "omnisharp",
            "jdtls",
            "texlab",
            "marksman",
            "sqls",
            "taplo",
            "yaml-language-server",
            "codelldb",
            "debugpy",
            "delve",
            "prettier",
            "stylua",
            "typstyle",
        ] {
            assert!(
                registry.get(required).is_some(),
                "expected built-in toolchain registry entry `{required}`"
            );
        }

        let typst_tools = registry.for_language("typst");
        assert!(typst_tools.iter().any(|t| t.id == "tinymist"));
        assert!(typst_tools.iter().any(|t| t.id == "typstyle"));

        let offline_gate = NetGate::new(NetworkMode::Offline);
        let err = registry.validate_download_url("rust-analyzer", &offline_gate);
        assert!(matches!(
            err,
            Err(ToolchainError::NetworkBlocked(
                NetGateError::BlockedOffline { .. }
            ))
        ));

        let online_gate = NetGate::new(NetworkMode::Online);
        let allowed = registry.validate_download_url("tinymist", &online_gate);
        assert!(allowed.is_ok());

        let spec = registry.get("rust-analyzer").unwrap();
        assert_eq!(
            spec.verify_sha256("deadbeef"),
            ChecksumVerification::UnverifiedPlaceholder
        );
    }

    #[test]
    fn formatter_pipeline_orders_injected_blocks_bottom_up_then_host() {
        let pipeline = FormatterPipeline::with_defaults();
        let injected = vec![
            InjectedBlock {
                host_range_start: 20,
                host_range_end: 80,
                language: "rust".to_owned(),
            },
            InjectedBlock {
                host_range_start: 120,
                host_range_end: 210,
                language: "python".to_owned(),
            },
        ];

        let plan =
            pipeline.plan_for_document("markdown", &injected, Some(PipelineStageKind::Formatter));
        assert_eq!(plan.len(), 3);
        // Higher byte offset block comes first so edits never shift earlier offsets.
        assert_eq!(plan[0].target_range, Some((120, 210)));
        assert_eq!(plan[0].step.tool_id, "ruff");
        assert_eq!(plan[1].target_range, Some((20, 80)));
        assert_eq!(plan[1].step.tool_id, "rustfmt");
        // Host document formatter runs last.
        assert_eq!(plan[2].target_range, None);
        assert_eq!(plan[2].step.tool_id, "prettier");
    }

    #[test]
    fn codec_preserves_null_result_and_null_id_error_responses() {
        let null_result = RpcMessage::response_ok(7, serde_json::Value::Null);
        let wire = encode_frame(&null_result).unwrap();
        let wire_str = std::str::from_utf8(&wire).unwrap();
        assert!(wire_str.contains(r#""result":null"#));

        let mut decoder = FrameDecoder::new();
        let decoded = decoder.push(&wire);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].as_ref().unwrap(), &null_result);

        let err_payload =
            br#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#;
        let err_frame = format!(
            "Content-Length: {}\r\n\r\n{}",
            err_payload.len(),
            std::str::from_utf8(err_payload).unwrap()
        );
        let decoded_err = decoder.push(err_frame.as_bytes());
        assert_eq!(decoded_err.len(), 1);
        match decoded_err[0].as_ref().unwrap() {
            RpcMessage::Response(resp) => {
                assert_eq!(resp.id, RpcId::Null);
                assert_eq!(resp.result, None);
                assert_eq!(resp.error.as_ref().map(|e| e.code), Some(-32700));
            }
            other => panic!("expected Response with null id, got {other:?}"),
        }
    }

    #[test]
    fn codec_hardening_drains_oversized_payload_caps_headers_and_rejects_duplicate_length() {
        let mut decoder = FrameDecoder::with_max_payload(64);
        let follow_up = RpcMessage::notification("$/alive", None);
        let follow_up_wire = encode_frame(&follow_up).unwrap();

        // 80-byte oversized body split across two chunks followed immediately by a valid frame.
        let mut first = b"Content-Length: 80\r\n\r\n".to_vec();
        first.extend_from_slice(&[b'A'; 30]);
        let r1 = decoder.push(&first);
        assert_eq!(r1.len(), 1);
        assert!(matches!(
            r1[0],
            Err(CodecError::PayloadTooLarge {
                length: 80,
                limit: 64
            })
        ));

        first.clear();
        first.extend_from_slice(&[b'B'; 50]);
        first.extend_from_slice(&follow_up_wire);
        let r2 = decoder.push(&first);
        assert_eq!(r2.len(), 1);
        assert_eq!(r2[0].as_ref().unwrap(), &follow_up);

        // Headerless noise exceeding DEFAULT_MAX_HEADER_BYTES is discarded instead of OOMing.
        let noisy = vec![b'A'; DEFAULT_MAX_HEADER_BYTES + 1024];
        let r_noise = decoder.push(&noisy);
        assert!(matches!(
            r_noise.first(),
            Some(Err(CodecError::InvalidHeader(_)))
        ));
        assert!(decoder.pending_bytes() <= DEFAULT_MAX_HEADER_BYTES);

        // Reject duplicate Content-Length and signed `+10` values.
        let dup = b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}";
        let r_dup = decoder.push(dup);
        assert!(matches!(
            r_dup.first(),
            Some(Err(CodecError::InvalidHeader(_)))
        ));

        decoder.clear();
        let signed = b"Content-Length: +2\r\n\r\n{}";
        let r_signed = decoder.push(signed);
        assert!(matches!(
            r_signed.first(),
            Some(Err(CodecError::InvalidHeader(_)))
        ));

        // Resync only at line starts, not mid-line header values.
        decoder.clear();
        let midline = b"X-Note: Content-Length: 2\r\n\r\n";
        let r_mid = decoder.push(midline);
        assert_eq!(r_mid.len(), 1);
        assert!(matches!(r_mid[0], Err(CodecError::MissingContentLength)));
    }

    #[test]
    fn servers_for_buffer_filters_stopped_and_capabilities_use_camel_case() {
        let mut hub = MultiServerHub::new();
        hub.register_server(AttachedServer {
            id: "ra".to_owned(),
            name: "rust-analyzer".to_owned(),
            languages: vec!["rust".to_owned()],
            priority: 1,
            state: ServerState::Ready,
            capabilities: ServerCapabilities::default(),
        });
        hub.attach_buffer("file:///a.rs", "rust");
        assert_eq!(hub.servers_for_buffer("file:///a.rs").len(), 1);

        hub.set_server_state("ra", ServerState::Stopped);
        assert!(hub.servers_for_buffer("file:///a.rs").is_empty());

        let caps_json = json!({
            "positionEncoding": "utf-8",
            "textDocumentSync": 1,
            "hoverProvider": true,
            "completionProvider": true,
            "inlineCompletionProvider": true,
            "documentFormattingProvider": true
        });
        let caps: ServerCapabilities = serde_json::from_value(caps_json).unwrap();
        assert_eq!(caps.position_encoding, PositionEncodingKind::Utf8);
        assert_eq!(caps.text_document_sync, TextDocumentSyncKind::Full);
        assert!(caps.hover_provider);
        assert!(caps.completion_provider);
        assert!(caps.inline_completion_provider);
        assert!(caps.document_formatting_provider);
    }

    #[cfg(windows)]
    #[test]
    fn detect_in_paths_prefers_pathext_over_bare_script_on_windows() {
        let dir = std::env::temp_dir().join(format!("ecclesia_lsp_pathext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("vtsls"), b"#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("vtsls.cmd"), b"@echo off\r\n").unwrap();

        let detected = detect_in_paths("vtsls", std::slice::from_ref(&dir)).unwrap();
        assert!(
            detected
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("vtsls.cmd")),
            "expected vtsls.cmd, got {}",
            detected.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
