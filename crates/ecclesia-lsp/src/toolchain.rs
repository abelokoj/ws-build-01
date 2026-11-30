//! Declarative `:Mason` toolchain registry and `conform.nvim`-style [`FormatterPipeline`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Functional category of a tool managed by the `:Mason` registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolchainKind {
    /// Language Server Protocol server.
    Lsp,
    /// Debug Adapter Protocol adapter.
    Dap,
    /// Code formatter.
    Formatter,
    /// Static analyzer or linter.
    Linter,
}

/// Outcome of verifying a downloaded toolchain archive against its SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksumVerification {
    /// Digest matched the pinned SHA-256 checksum.
    Verified,
    /// Digest did not match the expected SHA-256 checksum.
    Mismatch {
        /// Expected SHA-256 hex digest.
        expected: String,
        /// Actual computed SHA-256 hex digest.
        actual: String,
    },
    /// Registry entry still uses a placeholder checksum and awaits release pinning.
    UnverifiedPlaceholder,
}

/// Errors raised while resolving or validating `:Mason` toolchain installs.
#[derive(Debug, Error)]
pub enum ToolchainError {
    /// Requested tool ID does not exist in the registry.
    #[error("unknown :Mason toolchain `{0}`")]
    UnknownTool(String),
    /// Outbound download URL was rejected by [`NetGate`] (e.g., Air-Gapped Offline Mode).
    #[error("download blocked by NetGate: {0}")]
    NetworkBlocked(#[from] NetGateError),
}

/// Declarative specification for one `:Mason`-managed binary tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolchainSpec {
    /// Canonical registry identifier (e.g., `"rust-analyzer"`, `"tinymist"`).
    pub id: &'static str,
    /// Human-readable display name.
    pub name: &'static str,
    /// Functional kind (`Lsp`, `Dap`, `Formatter`, `Linter`).
    pub kind: ToolchainKind,
    /// Language IDs supported by this tool (`"*"` matches all languages).
    pub languages: &'static [&'static str],
    /// Expected executable base name on `PATH`.
    pub binary_name: &'static str,
    /// Upstream release download URL template.
    pub download_url: &'static str,
    /// Pinned 64-char SHA-256 hex digest or `"placeholder:..."` verification hook.
    pub sha256_placeholder: &'static str,
    /// Default CLI arguments passed when spawning the tool in stdio mode.
    pub default_args: &'static [&'static str],
}

impl ToolchainSpec {
    /// Returns `true` if this tool applies to `language_id`.
    #[must_use]
    pub fn supports_language(&self, language_id: &str) -> bool {
        self.languages
            .iter()
            .any(|lang| *lang == "*" || lang.eq_ignore_ascii_case(language_id))
    }

    /// Verifies a computed SHA-256 hex digest against [`Self::sha256_placeholder`].
    #[must_use]
    pub fn verify_sha256(&self, actual_hex: &str) -> ChecksumVerification {
        if self.sha256_placeholder.starts_with("placeholder:") {
            return ChecksumVerification::UnverifiedPlaceholder;
        }
        if self
            .sha256_placeholder
            .eq_ignore_ascii_case(actual_hex.trim())
        {
            ChecksumVerification::Verified
        } else {
            ChecksumVerification::Mismatch {
                expected: self.sha256_placeholder.to_owned(),
                actual: actual_hex.trim().to_owned(),
            }
        }
    }

    /// Validates this tool's download URL through [`NetGate`] before any network I/O.
    pub fn validate_download_url(&self, gate: &NetGate) -> Result<String, NetGateError> {
        validate_download_url(self, gate)
    }
}

/// Validates a [`ToolchainSpec`]'s download URL through [`NetGate`].
///
/// In Air-Gapped Offline Mode, external download URLs are hard-rejected prior to DNS/connect.
pub fn validate_download_url(spec: &ToolchainSpec, gate: &NetGate) -> Result<String, NetGateError> {
    let purpose = format!("mason:download:{}", spec.id);
    gate.check_url(spec.download_url, &purpose, None)
        .map(|url| url.to_string())
}

/// Built-in `:Mason` catalog of 36 curated LSP servers, DAP adapters, formatters, and linters.
pub const BUILTIN_TOOLCHAINS: &[ToolchainSpec] = &[
    // --- LSP Servers (21) ---
    ToolchainSpec {
        id: "rust-analyzer",
        name: "rust-analyzer",
        kind: ToolchainKind::Lsp,
        languages: &["rust"],
        binary_name: "rust-analyzer",
        download_url: "https://github.com/rust-lang/rust-analyzer/releases/latest",
        sha256_placeholder: "placeholder:rust-analyzer",
        default_args: &[],
    },
    ToolchainSpec {
        id: "tinymist",
        name: "Tinymist (Typst LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["typst"],
        binary_name: "tinymist",
        download_url: "https://github.com/Myriad-Dreamin/tinymist/releases/latest",
        sha256_placeholder: "placeholder:tinymist",
        default_args: &["lsp"],
    },
    ToolchainSpec {
        id: "clangd",
        name: "clangd (C/C++/Obj-C)",
        kind: ToolchainKind::Lsp,
        languages: &["c", "cpp", "objc", "objcpp"],
        binary_name: "clangd",
        download_url: "https://github.com/clangd/clangd/releases/latest",
        sha256_placeholder: "placeholder:clangd",
        default_args: &["--background-index"],
    },
    ToolchainSpec {
        id: "basedpyright",
        name: "basedpyright (Python LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["python"],
        binary_name: "basedpyright-langserver",
        download_url: "https://github.com/DetachHead/basedpyright/releases/latest",
        sha256_placeholder: "placeholder:basedpyright",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "vtsls",
        name: "vtsls (TypeScript/JavaScript LSP)",
        kind: ToolchainKind::Lsp,
        languages: &[
            "typescript",
            "javascript",
            "typescriptreact",
            "javascriptreact",
        ],
        binary_name: "vtsls",
        download_url: "https://registry.npmjs.org/@vtsls/language-server",
        sha256_placeholder: "placeholder:vtsls",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "gopls",
        name: "gopls (Go LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["go", "gomod"],
        binary_name: "gopls",
        download_url: "https://proxy.golang.org/golang.org/x/tools/gopls/@latest",
        sha256_placeholder: "placeholder:gopls",
        default_args: &["serve"],
    },
    ToolchainSpec {
        id: "zls",
        name: "zls (Zig LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["zig"],
        binary_name: "zls",
        download_url: "https://github.com/zigtools/zls/releases/latest",
        sha256_placeholder: "placeholder:zls",
        default_args: &[],
    },
    ToolchainSpec {
        id: "lua-language-server",
        name: "Lua Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["lua"],
        binary_name: "lua-language-server",
        download_url: "https://github.com/LuaLS/lua-language-server/releases/latest",
        sha256_placeholder: "placeholder:lua-language-server",
        default_args: &[],
    },
    ToolchainSpec {
        id: "omnisharp",
        name: "OmniSharp (C# LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["csharp"],
        binary_name: "OmniSharp",
        download_url: "https://github.com/OmniSharp/omnisharp-roslyn/releases/latest",
        sha256_placeholder: "placeholder:omnisharp",
        default_args: &["--languageserver"],
    },
    ToolchainSpec {
        id: "jdtls",
        name: "Eclipse JDT.LS (Java LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["java"],
        binary_name: "jdtls",
        download_url: "https://download.eclipse.org/jdtls/milestones/",
        sha256_placeholder: "placeholder:jdtls",
        default_args: &[],
    },
    ToolchainSpec {
        id: "texlab",
        name: "TexLab (LaTeX LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["latex", "bibtex"],
        binary_name: "texlab",
        download_url: "https://github.com/latex-lsp/texlab/releases/latest",
        sha256_placeholder: "placeholder:texlab",
        default_args: &[],
    },
    ToolchainSpec {
        id: "marksman",
        name: "Marksman (Markdown LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["markdown"],
        binary_name: "marksman",
        download_url: "https://github.com/artempyanykh/marksman/releases/latest",
        sha256_placeholder: "placeholder:marksman",
        default_args: &["server"],
    },
    ToolchainSpec {
        id: "sqls",
        name: "sqls (SQL LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["sql"],
        binary_name: "sqls",
        download_url: "https://github.com/sqls-server/sqls/releases/latest",
        sha256_placeholder: "placeholder:sqls",
        default_args: &[],
    },
    ToolchainSpec {
        id: "taplo",
        name: "Taplo (TOML LSP)",
        kind: ToolchainKind::Lsp,
        languages: &["toml"],
        binary_name: "taplo",
        download_url: "https://github.com/tamasfe/taplo/releases/latest",
        sha256_placeholder: "placeholder:taplo",
        default_args: &["lsp", "stdio"],
    },
    ToolchainSpec {
        id: "yaml-language-server",
        name: "YAML Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["yaml"],
        binary_name: "yaml-language-server",
        download_url: "https://registry.npmjs.org/yaml-language-server",
        sha256_placeholder: "placeholder:yaml-language-server",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "typos-lsp",
        name: "typos-lsp (Source Spell Checker)",
        kind: ToolchainKind::Lsp,
        languages: &["*"],
        binary_name: "typos-lsp",
        download_url: "https://github.com/tekumara/typos-lsp/releases/latest",
        sha256_placeholder: "placeholder:typos-lsp",
        default_args: &[],
    },
    ToolchainSpec {
        id: "bash-language-server",
        name: "Bash Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["bash", "sh"],
        binary_name: "bash-language-server",
        download_url: "https://registry.npmjs.org/bash-language-server",
        sha256_placeholder: "placeholder:bash-language-server",
        default_args: &["start"],
    },
    ToolchainSpec {
        id: "json-lsp",
        name: "VSCode JSON Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["json", "jsonc"],
        binary_name: "vscode-json-language-server",
        download_url: "https://registry.npmjs.org/vscode-langservers-extracted",
        sha256_placeholder: "placeholder:json-lsp",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "html-lsp",
        name: "VSCode HTML Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["html"],
        binary_name: "vscode-html-language-server",
        download_url: "https://registry.npmjs.org/vscode-langservers-extracted",
        sha256_placeholder: "placeholder:html-lsp",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "css-lsp",
        name: "VSCode CSS Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["css", "scss", "less"],
        binary_name: "vscode-css-language-server",
        download_url: "https://registry.npmjs.org/vscode-langservers-extracted",
        sha256_placeholder: "placeholder:css-lsp",
        default_args: &["--stdio"],
    },
    ToolchainSpec {
        id: "svelte-language-server",
        name: "Svelte Language Server",
        kind: ToolchainKind::Lsp,
        languages: &["svelte"],
        binary_name: "svelteserver",
        download_url: "https://registry.npmjs.org/svelte-language-server",
        sha256_placeholder: "placeholder:svelte-language-server",
        default_args: &["--stdio"],
    },
    // --- DAP Adapters (5) ---
    ToolchainSpec {
        id: "codelldb",
        name: "CodeLLDB (Rust/C/C++/Zig DAP)",
        kind: ToolchainKind::Dap,
        languages: &["rust", "c", "cpp", "zig"],
        binary_name: "codelldb",
        download_url: "https://github.com/vadimcn/codelldb/releases/latest",
        sha256_placeholder: "placeholder:codelldb",
        default_args: &[],
    },
    ToolchainSpec {
        id: "debugpy",
        name: "debugpy (Python DAP)",
        kind: ToolchainKind::Dap,
        languages: &["python"],
        binary_name: "debugpy-adapter",
        download_url: "https://github.com/microsoft/debugpy/releases/latest",
        sha256_placeholder: "placeholder:debugpy",
        default_args: &[],
    },
    ToolchainSpec {
        id: "delve",
        name: "Delve (Go DAP)",
        kind: ToolchainKind::Dap,
        languages: &["go"],
        binary_name: "dlv",
        download_url: "https://github.com/go-delve/delve/releases/latest",
        sha256_placeholder: "placeholder:delve",
        default_args: &["dap"],
    },
    ToolchainSpec {
        id: "js-debug-adapter",
        name: "VSCode JS/TS Debug Adapter",
        kind: ToolchainKind::Dap,
        languages: &["javascript", "typescript"],
        binary_name: "js-debug-adapter",
        download_url: "https://github.com/microsoft/vscode-js-debug/releases/latest",
        sha256_placeholder: "placeholder:js-debug-adapter",
        default_args: &[],
    },
    ToolchainSpec {
        id: "netcoredbg",
        name: "NetCoreDbg (.NET/C# DAP)",
        kind: ToolchainKind::Dap,
        languages: &["csharp", "fsharp"],
        binary_name: "netcoredbg",
        download_url: "https://github.com/Samsung/netcoredbg/releases/latest",
        sha256_placeholder: "placeholder:netcoredbg",
        default_args: &["--interpreter=vscode"],
    },
    // --- Formatters (6) ---
    ToolchainSpec {
        id: "prettier",
        name: "Prettier",
        kind: ToolchainKind::Formatter,
        languages: &[
            "javascript",
            "typescript",
            "json",
            "yaml",
            "markdown",
            "html",
            "css",
        ],
        binary_name: "prettier",
        download_url: "https://registry.npmjs.org/prettier",
        sha256_placeholder: "placeholder:prettier",
        default_args: &["--stdin-filepath"],
    },
    ToolchainSpec {
        id: "stylua",
        name: "StyLua (Lua Formatter)",
        kind: ToolchainKind::Formatter,
        languages: &["lua"],
        binary_name: "stylua",
        download_url: "https://github.com/JohnnyMorganz/StyLua/releases/latest",
        sha256_placeholder: "placeholder:stylua",
        default_args: &["-"],
    },
    ToolchainSpec {
        id: "typstyle",
        name: "typstyle (Typst Formatter)",
        kind: ToolchainKind::Formatter,
        languages: &["typst"],
        binary_name: "typstyle",
        download_url: "https://github.com/Enter-tainer/typstyle/releases/latest",
        sha256_placeholder: "placeholder:typstyle",
        default_args: &[],
    },
    ToolchainSpec {
        id: "rustfmt",
        name: "rustfmt (Rust Formatter)",
        kind: ToolchainKind::Formatter,
        languages: &["rust"],
        binary_name: "rustfmt",
        download_url: "https://static.rust-lang.org/dist/channel-rust-stable.toml",
        sha256_placeholder: "placeholder:rustfmt",
        default_args: &["--edition", "2024"],
    },
    ToolchainSpec {
        id: "clang-format",
        name: "clang-format (C/C++ Formatter)",
        kind: ToolchainKind::Formatter,
        languages: &["c", "cpp", "objc"],
        binary_name: "clang-format",
        download_url: "https://github.com/llvm/llvm-project/releases/latest",
        sha256_placeholder: "placeholder:clang-format",
        default_args: &[],
    },
    ToolchainSpec {
        id: "shfmt",
        name: "shfmt (Shell Formatter)",
        kind: ToolchainKind::Formatter,
        languages: &["bash", "sh"],
        binary_name: "shfmt",
        download_url: "https://github.com/mvdan/sh/releases/latest",
        sha256_placeholder: "placeholder:shfmt",
        default_args: &[],
    },
    // --- Linters (4) ---
    ToolchainSpec {
        id: "ruff",
        name: "Ruff (Python Linter & Formatter)",
        kind: ToolchainKind::Linter,
        languages: &["python"],
        binary_name: "ruff",
        download_url: "https://github.com/astral-sh/ruff/releases/latest",
        sha256_placeholder: "placeholder:ruff",
        default_args: &["server"],
    },
    ToolchainSpec {
        id: "biome",
        name: "Biome (JS/TS/JSON/CSS Linter & Formatter)",
        kind: ToolchainKind::Linter,
        languages: &["javascript", "typescript", "json", "css"],
        binary_name: "biome",
        download_url: "https://github.com/biomejs/biome/releases/latest",
        sha256_placeholder: "placeholder:biome",
        default_args: &["lsp-proxy"],
    },
    ToolchainSpec {
        id: "shellcheck",
        name: "ShellCheck (Shell Linter)",
        kind: ToolchainKind::Linter,
        languages: &["bash", "sh"],
        binary_name: "shellcheck",
        download_url: "https://github.com/koalaman/shellcheck/releases/latest",
        sha256_placeholder: "placeholder:shellcheck",
        default_args: &["--format=json"],
    },
    ToolchainSpec {
        id: "golangci-lint",
        name: "golangci-lint (Go Linter)",
        kind: ToolchainKind::Linter,
        languages: &["go"],
        binary_name: "golangci-lint",
        download_url: "https://github.com/golangci/golangci-lint/releases/latest",
        sha256_placeholder: "placeholder:golangci-lint",
        default_args: &["run", "--out-format=json"],
    },
];

/// Declarative `:Mason` toolchain registry supporting lookup, filtering, and `NetGate` validation.
#[derive(Debug, Clone)]
pub struct ToolchainRegistry {
    specs: Vec<ToolchainSpec>,
}

impl Default for ToolchainRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ToolchainRegistry {
    /// Creates a registry pre-populated with [`BUILTIN_TOOLCHAINS`].
    #[must_use]
    pub fn builtin() -> Self {
        Self {
            specs: BUILTIN_TOOLCHAINS.to_vec(),
        }
    }

    /// Returns all registered toolchain specifications.
    #[must_use]
    pub fn all(&self) -> &[ToolchainSpec] {
        &self.specs
    }

    /// Looks up a tool by its canonical ID (case-insensitive).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ToolchainSpec> {
        self.specs
            .iter()
            .find(|spec| spec.id.eq_ignore_ascii_case(id))
    }

    /// Returns all tools matching `kind`.
    #[must_use]
    pub fn by_kind(&self, kind: ToolchainKind) -> Vec<&ToolchainSpec> {
        self.specs.iter().filter(|spec| spec.kind == kind).collect()
    }

    /// Returns all tools supporting `language_id` (including `"*"` wildcard tools).
    #[must_use]
    pub fn for_language(&self, language_id: &str) -> Vec<&ToolchainSpec> {
        self.specs
            .iter()
            .filter(|spec| spec.supports_language(language_id))
            .collect()
    }

    /// Returns all tools supporting `language_id` restricted to `kind`.
    #[must_use]
    pub fn for_language_and_kind(
        &self,
        language_id: &str,
        kind: ToolchainKind,
    ) -> Vec<&ToolchainSpec> {
        self.specs
            .iter()
            .filter(|spec| spec.kind == kind && spec.supports_language(language_id))
            .collect()
    }

    /// Validates the download URL for tool `id` against [`NetGate`].
    pub fn validate_download_url(
        &self,
        id: &str,
        gate: &NetGate,
    ) -> Result<String, ToolchainError> {
        let spec = self
            .get(id)
            .ok_or_else(|| ToolchainError::UnknownTool(id.to_owned()))?;
        Ok(validate_download_url(spec, gate)?)
    }
}

/// Searches the process `PATH` for `binary_name`, accounting for platform executable extensions.
#[must_use]
pub fn detect_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    detect_in_paths(binary_name, &dirs)
}

/// Searches an explicit list of directories for `binary_name`.
///
/// Useful for both `:Mason` private bin directories and deterministic tests.
#[must_use]
pub fn detect_in_paths(binary_name: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    if binary_name.is_empty() {
        return None;
    }

    let candidates = candidate_binary_names(binary_name);
    for dir in search_dirs {
        for name in &candidates {
            let full = dir.join(name);
            if is_executable_file(&full) {
                return Some(full);
            }
        }
    }
    None
}

fn candidate_binary_names(binary_name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        if Path::new(binary_name).extension().is_none() {
            let mut names = Vec::new();
            let pathext =
                std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
            for ext in pathext.split(';').filter(|e| !e.is_empty()) {
                let lower = format!("{binary_name}{}", ext.to_ascii_lowercase());
                if !names.contains(&lower) {
                    names.push(lower);
                }
                let exact = format!("{binary_name}{ext}");
                if !names.contains(&exact) {
                    names.push(exact);
                }
            }
            names.push(binary_name.to_owned());
            return names;
        }
        vec![binary_name.to_owned()]
    }
    #[cfg(not(windows))]
    {
        vec![binary_name.to_owned()]
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file()
}

/// Stage classification inside [`FormatterPipeline`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PipelineStageKind {
    /// Source formatter that rewrites buffer text.
    Formatter,
    /// Linter that inspects buffer text and reports diagnostics.
    Linter,
}

/// Execution strategy when multiple steps are configured for a filetype.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StopPolicy {
    /// Run every configured step in order.
    #[default]
    RunAll,
    /// Stop executing further steps in this chain after the first step succeeds.
    StopAfterFirstSuccess,
}

/// Single formatter or linter step inside a [`FiletypeChain`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatterStep {
    /// Canonical tool identifier (matching `:Mason` registry when available).
    pub tool_id: String,
    /// Executable name or absolute path.
    pub binary: String,
    /// Command-line arguments passed to the tool.
    pub args: Vec<String>,
    /// Whether this step formats text or lints it.
    pub kind: PipelineStageKind,
    /// Whether the tool accepts source input on stdin.
    pub stdin_capable: bool,
}

/// Ordered formatter and linter chain configured for a single filetype.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiletypeChain {
    /// Canonical language / filetype ID (e.g., `"rust"`, `"markdown"`, `"python"`).
    pub filetype: String,
    /// Ordered sequence of formatter/linter steps.
    pub steps: Vec<FormatterStep>,
    /// Policy controlling whether execution continues after a successful step.
    pub stop_policy: StopPolicy,
}

/// Embedded language block inside a host document (e.g., fenced Rust block in Markdown or Typst).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectedBlock {
    /// Inclusive starting byte offset within the host document.
    pub host_range_start: usize,
    /// Exclusive ending byte offset within the host document.
    pub host_range_end: usize,
    /// Embedded block language ID (e.g., `"rust"`, `"python"`).
    pub language: String,
}

/// One scheduled tool invocation emitted by [`FormatterPipeline::plan_for_document`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedInvocation {
    /// `None` for the whole host document, or `Some((start, end))` for an injected code block.
    pub target_range: Option<(usize, usize)>,
    /// Language ID that matched this invocation.
    pub language: String,
    /// Concrete tool step to execute.
    pub step: FormatterStep,
}

/// `conform.nvim`-style ordered formatter & linter pipeline per filetype, including
/// support for formatting/linting injected language blocks (such as code fences in Markdown/Typst).
#[derive(Debug, Clone, Default)]
pub struct FormatterPipeline {
    chains: BTreeMap<String, FiletypeChain>,
}

impl FormatterPipeline {
    /// Creates an empty pipeline with no pre-configured filetype chains.
    #[must_use]
    pub fn new() -> Self {
        Self {
            chains: BTreeMap::new(),
        }
    }

    /// Creates a pipeline populated with sensible Ecclesia defaults across major languages.
    #[must_use]
    pub fn with_defaults() -> Self {
        let mut pipeline = Self::new();

        pipeline.set_chain(FiletypeChain {
            filetype: "rust".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![FormatterStep {
                tool_id: "rustfmt".to_owned(),
                binary: "rustfmt".to_owned(),
                args: vec!["--edition".to_owned(), "2024".to_owned()],
                kind: PipelineStageKind::Formatter,
                stdin_capable: true,
            }],
        });

        pipeline.set_chain(FiletypeChain {
            filetype: "typst".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![FormatterStep {
                tool_id: "typstyle".to_owned(),
                binary: "typstyle".to_owned(),
                args: Vec::new(),
                kind: PipelineStageKind::Formatter,
                stdin_capable: true,
            }],
        });

        pipeline.set_chain(FiletypeChain {
            filetype: "python".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![
                FormatterStep {
                    tool_id: "ruff".to_owned(),
                    binary: "ruff".to_owned(),
                    args: vec!["check".to_owned(), "--fix".to_owned(), "-".to_owned()],
                    kind: PipelineStageKind::Linter,
                    stdin_capable: true,
                },
                FormatterStep {
                    tool_id: "ruff".to_owned(),
                    binary: "ruff".to_owned(),
                    args: vec!["format".to_owned(), "-".to_owned()],
                    kind: PipelineStageKind::Formatter,
                    stdin_capable: true,
                },
            ],
        });

        pipeline.set_chain(FiletypeChain {
            filetype: "lua".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![FormatterStep {
                tool_id: "stylua".to_owned(),
                binary: "stylua".to_owned(),
                args: vec!["-".to_owned()],
                kind: PipelineStageKind::Formatter,
                stdin_capable: true,
            }],
        });

        pipeline.set_chain(FiletypeChain {
            filetype: "markdown".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![FormatterStep {
                tool_id: "prettier".to_owned(),
                binary: "prettier".to_owned(),
                args: vec!["--parser".to_owned(), "markdown".to_owned()],
                kind: PipelineStageKind::Formatter,
                stdin_capable: true,
            }],
        });

        for js_lang in ["javascript", "typescript", "json", "css", "html", "yaml"] {
            pipeline.set_chain(FiletypeChain {
                filetype: js_lang.to_owned(),
                stop_policy: StopPolicy::StopAfterFirstSuccess,
                steps: vec![
                    FormatterStep {
                        tool_id: "biome".to_owned(),
                        binary: "biome".to_owned(),
                        args: vec!["format".to_owned(), "--stdin-file-path".to_owned()],
                        kind: PipelineStageKind::Formatter,
                        stdin_capable: true,
                    },
                    FormatterStep {
                        tool_id: "prettier".to_owned(),
                        binary: "prettier".to_owned(),
                        args: vec!["--stdin-filepath".to_owned()],
                        kind: PipelineStageKind::Formatter,
                        stdin_capable: true,
                    },
                ],
            });
        }

        for c_lang in ["c", "cpp"] {
            pipeline.set_chain(FiletypeChain {
                filetype: c_lang.to_owned(),
                stop_policy: StopPolicy::RunAll,
                steps: vec![FormatterStep {
                    tool_id: "clang-format".to_owned(),
                    binary: "clang-format".to_owned(),
                    args: Vec::new(),
                    kind: PipelineStageKind::Formatter,
                    stdin_capable: true,
                }],
            });
        }

        pipeline.set_chain(FiletypeChain {
            filetype: "bash".to_owned(),
            stop_policy: StopPolicy::RunAll,
            steps: vec![
                FormatterStep {
                    tool_id: "shellcheck".to_owned(),
                    binary: "shellcheck".to_owned(),
                    args: vec!["--format=json".to_owned(), "-".to_owned()],
                    kind: PipelineStageKind::Linter,
                    stdin_capable: true,
                },
                FormatterStep {
                    tool_id: "shfmt".to_owned(),
                    binary: "shfmt".to_owned(),
                    args: Vec::new(),
                    kind: PipelineStageKind::Formatter,
                    stdin_capable: true,
                },
            ],
        });

        pipeline
    }

    /// Inserts or replaces the configured chain for `chain.filetype`.
    pub fn set_chain(&mut self, mut chain: FiletypeChain) {
        chain.filetype = chain.filetype.to_ascii_lowercase();
        self.chains.insert(chain.filetype.clone(), chain);
    }

    /// Returns the chain configured for `filetype`, if any.
    #[must_use]
    pub fn chain_for(&self, filetype: &str) -> Option<&FiletypeChain> {
        self.chains.get(&filetype.to_ascii_lowercase())
    }

    /// Plans the ordered sequence of tool invocations for a host document and any injected blocks.
    ///
    /// Injected blocks are scheduled in **reverse byte-offset order** before the host document
    /// pass so formatting edits to inner code blocks never invalidate earlier block offsets.
    #[must_use]
    pub fn plan_for_document(
        &self,
        host_filetype: &str,
        injected_blocks: &[InjectedBlock],
        stage_filter: Option<PipelineStageKind>,
    ) -> Vec<PlannedInvocation> {
        let mut plan = Vec::new();

        // Sort injected blocks in descending byte order so edits apply safely bottom-up.
        let mut sorted_blocks: Vec<&InjectedBlock> = injected_blocks.iter().collect();
        sorted_blocks.sort_by(|a, b| {
            b.host_range_start
                .cmp(&a.host_range_start)
                .then_with(|| b.host_range_end.cmp(&a.host_range_end))
        });

        for block in sorted_blocks {
            if let Some(chain) = self.chain_for(&block.language) {
                for step in &chain.steps {
                    if stage_filter.is_some_and(|want| step.kind != want) {
                        continue;
                    }
                    plan.push(PlannedInvocation {
                        target_range: Some((block.host_range_start, block.host_range_end)),
                        language: chain.filetype.clone(),
                        step: step.clone(),
                    });
                }
            }
        }

        if let Some(host_chain) = self.chain_for(host_filetype) {
            for step in &host_chain.steps {
                if stage_filter.is_some_and(|want| step.kind != want) {
                    continue;
                }
                plan.push(PlannedInvocation {
                    target_range: None,
                    language: host_chain.filetype.clone(),
                    step: step.clone(),
                });
            }
        }

        plan
    }
}
