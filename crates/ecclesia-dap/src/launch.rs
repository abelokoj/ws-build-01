//! JSONC-tolerant `.vscode/launch.json` and `.ecclesia/launch.json` parser with variable expansion.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Launch mode declared in a `launch.json` configuration entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchRequestKind {
    /// Start a new target process under the debugger.
    Launch,
    /// Attach to an already running process or remote adapter.
    Attach,
}

/// Single debug launch configuration from `.vscode/launch.json` or `.ecclesia/launch.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchConfig {
    /// Human-readable configuration name shown in the Run/Debug picker.
    pub name: String,
    /// Debug adapter type identifier (e.g., `"lldb"`, `"codelldb"`, `"debugpy"`, `"go"`).
    #[serde(rename = "type")]
    pub adapter_type: String,
    /// Whether this configuration launches a new target or attaches to an existing one.
    pub request: LaunchRequestKind,
    /// Optional path to the executable or script to debug.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Command-line arguments passed to the debuggee.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Optional working directory for the debuggee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Environment variables injected into the debuggee process (`None` / JSON `null` unsets a variable).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, Option<String>>,
    /// Whether to pause immediately upon entering `main`.
    #[serde(default, rename = "stopOnEntry")]
    pub stop_on_entry: bool,
    /// Optional task name executed before launching.
    #[serde(
        default,
        rename = "preLaunchTask",
        skip_serializing_if = "Option::is_none"
    )]
    pub pre_launch_task: Option<String>,
    /// Adapter-specific extra configuration fields preserved verbatim.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Root structure of a `.vscode/launch.json` or `.ecclesia/launch.json` file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LaunchFile {
    /// Optional schema version (typically `"0.2.0"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Ordered list of debug configurations.
    #[serde(default)]
    pub configurations: Vec<LaunchConfig>,
}

/// Errors returned while reading or parsing a `launch.json` file.
#[derive(Debug, Error)]
pub enum LaunchError {
    /// JSON syntax or schema deserialization failure after JSONC stripping.
    #[error("failed to parse launch.json: {0}")]
    Parse(#[from] serde_json::Error),
    /// Filesystem read error.
    #[error("failed to read launch.json: {0}")]
    Io(#[from] std::io::Error),
}

/// Variable expansion context for `${workspaceFolder}`, `${file}`, `${fileBasename}`, and `${env:NAME}`.
#[derive(Debug, Clone, Default)]
pub struct VariableContext {
    /// Root path of the open workspace.
    pub workspace_folder: PathBuf,
    /// Path of the currently active editor file, if any.
    pub file: Option<PathBuf>,
    /// Explicit environment variable overrides checked before the process environment.
    pub env_overrides: BTreeMap<String, String>,
}

impl VariableContext {
    /// Creates a new [`VariableContext`] rooted at `workspace_folder`.
    #[must_use]
    pub fn new(workspace_folder: impl Into<PathBuf>) -> Self {
        Self {
            workspace_folder: workspace_folder.into(),
            file: None,
            env_overrides: BTreeMap::new(),
        }
    }

    /// Sets the active file path for `${file}`, `${fileBasename}`, `${fileBasenameNoExtension}`, and `${fileDirname}`.
    #[must_use]
    pub fn with_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// Inserts an explicit environment variable override for `${env:NAME}` resolution.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env_overrides.insert(key.into(), value.into());
        self
    }

    /// Expands supported launch variables inside `input`.
    ///
    /// Supported tokens:
    /// - `${workspaceFolder}`
    /// - `${file}`
    /// - `${fileBasename}`
    /// - `${fileBasenameNoExtension}`
    /// - `${fileDirname}`
    /// - `${env:NAME}`
    ///
    /// Unrecognized `${...}` expressions are preserved unchanged.
    #[must_use]
    pub fn expand(&self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let bytes = input.as_bytes();
        let mut cursor = 0;

        while cursor < bytes.len() {
            if bytes[cursor] == b'$'
                && cursor + 1 < bytes.len()
                && bytes[cursor + 1] == b'{'
                && let Some(rel_end) = input[cursor + 2..].find('}')
            {
                let token = &input[cursor + 2..cursor + 2 + rel_end];
                if let Some(replacement) = self.resolve_token(token) {
                    out.push_str(&replacement);
                } else {
                    out.push_str(&input[cursor..cursor + 2 + rel_end + 1]);
                }
                cursor = cursor + 2 + rel_end + 1;
                continue;
            }

            if let Some(ch) = input[cursor..].chars().next() {
                out.push(ch);
                cursor += ch.len_utf8();
            } else {
                break;
            }
        }

        out
    }

    /// Produces a cloned [`LaunchConfig`] with variables expanded across `program`, `args`, `cwd`, `env`, and string `extra` fields.
    #[must_use]
    pub fn expand_config(&self, config: &LaunchConfig) -> LaunchConfig {
        let mut expanded = config.clone();
        expanded.program = expanded.program.as_deref().map(|p| self.expand(p));
        expanded.args = expanded.args.iter().map(|a| self.expand(a)).collect();
        expanded.cwd = expanded.cwd.as_deref().map(|c| self.expand(c));
        expanded.env = expanded
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.as_deref().map(|val| self.expand(val))))
            .collect();
        expanded.extra = expanded
            .extra
            .iter()
            .map(|(k, v)| (k.clone(), self.expand_json_value(v)))
            .collect();
        expanded
    }

    fn expand_json_value(&self, value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::String(s) => serde_json::Value::String(self.expand(s)),
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(|v| self.expand_json_value(v)).collect())
            }
            serde_json::Value::Object(map) => {
                let mut next = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    next.insert(k.clone(), self.expand_json_value(v));
                }
                serde_json::Value::Object(next)
            }
            other => other.clone(),
        }
    }

    fn resolve_token(&self, token: &str) -> Option<String> {
        match token {
            "workspaceFolder" => Some(self.workspace_folder.to_string_lossy().into_owned()),
            "file" => self.file.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "fileBasename" => self
                .file
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            "fileBasenameNoExtension" => self
                .file
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|n| n.to_string_lossy().into_owned()),
            "fileDirname" => self
                .file
                .as_ref()
                .and_then(|p| p.parent())
                .map(|p| p.to_string_lossy().into_owned()),
            other => {
                if let Some(var_name) = other.strip_prefix("env:") {
                    if let Some(val) = self.env_overrides.get(var_name) {
                        return Some(val.clone());
                    }
                    return std::env::var(var_name).ok().or_else(|| Some(String::new()));
                }
                None
            }
        }
    }
}

/// Strips JSONC comments (`// ...`, `/* ... */`) and trailing commas before `}` or `]`
/// while preserving string literal contents verbatim.
#[must_use]
pub fn strip_jsonc(input: &str) -> String {
    let without_comments = strip_comments(input);
    strip_trailing_commas(&without_comments)
}

/// Parses JSONC `.vscode/launch.json` or `.ecclesia/launch.json` content into a [`LaunchFile`].
pub fn parse_launch_json(input: &str) -> Result<LaunchFile, LaunchError> {
    let clean = strip_jsonc(input);
    let parsed: LaunchFile = serde_json::from_str(&clean)?;
    Ok(parsed)
}

/// Reads and parses a `launch.json` file from disk.
pub fn read_launch_file(path: &Path) -> Result<LaunchFile, LaunchError> {
    let content = std::fs::read_to_string(path)?;
    parse_launch_json(&content)
}

/// Locates the workspace launch configuration file, preferring `.ecclesia/launch.json`
/// over `.vscode/launch.json`.
#[must_use]
pub fn discover_launch_file(workspace_root: &Path) -> Option<PathBuf> {
    let ecclesia = workspace_root.join(".ecclesia").join("launch.json");
    if ecclesia.is_file() {
        return Some(ecclesia);
    }
    let vscode = workspace_root.join(".vscode").join("launch.json");
    if vscode.is_file() {
        return Some(vscode);
    }
    None
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }

        if ch == '/' && i + 1 < chars.len() {
            if chars[i + 1] == '/' {
                i += 2;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if chars[i + 1] == '*' {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    if chars[i] == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                if i + 1 < chars.len() {
                    i += 2;
                } else {
                    i = chars.len();
                }
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }

        if ch == ',' {
            let mut lookahead = i + 1;
            while lookahead < chars.len() && chars[lookahead].is_whitespace() {
                lookahead += 1;
            }
            if lookahead < chars.len() && matches!(chars[lookahead], '}' | ']') {
                i += 1;
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}
