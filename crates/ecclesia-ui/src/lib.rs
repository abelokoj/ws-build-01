//! Centralized styled UI foundation for Ecclesia Editor (`DESIGN.md`).
//!
//! `nsh-base` supplies unstyled, accessible native behavior; this crate provides the single
//! app-owned look across Windows, macOS, and Linux via semantic OKLCH theme tokens, unified
//! monochrome SVG icons, and reusable controls.

pub mod app_icons;
pub mod controls;
pub mod file_icons;
pub mod icons;
pub mod privacy;
pub mod rail_icons;
pub mod scrollbar;
pub mod theme;
pub mod ui_scale;
