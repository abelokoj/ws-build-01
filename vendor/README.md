# Vendored Dependencies

This directory contains minimal local source patches for upstream libraries used by Ecclesia Editor.

## `nsh-platform-windows/`

- **Upstream:** [longbridge/nsh](https://github.com/longbridge/nsh) (`v0.9.0`, commit `24aaed6`)
- **Wired via:** `[patch."https://github.com/longbridge/nsh"]` in root `Cargo.toml`
- **Local patches applied:**
  1. Live process-wide UI zoom scale (`50%` to `300%`) and independent UI font scale support (`src/app.rs`, `src/surface.rs`, `src/window.rs`, `src/lib.rs`).
  2. High-quality cubic Direct2D interpolation threshold (`D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC`) for downscaled document preview pages (`src/image.rs`).
