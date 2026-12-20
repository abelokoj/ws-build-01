# Third-Party Notices

Ecclesia Editor builds on open-source libraries, compilers, icon sets, and fonts. Their respective licenses and notices apply to each component.

## Native UI & Rendering
- **NSH (`nsh-core`, `nsh-base`, `nsh-engine`, `nsh-platform-*`, `nsh-testing`)**: [longbridge/nsh](https://github.com/longbridge/nsh) (Apache-2.0)

## Document Typesetting & Syntax Highlighting
- **Typst (`typst`, `typst-ide`, `typst-layout`, `typst-render`, `typst-html`, `typst-pdf`, `typst-svg`, `typst-kit`)**: [typst/typst](https://github.com/typst/typst) (Apache-2.0)
- **Tinymist (optional external LSP toolchain)**: [Myriad-Dreamin/tinymist](https://github.com/Myriad-Dreamin/tinymist) (Apache-2.0)
- **pygments-rs**: 597-language Rust syntax lexer library

## Bundled Fonts
- **Maple Mono NF**: SIL Open Font License 1.1 (see `platforms/windows/Assets/fonts/MapleMono-OFL.txt`)
- **Fira Math**: SIL Open Font License 1.1 (see `platforms/windows/Assets/fonts/FiraMath-OFL.txt`)

## Icons
- **Lucide**: ISC License ([lucide.dev](https://lucide.dev))

## Rust Crates
All direct and transitive Rust crate licenses are audited via `deny.toml` (`cargo deny check`).
