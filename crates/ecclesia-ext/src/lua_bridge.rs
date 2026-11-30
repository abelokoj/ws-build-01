//! Sandboxed Lua configuration bridge specification and static safety auditor.
//!
//! Defines the typed contract for optional user Lua configuration scripts (`init.lua`)
//! covering editor options, keymaps, lifecycle hooks, and instruction budgets without
//! granting raw OS execution, arbitrary file I/O, or network sockets.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Default instruction budget per Lua configuration evaluation.
pub const DEFAULT_LUA_INSTRUCTION_BUDGET: u64 = 1_000_000;

/// Hard ceiling on Lua configuration instruction budgets to keep startup bounded.
pub const MAX_LUA_INSTRUCTION_BUDGET: u64 = 10_000_000;

/// Default timeout in milliseconds for evaluating a user Lua configuration script.
pub const DEFAULT_LUA_TIMEOUT_MS: u64 = 100;

/// Hard ceiling on Lua configuration evaluation timeouts in milliseconds.
pub const MAX_LUA_TIMEOUT_MS: u64 = 1_000;

/// Forbidden Lua standard-library symbols that could escape the configuration sandbox.
const FORBIDDEN_LUA_GLOBALS: &[&str] = &[
    "os.execute",
    "os.remove",
    "os.rename",
    "io.popen",
    "io.open",
    "package.loadlib",
    "dofile",
    "loadfile",
    "debug.getregistry",
    "debug.setfenv",
    "debug.setmetatable",
];

/// Declarative host API surfaces exposed to a sandboxed Lua configuration script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LuaApiPermission {
    /// Read and write typed editor configuration options (`ecclesia.opt`).
    Options,
    /// Register custom keyboard bindings (`ecclesia.keymap`).
    Keymaps,
    /// Register named user commands (`ecclesia.cmd`).
    Commands,
    /// Subscribe to safe editor lifecycle hooks (`ecclesia.on`).
    Hooks,
    /// Override semantic theme token values (`ecclesia.theme`).
    ThemeOverrides,
    /// Declare per-filetype indentation and linter rules (`ecclesia.ft`).
    FiletypeRules,
}

/// Safe editor lifecycle events available to Lua configuration hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LuaHookEvent {
    /// Active buffer switched.
    BufEnter,
    /// Immediately prior to writing a buffer to disk.
    BufSavePre,
    /// Immediately after writing a buffer to disk.
    BufSavePost,
    /// Buffer language / filetype detected or changed.
    FileType,
    /// Workspace root opened.
    WorkspaceOpen,
    /// Active color theme changed.
    ThemeChanged,
}

/// One keyboard shortcut mapping declared through the Lua configuration bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LuaKeymapSpec {
    /// Modal or editor scope (e.g., `"normal"`, `"insert"`, `"visual"`, `"global"`).
    pub mode: String,
    /// Key chord sequence (e.g., `"<leader>ff"` or `"Ctrl+K Ctrl+S"`).
    pub lhs: String,
    /// Target Ecclesia command identifier (e.g., `"search.files"`).
    pub command: String,
    /// Optional human-readable description displayed in the keymap palette.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Complete declarative specification for a sandboxed user Lua configuration bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LuaConfigSpec {
    /// Relative or absolute entry script path (e.g., `"init.lua"`).
    pub entry_file: PathBuf,
    /// Granted Lua host API surfaces.
    pub permissions: Vec<LuaApiPermission>,
    /// Declarative editor option overrides produced or validated by the bridge.
    #[serde(default)]
    pub options: BTreeMap<String, Value>,
    /// Declared keymaps.
    #[serde(default)]
    pub keymaps: Vec<LuaKeymapSpec>,
    /// Subscribed editor lifecycle hooks.
    #[serde(default)]
    pub hooks: Vec<LuaHookEvent>,
    /// Maximum Lua VM instructions allowed per evaluation.
    pub max_instruction_budget: u64,
    /// Maximum wall-clock timeout in milliseconds per evaluation.
    pub timeout_ms: u64,
}

impl Default for LuaConfigSpec {
    fn default() -> Self {
        Self {
            entry_file: PathBuf::from("init.lua"),
            permissions: vec![
                LuaApiPermission::Options,
                LuaApiPermission::Keymaps,
                LuaApiPermission::FiletypeRules,
            ],
            options: BTreeMap::new(),
            keymaps: Vec::new(),
            hooks: Vec::new(),
            max_instruction_budget: DEFAULT_LUA_INSTRUCTION_BUDGET,
            timeout_ms: DEFAULT_LUA_TIMEOUT_MS,
        }
    }
}

/// Validation errors returned by [`validate_lua_config_spec`] or [`audit_lua_source`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LuaBridgeError {
    /// Lua source referenced a forbidden host-escape symbol.
    #[error("Lua config source references forbidden sandbox-escape symbol `{symbol}`")]
    DisallowedGlobal {
        /// Offending Lua global or library call.
        symbol: String,
    },
    /// The spec declared keymaps, options, or hooks without the matching permission.
    #[error("Lua config spec missing required permission `{permission:?}`")]
    PermissionDenied {
        /// Missing [`LuaApiPermission`].
        permission: LuaApiPermission,
    },
    /// A keymap declaration had an empty mode, key sequence, or command.
    #[error("invalid Lua keymap specification: {reason}")]
    InvalidKeymap {
        /// Human-readable reason.
        reason: String,
    },
    /// Instruction budget or timeout exceeded safe startup ceilings.
    #[error("Lua config `{resource}` ({requested}) exceeds maximum allowed ({max_allowed})")]
    BudgetExceeded {
        /// Limit name (`"instruction_budget"` or `"timeout_ms"`).
        resource: &'static str,
        /// Requested value.
        requested: u64,
        /// Hard ceiling.
        max_allowed: u64,
    },
}

/// Validates a [`LuaConfigSpec`] against permission consistency and startup budget ceilings.
///
/// # Errors
///
/// Returns [`LuaBridgeError`] when budgets exceed maximums, required permissions are absent,
/// or a keymap entry is malformed.
pub fn validate_lua_config_spec(spec: &LuaConfigSpec) -> Result<(), LuaBridgeError> {
    if spec.max_instruction_budget == 0 || spec.max_instruction_budget > MAX_LUA_INSTRUCTION_BUDGET
    {
        return Err(LuaBridgeError::BudgetExceeded {
            resource: "instruction_budget",
            requested: spec.max_instruction_budget,
            max_allowed: MAX_LUA_INSTRUCTION_BUDGET,
        });
    }
    if spec.timeout_ms == 0 || spec.timeout_ms > MAX_LUA_TIMEOUT_MS {
        return Err(LuaBridgeError::BudgetExceeded {
            resource: "timeout_ms",
            requested: spec.timeout_ms,
            max_allowed: MAX_LUA_TIMEOUT_MS,
        });
    }

    if !spec.options.is_empty() && !spec.permissions.contains(&LuaApiPermission::Options) {
        return Err(LuaBridgeError::PermissionDenied {
            permission: LuaApiPermission::Options,
        });
    }
    if !spec.keymaps.is_empty() && !spec.permissions.contains(&LuaApiPermission::Keymaps) {
        return Err(LuaBridgeError::PermissionDenied {
            permission: LuaApiPermission::Keymaps,
        });
    }
    if !spec.hooks.is_empty() && !spec.permissions.contains(&LuaApiPermission::Hooks) {
        return Err(LuaBridgeError::PermissionDenied {
            permission: LuaApiPermission::Hooks,
        });
    }

    for km in &spec.keymaps {
        if km.mode.trim().is_empty() || km.lhs.trim().is_empty() || km.command.trim().is_empty() {
            return Err(LuaBridgeError::InvalidKeymap {
                reason: "mode, lhs, and command must all be non-empty".to_owned(),
            });
        }
    }

    Ok(())
}

/// Performs a static pre-execution safety audit on Lua config source text, rejecting
/// forbidden OS/file/debug escape symbols outside actual Lua line and block comments.
///
/// Uses string-aware comment stripping so `"--"; os.execute()` or `[[--]]; os.execute()`
/// cannot hide executable code behind a fake comment delimiter.
///
/// # Errors
///
/// Returns [`LuaBridgeError::DisallowedGlobal`] on the first forbidden symbol encountered.
pub fn audit_lua_source(source: &str) -> Result<(), LuaBridgeError> {
    let stripped = strip_lua_comments(source);
    for line in stripped.lines() {
        for forbidden in FORBIDDEN_LUA_GLOBALS {
            if contains_symbol(line, forbidden) {
                return Err(LuaBridgeError::DisallowedGlobal {
                    symbol: (*forbidden).to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// Strips Lua single-line (`-- ...`) and long block (`--[[ ... ]]` / `--[=[ ... ]=]`)
/// comments while respecting single-quoted, double-quoted, and long-bracket string literals.
fn strip_lua_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            quote @ (b'"' | b'\'') => {
                // Short string literal: copy verbatim so `--` inside quotes is never treated as a comment.
                out.push(char::from(quote));
                i += 1;
                let mut escaped = false;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b.is_ascii() {
                        out.push(char::from(b));
                        i += 1;
                        if escaped {
                            escaped = false;
                        } else if b == b'\\' {
                            escaped = true;
                        } else if b == quote || b == b'\n' {
                            break;
                        }
                    } else if let Some(ch) = source[i..].chars().next() {
                        out.push(ch);
                        i += ch.len_utf8();
                        escaped = false;
                    } else {
                        break;
                    }
                }
            }
            b'[' => {
                if let Some((eq_count, content_start)) = match_long_bracket_open(bytes, i) {
                    // Long string literal (`[[...]]` / `[=[...]=]`): copy until matching close.
                    let close_end = find_long_bracket_close(bytes, content_start, eq_count)
                        .unwrap_or(bytes.len());
                    out.push_str(&source[i..close_end]);
                    i = close_end;
                } else {
                    out.push('[');
                    i += 1;
                }
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                let after_dashes = i + 2;
                if let Some((eq_count, content_start)) =
                    match_long_bracket_open(bytes, after_dashes)
                {
                    let close_end = find_long_bracket_close(bytes, content_start, eq_count)
                        .unwrap_or(bytes.len());
                    // Preserve newlines from block comments so token separation stays intact.
                    for &b in &bytes[i..close_end] {
                        if b == b'\n' {
                            out.push('\n');
                        }
                    }
                    i = close_end;
                } else {
                    // Single-line comment: skip until `\n` (preserve `\n`).
                    i = after_dashes;
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b'\n' {
                        out.push('\n');
                        i += 1;
                    }
                }
            }
            b if b.is_ascii() => {
                out.push(char::from(b));
                i += 1;
            }
            _ => {
                if let Some(ch) = source[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
        }
    }

    out
}

/// Checks whether `bytes[start..]` starts a Lua long bracket `[=*[`.
/// Returns `Some((eq_count, index_after_opening_bracket))`.
fn match_long_bracket_open(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut j = start + 1;
    while bytes.get(j) == Some(&b'=') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'[') {
        Some((j - (start + 1), j + 1))
    } else {
        None
    }
}

/// Finds the byte index immediately past the matching closing `]=*]` bracket.
fn find_long_bracket_close(bytes: &[u8], start: usize, eq_count: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b']' {
            let mut j = i + 1;
            let mut eqs = 0usize;
            while eqs < eq_count && bytes.get(j) == Some(&b'=') {
                j += 1;
                eqs += 1;
            }
            if eqs == eq_count && bytes.get(j) == Some(&b']') {
                return Some(j + 1);
            }
        }
        i += 1;
    }
    None
}

fn contains_symbol(line: &str, symbol: &str) -> bool {
    let mut offset = 0;
    while let Some(pos) = line[offset..].find(symbol) {
        let abs_start = offset + pos;
        let abs_end = abs_start + symbol.len();

        let prev_ok = line[..abs_start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_lua_ident_char(c));
        let next_ok = line[abs_end..]
            .chars()
            .next()
            .is_none_or(|c| !is_lua_ident_char(c));

        if prev_ok && next_ok {
            return true;
        }
        offset = abs_start + 1;
    }
    false
}

fn is_lua_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_default_spec_and_rejects_missing_permissions() {
        let mut spec = LuaConfigSpec::default();
        spec.keymaps.push(LuaKeymapSpec {
            mode: "normal".to_owned(),
            lhs: "<leader>ff".to_owned(),
            command: "search.files".to_owned(),
            description: Some("Find files".to_owned()),
        });
        assert!(validate_lua_config_spec(&spec).is_ok());

        spec.hooks.push(LuaHookEvent::BufSavePre);
        assert_eq!(
            validate_lua_config_spec(&spec),
            Err(LuaBridgeError::PermissionDenied {
                permission: LuaApiPermission::Hooks,
            })
        );
    }

    #[test]
    fn audits_lua_source_for_sandbox_escape_globals() {
        let safe = r#"
            -- Do not call os.execute here
            ecclesia.opt.tab_width = 4
            ecclesia.keymap.set("normal", "<leader>w", "buffer.save")
        "#;
        assert!(audit_lua_source(safe).is_ok());

        let malicious = r#"
            local handle = io.popen("whoami")
        "#;
        assert_eq!(
            audit_lua_source(malicious),
            Err(LuaBridgeError::DisallowedGlobal {
                symbol: "io.popen".to_owned(),
            })
        );
    }

    #[test]
    fn string_embedded_comment_markers_cannot_bypass_lua_audit() {
        for payload in [
            r#"local x = "--"; os.execute("id")"#,
            r#"local x = '--'; os.execute('id')"#,
            r#"local x = "\"--"; os.execute("id")"#,
            r#"local x = [[--]]; os.execute("id")"#,
            r#"--[[ safe comment ]] os.execute("id")"#,
        ] {
            assert_eq!(
                audit_lua_source(payload),
                Err(LuaBridgeError::DisallowedGlobal {
                    symbol: "os.execute".to_owned(),
                }),
                "expected payload to be caught: {payload}"
            );
        }

        let safe_block_comment = r#"
            --[[
                Never call os.execute("id") here
            ]]
            ecclesia.opt.tab_width = 2
        "#;
        assert!(audit_lua_source(safe_block_comment).is_ok());
    }
}
