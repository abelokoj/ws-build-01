//! Centralized styled UI foundation for Ecclesia Editor (`DESIGN.md`).
//!
//! `nsh-base` supplies unstyled, accessible native behavior; this crate provides the single
//! app-owned look across Windows, macOS, and Linux via semantic OKLCH theme tokens, unified
//! monochrome SVG icons, and reusable controls.

pub mod controls;
pub mod icons;
pub mod scrollbar;
pub mod theme;
