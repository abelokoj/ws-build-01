# Ecclesia Editor

A fast, lightweight, local-first native code, prose, and Typst editor written in pure Rust for Windows, macOS, and Linux.

## Key Capabilities

- **Dual-tier text engine (`crates/text`):** SumTree rope for active editing paired with a lazy piece-tree for multi-gigabyte files, branching undo history, and two-way multi-buffer editing.
- **Native GPU desktop interface (`crates/ui`, `crates/shell`, `crates/app`):** Pure Rust NSH shell with calibrated OKLCH light/dark/high-contrast themes, multi-workspace hibernation, tab stacking, tiling, smooth scrolling, and process-wide UI scaling (`50%` to `300%`).
- **Embedded Typst 0.15.1 studio (`crates/typst`):** In-process Typst compilation, zero-PNG RGBA live preview with 1:1 HiDPI viewport-band rasterization and bounded LRU memory, bidirectional SyncTeX, interactive selectable/resizable documentation hover with full standard library reflection, multi-level inline math rendering, symbol catalog, and PDF/SVG/PNG/HTML export.
- **Universal syntax highlighting & search (`crates/editor`, `crates/search`, `crates/syntax`):** 597 built-in language lexers, fast workspace search & replace, fuzzy file/symbol picker, offline spell check, inline diff peek, and split diff viewer.
- **Developer workflow tools (`crates/git`, `crates/lsp`, `crates/dap`, `crates/terminal`, `crates/modal`, `crates/notes`, `crates/security`):** Git gutter & timeline history, LSP/DAP client integration, integrated terminal, modal editing engine, crash-safe persistent buffer notes, and privacy screen-capture protection.

## Repository Layout

```text
EcclesiaEditor/
├── .cargo/config.toml        # `cargo xtask` alias
├── app/nsh.json              # NSH desktop application manifest
├── crates/
│   ├── app/                  # Desktop executable (`ecclesia-editor`) & OS bridges
│   ├── cli/                  # Headless CLI (`ecclesia-editor-cli`)
│   ├── ui/                   # Semantic themes, SVG icon packs, scrollbars, controls
│   ├── shell/                # Workbench UI, panels, settings, Typst preview & hover
│   ├── editor/               # Syntax highlighter & word-count engine
│   ├── text/                 # SumTree rope, lazy piece-tree, undo DAG, multi-buffer
│   ├── syntax/               # Outline, structure, prose analysis, compositor
│   ├── search/               # Find/replace, fuzzy picker, spellcheck, text tools
│   ├── modal/                # Modal keybinding & motion engine
│   ├── typst/                # Embedded Typst 0.15.1 compiler, reflection & studio
│   ├── notes/                # Persistent SQLite/WAL notes & journal
│   ├── git/                  # Git status, diff hunks, gutter, commit & merge tools
│   ├── forge/                # Git forge workflow helpers
│   ├── lsp/                  # Language Server Protocol client & codec
│   ├── dap/                  # Debug Adapter Protocol client & breakpoints
│   ├── terminal/             # Integrated terminal grid & shell profiles
│   ├── remote/               # SSH, WSL, and container workspace helpers
│   ├── security/             # Workspace trust, policy & secret vault
│   ├── ext/                  # Snippets, themes, EditorConfig, Emmet & sandbox
│   ├── net/                  # Network policy gate (air-gapped offline support)
│   └── xtask/                # Zero-dependency Rust build/verify/package CLI
├── platforms/
│   └── windows/              # Inno Setup, WiX, MSIX, icons, bundled fonts
└── vendor/
    └── nsh-platform-windows/ # Local NSH Windows platform patches
```

## Build & Verification Commands

```powershell
# Format check, strict clippy (-D warnings), and workspace unit tests
cargo xtask verify

# Include full headless desktop E2E tests
cargo xtask verify --e2e

# Format all workspace crates
cargo xtask fmt

# Build release binaries and package the versioned Windows installer
cargo xtask dist --build
```
