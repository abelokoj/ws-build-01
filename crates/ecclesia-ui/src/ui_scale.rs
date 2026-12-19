#![forbid(unsafe_code)]
//! Process-wide live Interface Scale (`50%..=300%`) and UI Font Size (`10..=24 px`) coordination
//! hook matching `EcclesiaPDF`'s `theme::apply_ui_scaling` design.
//!
//! All platform backend calls (`nsh_platform_windows::set_ui_zoom` and
//! `nsh_platform_windows::set_ui_font_scale`) stay isolated in `crates/ecclesia-app` so
//! `ecclesia-ui` and `ecclesia-shell` remain 100% `#![forbid(unsafe_code)]` and cross-platform.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

/// Default overall interface scale percentage (`100%`).
pub const DEFAULT_UI_ZOOM_PCT: u16 = 100;
/// Minimum overall interface scale percentage (`50%`).
pub const MIN_UI_ZOOM_PCT: u16 = 50;
/// Maximum overall interface scale percentage (`300%`).
pub const MAX_UI_ZOOM_PCT: u16 = 300;
/// Default button step size for interface scale adjustments (`10%`).
pub const UI_ZOOM_STEP_PCT: u16 = 10;

/// Default base UI font size in logical pixels (`14 px`, matches `EcclesiaPDF`).
pub const DEFAULT_UI_FONT_SIZE_PX: u16 = 14;
/// Minimum base UI font size in logical pixels (`10 px`).
pub const MIN_UI_FONT_SIZE_PX: u16 = 10;
/// Maximum base UI font size in logical pixels (`24 px`).
pub const MAX_UI_FONT_SIZE_PX: u16 = 24;
/// Default button step size for base UI font size adjustments (`1 px`).
pub const UI_FONT_SIZE_STEP_PX: u16 = 1;

static ACTIVE_UI_ZOOM_PCT: AtomicU16 = AtomicU16::new(DEFAULT_UI_ZOOM_PCT);
static ACTIVE_UI_FONT_SIZE_PX: AtomicU16 = AtomicU16::new(DEFAULT_UI_FONT_SIZE_PX);

/// Platform callback (`ecclesia-app`) applying `(zoom_factor, font_scale_override)` live across
/// all open OS windows without restarting.
static OS_UI_SCALE_APPLIER: OnceLock<fn(f32, Option<f32>)> = OnceLock::new();

/// Clamps an overall interface scale percentage into `[50, 300]`.
#[must_use]
pub const fn clamp_ui_zoom_pct(pct: u16) -> u16 {
    if pct < MIN_UI_ZOOM_PCT {
        MIN_UI_ZOOM_PCT
    } else if pct > MAX_UI_ZOOM_PCT {
        MAX_UI_ZOOM_PCT
    } else {
        pct
    }
}

/// Clamps a base UI font size in pixels into `[10, 24]`.
#[must_use]
pub const fn clamp_ui_font_size_px(px_size: u16) -> u16 {
    if px_size < MIN_UI_FONT_SIZE_PX {
        MIN_UI_FONT_SIZE_PX
    } else if px_size > MAX_UI_FONT_SIZE_PX {
        MAX_UI_FONT_SIZE_PX
    } else {
        px_size
    }
}

/// Returns `true` on platforms where the native backend multiplies window DPI directly
/// (`nsh-platform-windows` on Windows). On macOS and Linux, the shell wraps its root view in a
/// pure-NSH GPU scale container so live `50%..=300%` Interface Scale works cross-platform too.
#[must_use]
pub const fn platform_handles_native_ui_zoom() -> bool {
    cfg!(target_os = "windows")
}

/// Computes the GPU scale factor applied by the cross-platform fallback wrapper on macOS and
/// Linux (`1.0` on Windows where the native DPI backend already scales the entire window).
#[must_use]
pub fn cross_platform_fallback_scale(zoom_pct: u16, font_size_px: u16) -> f32 {
    if platform_handles_native_ui_zoom() {
        return 1.0;
    }
    let zoom = ui_zoom_factor(zoom_pct);
    let font_ratio =
        f32::from(clamp_ui_font_size_px(font_size_px)) / f32::from(DEFAULT_UI_FONT_SIZE_PX);
    (zoom * font_ratio).clamp(0.5, 3.0)
}

/// Converts a percentage (`50..=300`) into a floating-point UI zoom multiplier (`0.5..=3.0`).
#[must_use]
pub fn ui_zoom_factor(pct: u16) -> f32 {
    f32::from(clamp_ui_zoom_pct(pct)) / 100.0
}

/// Converts a UI font size (`10..=24`) into an optional NSH `font_scale` multiplier (`None` at
/// default `14 px` so the app follows the OS text scale cleanly).
#[must_use]
pub fn ui_font_scale_override(px_size: u16) -> Option<f32> {
    let clamped = clamp_ui_font_size_px(px_size);
    if clamped == DEFAULT_UI_FONT_SIZE_PX {
        None
    } else {
        Some(f32::from(clamped) / f32::from(DEFAULT_UI_FONT_SIZE_PX))
    }
}

/// Returns the active overall interface scale percentage (`50..=300`).
#[must_use]
pub fn active_ui_zoom_pct() -> u16 {
    ACTIVE_UI_ZOOM_PCT.load(Ordering::Relaxed)
}

/// Returns the active base UI font size in logical pixels (`10..=24`).
#[must_use]
pub fn active_ui_font_size_px() -> u16 {
    ACTIVE_UI_FONT_SIZE_PX.load(Ordering::Relaxed)
}

/// Updates the stored UI scale atomics without invoking the platform backend (useful for tests).
pub fn set_ui_scale_quiet(zoom_pct: u16, font_size_px: u16) {
    ACTIVE_UI_ZOOM_PCT.store(clamp_ui_zoom_pct(zoom_pct), Ordering::Relaxed);
    ACTIVE_UI_FONT_SIZE_PX.store(clamp_ui_font_size_px(font_size_px), Ordering::Relaxed);
}

/// Registers the desktop binary's live UI scale applier.
pub fn register_os_ui_scale_applier(applier: fn(f32, Option<f32>)) {
    let _ = OS_UI_SCALE_APPLIER.set(applier);
}

/// Applies overall interface zoom (`50%..=300%`) and base UI font size (`10..=24 px`) live across
/// every open window in this process.
pub fn apply_os_ui_scale(zoom_pct: u16, font_size_px: u16) {
    let clamped_zoom = clamp_ui_zoom_pct(zoom_pct);
    let clamped_font = clamp_ui_font_size_px(font_size_px);
    set_ui_scale_quiet(clamped_zoom, clamped_font);
    if let Some(applier) = OS_UI_SCALE_APPLIER.get() {
        applier(
            ui_zoom_factor(clamped_zoom),
            ui_font_scale_override(clamped_font),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_zoom_and_font_size_clamp_and_convert_cleanly() {
        assert_eq!(clamp_ui_zoom_pct(10), MIN_UI_ZOOM_PCT);
        assert_eq!(clamp_ui_zoom_pct(100), 100);
        assert_eq!(clamp_ui_zoom_pct(125), 125);
        assert_eq!(clamp_ui_zoom_pct(500), MAX_UI_ZOOM_PCT);
        assert!((ui_zoom_factor(150) - 1.5).abs() < 1e-6);

        assert_eq!(clamp_ui_font_size_px(4), MIN_UI_FONT_SIZE_PX);
        assert_eq!(clamp_ui_font_size_px(14), DEFAULT_UI_FONT_SIZE_PX);
        assert_eq!(clamp_ui_font_size_px(40), MAX_UI_FONT_SIZE_PX);
        assert_eq!(ui_font_scale_override(14), None);
        assert!(ui_font_scale_override(21).is_some_and(|scale| (scale - 1.5).abs() < 1e-5));
    }
}
