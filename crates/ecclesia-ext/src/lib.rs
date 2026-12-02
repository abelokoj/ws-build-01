//! Extension sandbox, compatibility importers, authoring engines, and optional AI slot
//! for Ecclesia Editor.
//!
//! This crate provides:
//! - [`sandbox`]: WASM / WASI Component Model default-deny capability enforcement,
//!   resource limits, and WIT-serializable declarative UI tree IR ([`ExtUiNode`]).
//! - [`vscode_theme`]: JSONC-tolerant VS Code color theme importer into Ecclesia Theme IR.
//! - [`snippets`]: Recursive-descent VS Code / TextMate JSON snippet parser and expander.
//! - [`emmet`]: Native pure-Rust Emmet HTML abbreviation expander.
//! - [`editorconfig`]: Full `.editorconfig` parser and hierarchical glob resolver.
//! - [`lua_bridge`]: Sandboxed Lua configuration bridge specification and static auditor.
//! - [`ai_slot`]: Strictly disabled-by-default optional AI / Local LLM / MCP gatekeeper.

pub mod ai_slot;
pub mod editorconfig;
pub mod emmet;
pub mod lua_bridge;
pub mod sandbox;
pub mod snippets;
pub mod vscode_theme;

pub use ai_slot::{
    AiSlotApproval, AiSlotConfig, AiSlotError, AiSlotGate, AiSlotKind, EnterpriseAiPolicy,
    PolicyAllowance,
};
pub use editorconfig::{
    Charset, EditorConfigFile, EditorConfigProps, EditorConfigSection, EndOfLine, IndentSize,
    IndentStyle, MaxLineLength, matches_editorconfig_glob, parse_editorconfig, resolve_for_path,
};
pub use emmet::expand_emmet;
pub use lua_bridge::{
    LuaApiPermission, LuaBridgeError, LuaConfigSpec, LuaHookEvent, LuaKeymapSpec, audit_lua_source,
    validate_lua_config_spec,
};
pub use sandbox::{
    DEFAULT_EPOCH_TIMEOUT_MS, DEFAULT_MAX_FUEL, DEFAULT_MAX_MEMORY_BYTES, ExtUiNode,
    ExtensionCapability, ExtensionManifest, HARD_MAX_EPOCH_TIMEOUT_MS, HARD_MAX_FUEL,
    HARD_MAX_MEMORY_BYTES, InputState, LayoutDirection, MAX_UI_TREE_DEPTH, MAX_UI_TREE_NODES,
    ResourceLimits, SandboxEnforcer, SandboxError, TextStyle, TreeExpansion, UiListItem, UiTone,
    UiTreeItem, is_sensitive_env_var,
};
pub use snippets::{
    ActiveTabstop, ExpandedSnippet, SnippetContext, SnippetDefinition, SnippetParseError,
    SnippetSession, TabstopSpan, expand_snippet, parse_vscode_snippets_json,
};
pub use vscode_theme::{
    ImportedTheme, RgbaColor, SemanticTokenStyle, ThemeImportError, ThemeKind, TokenColorRule,
    TokenFontStyle, UiThemeTokens, import_vscode_theme_json,
};

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ecclesia_net::{NetGate, NetGateError, NetworkMode};

    use super::*;

    #[test]
    fn end_to_end_sandbox_ui_and_net_gate_integration() {
        let mut manifest = ExtensionManifest::new("org.ecclesia.audit", "Audit", "0.2.0");
        manifest.capabilities = vec![
            ExtensionCapability::FsWorkspaceRead(PathBuf::from("crates")),
            ExtensionCapability::FsExtensionData,
            ExtensionCapability::EnvAllowlist(vec!["ECCLESIA_PROFILE".to_owned()]),
            ExtensionCapability::NetAllowlist(vec!["*.ecclesia.dev".to_owned()]),
            ExtensionCapability::LspSpawn,
            ExtensionCapability::DeclarativeUi,
        ];

        let net_gate = NetGate::new(NetworkMode::Online);
        let enforcer = SandboxEnforcer::new(
            manifest,
            PathBuf::from("C:/dev/EcclesiaEditor"),
            PathBuf::from("C:/Users/dev/.ecclesia/ext/audit"),
            net_gate.clone(),
        );

        assert!(
            enforcer
                .check_workspace_read(Path::new("crates/ecclesia-ext/src/lib.rs"))
                .is_ok()
        );
        assert!(
            enforcer
                .check_workspace_read(Path::new("crates/../Cargo.toml"))
                .is_err()
        );
        assert!(
            enforcer
                .check_extension_data_path(Path::new("state/index.json"))
                .is_ok()
        );
        assert!(
            enforcer
                .check_extension_data_path(Path::new("../other-ext/secret.json"))
                .is_err()
        );
        assert!(enforcer.check_env_var("ECCLESIA_PROFILE").is_ok());
        assert!(enforcer.check_env_var("AWS_ACCESS_KEY_ID").is_err());
        assert!(enforcer.check_lsp_spawn().is_ok());
        assert!(
            enforcer
                .check_network_url("https://docs.ecclesia.dev/wit")
                .is_ok()
        );

        let tree = ExtUiNode::Container {
            id: Some("root".to_owned()),
            direction: LayoutDirection::Horizontal,
            gap_px: 4,
            children: vec![
                ExtUiNode::Input {
                    id: "filter".to_owned(),
                    placeholder: "Filter...".to_owned(),
                    value: String::new(),
                    action_id: "filter.changed".to_owned(),
                    state: InputState::Editable,
                },
                ExtUiNode::List {
                    id: "items".to_owned(),
                    items: vec![UiListItem {
                        id: "1".to_owned(),
                        label: "Entry".to_owned(),
                        secondary: Some("ok".to_owned()),
                        action_id: Some("open.1".to_owned()),
                    }],
                },
                ExtUiNode::Tree {
                    id: "outline".to_owned(),
                    roots: vec![UiTreeItem {
                        id: "root-node".to_owned(),
                        label: "Workspace".to_owned(),
                        detail: None,
                        expansion: TreeExpansion::Expanded,
                        children: Vec::new(),
                    }],
                },
            ],
        };
        assert!(enforcer.check_declarative_ui(&tree).is_ok());

        net_gate.set_mode(NetworkMode::Offline);
        assert!(matches!(
            enforcer.check_network_url("https://docs.ecclesia.dev/wit"),
            Err(SandboxError::NetDenied {
                source: NetGateError::BlockedOffline { .. },
                ..
            })
        ));
    }

    #[test]
    fn end_to_end_theme_snippet_emmet_editorconfig_lua_and_ai_slot() {
        let theme = import_vscode_theme_json(
            r##"{
                // Comment
                "name": "Nordish",
                "type": "dark",
                "colors": {
                    "editor.background": "#2e3440",
                    "editor.foreground": "#d8dee9",
                    "statusBar.background": "#3b4252",
                },
            }"##,
        )
        .unwrap();
        assert_eq!(theme.kind, ThemeKind::Dark);
        assert_eq!(
            theme.ui.status_bar_background,
            Some(RgbaColor::new(0x3b, 0x42, 0x52, 0xff))
        );

        let snippets = parse_vscode_snippets_json(
            r#"{
                "Log": {
                    "prefix": "log",
                    "body": ["log::${1|info,warn,error|}(\"${2:$TM_FILENAME_BASE}: $0\");"]
                }
            }"#,
        )
        .unwrap();
        let mut ctx = SnippetContext::new();
        ctx.tm_filename = Some("sandbox.rs".to_owned());
        let expanded = expand_snippet(&snippets[0].body, &ctx);
        assert_eq!(expanded.text, "log::info(\"sandbox: \");");
        assert_eq!(expanded.tabstops[0].choices, vec!["info", "warn", "error"]);

        let html = expand_emmet("section.hero>h1{Welcome}+ul>li*2>span{Item $$}").unwrap();
        assert_eq!(
            html,
            r#"<section class="hero"><h1>Welcome</h1><ul><li><span>Item 01</span></li><li><span>Item 02</span></li></ul></section>"#
        );

        let ec = parse_editorconfig(
            "/repo",
            "root = true\n[*.rs]\nindent_style = space\nindent_size = 4\nend_of_line = lf\n",
        );
        let props = resolve_for_path(Path::new("/repo/src/lib.rs"), &[ec]);
        assert_eq!(props.indent_style, Some(IndentStyle::Space));
        assert_eq!(props.indent_size, Some(IndentSize::Columns(4)));
        assert_eq!(props.end_of_line, Some(EndOfLine::Lf));

        let lua_spec = LuaConfigSpec::default();
        assert!(validate_lua_config_spec(&lua_spec).is_ok());
        assert!(audit_lua_source("ecclesia.opt.wrap = false").is_ok());

        let ai_gate = AiSlotGate::disabled(NetGate::new(NetworkMode::Online));
        assert!(!ai_gate.is_enabled());
        assert_eq!(ai_gate.authorize(), Err(AiSlotError::Disabled));
    }
}
