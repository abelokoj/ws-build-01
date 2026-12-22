# Ecclesia Editor

A fast, lightweight, local-first native code, prose, and Typst editor written in pure Rust for Windows, macOS, and Linux.

## Key Capabilities

- **Dual-tier text engine (`crates/text`):** SumTree rope for active editing paired with a lazy piece-tree for multi-gigabyte files, branching undo history, and two-way multi-buffer editing.
- **Native GPU desktop interface (`crates/ui`, `crates/shell`, `crates/app`):** Pure Rust NSH shell with calibrated OKLCH light/dark/high-contrast themes, 13 GPU-composited cursor trail styles with a live in-app Settings preview gallery, multi-workspace hibernation, tab stacking, tiling, smooth scrolling, and process-wide UI scaling (`50%` to `300%`).
- **Embedded Typst 0.15.1 studio (`crates/typst`):** In-process Typst compilation, zero-PNG RGBA live preview with 1:1 HiDPI viewport-band rasterization and bounded LRU memory, bidirectional SyncTeX, interactive selectable/resizable documentation hover with full standard library reflection, multi-level inline math rendering, symbol catalog, and PDF/SVG/PNG/HTML export.
- **Universal syntax highlighting & search (`crates/editor`, `crates/search`, `crates/syntax`):** 597 built-in language lexers, fast workspace search & replace, fuzzy file/symbol picker, offline spell check, inline diff peek, and split diff viewer.
- **Developer workflow tools (`crates/git`, `crates/lsp`, `crates/dap`, `crates/terminal`, `crates/modal`, `crates/notes`, `crates/security`):** Git gutter & timeline history, LSP/DAP client integration, integrated terminal, modal editing engine, crash-safe persistent buffer notes, and privacy screen-capture protection.

## Cursor Trail Animations

Ecclesia Editor ships with **Off** plus **13 native GPU-composited cursor trail styles** powered by NSH's compositor-thread animation graph (`0%` idle CPU, zero layout reflow, and a live 2x7 interactive preview gallery inside **Settings > Typst & Preview > Cursor Trail Style**). The showcase below adapts automatically to your GitHub Dark or Light theme:

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="app/assets/cursor-trails-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset="app/assets/cursor-trails-light.webp">
    <img alt="Ecclesia Editor GPU-composited cursor trail styles (0 Off plus #1 Elastic through #13 Tornado)" src="app/assets/cursor-trails-dark.webp" width="100%">
  </picture>
</p>

**Included styles:** `0 Off` | `#1 Elastic` *(Default, 4-corner spring stretch)* | `#2 Meteor` *(tapered luminous tail)* | `#3 Ember` *(flickering flame & rising embers)* | `#4 Stardust` *(twinkling 4- & 5-point stars)* | `#5 Afterglow` *(stepped fading ghosts)* | `#6 Ripple` *(expanding sonar rings)* | `#7 Ink` *(calligraphic quill stroke)* | `#8 Laser` *(glowing sightline beam)* | `#9 Crosshair` *(target-lock guides)* | `#10 Pulse` *(soft focus halo)* | `#11 Breeze` *(sweeping wind streamlines)* | `#12 Dust` *(billowing soft dust puffs)* | `#13 Tornado` *(swirling spiral vortex)*

<details>
<summary>View both Dark Mode and Light Mode animations explicitly</summary>

#### Dark Mode
<p align="center">
  <img alt="Ecclesia Editor cursor trail styles in Dark Mode" src="app/assets/cursor-trails-dark.webp" width="100%">
</p>

#### Light Mode
<p align="center">
  <img alt="Ecclesia Editor cursor trail styles in Light Mode" src="app/assets/cursor-trails-light.webp" width="100%">
</p>

</details>

## Repository Layout

```text
EcclesiaEditor/
├── .cargo/config.toml        # `cargo xtask` alias
├── app/
│   ├── nsh.json              # NSH desktop application manifest
│   └── assets/               # README Dark/Light cursor trail showcase animations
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
