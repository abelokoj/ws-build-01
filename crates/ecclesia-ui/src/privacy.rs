#![forbid(unsafe_code)]
//! Process-wide Privacy Shield ("Prevent Screenshots & Screen Recording") reactive coordination
//! hook (desktop equivalent of mobile `FLAG_SECURE`).
//!
//! All OS window FFI (`SetWindowDisplayAffinity` on Windows, `NSWindow.sharingType` on macOS)
//! stays strictly isolated in `crates/ecclesia-app/src/privacy_shield.rs` so `ecclesia-ui` and
//! `ecclesia-shell` remain 100% `#![forbid(unsafe_code)]`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Result returned by the platform screen-capture protection applier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyShieldReport {
    /// Requested protection state (`true` = block screenshots and screen recording).
    pub enabled: bool,
    /// `true` on platforms with a native OS window-capture exclusion API (Windows, macOS).
    pub supported: bool,
    /// Number of live top-level OS windows updated during this pass.
    pub windows_updated: usize,
    /// Short human-readable description of the active protection mechanism.
    pub mode_label: &'static str,
}

impl PrivacyShieldReport {
    /// Fallback report used before a desktop platform applier is registered (e.g. unit tests).
    #[must_use]
    pub const fn fallback(enabled: bool) -> Self {
        #[cfg(target_os = "windows")]
        let (supported, mode_label) = (
            true,
            if enabled {
                "Exclude from Capture"
            } else {
                "Off"
            },
        );
        #[cfg(target_os = "macos")]
        let (supported, mode_label) = (
            true,
            if enabled {
                "NSWindowSharingNone"
            } else {
                "Off"
            },
        );
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let (supported, mode_label) = (
            false,
            if enabled {
                "Compositor-Dependent"
            } else {
                "Off"
            },
        );

        Self {
            enabled,
            supported,
            windows_updated: 0,
            mode_label,
        }
    }
}

/// Process-wide desired Privacy Shield state (defaults to `false` until enabled by user setting).
static PRIVACY_SHIELD_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Registered platform callback (`ecclesia-app`) applying screen-capture protection to all live
/// top-level OS windows of this process instantaneously without restart.
static OS_PRIVACY_APPLIER: OnceLock<fn(bool) -> PrivacyShieldReport> = OnceLock::new();

/// Returns `true` when Privacy Shield (prevent screenshots & screen recording) is currently active.
#[must_use]
pub fn is_privacy_shield_active() -> bool {
    PRIVACY_SHIELD_ACTIVE.load(Ordering::Relaxed)
}

/// Updates the process-wide Privacy Shield atomic state without invoking OS FFI.
pub fn set_privacy_shield_quiet(enabled: bool) {
    PRIVACY_SHIELD_ACTIVE.store(enabled, Ordering::Relaxed);
}

/// Registers the desktop binary's OS screen-capture protection callback.
pub fn register_os_privacy_applier(applier: fn(bool) -> PrivacyShieldReport) {
    let _ = OS_PRIVACY_APPLIER.set(applier);
}

/// Applies Privacy Shield (`enabled`) across every live OS window of this process instantaneously.
pub fn apply_os_privacy_shield(enabled: bool) -> PrivacyShieldReport {
    set_privacy_shield_quiet(enabled);
    if let Some(applier) = OS_PRIVACY_APPLIER.get() {
        applier(enabled)
    } else {
        PrivacyShieldReport::fallback(enabled)
    }
}

/// Re-applies the current [`is_privacy_shield_active`] policy to all currently open OS windows
/// (called immediately after opening the main window, standalone Settings window, detached preview
/// window, or speaker notes window so newly created windows are shielded on first paint).
pub fn refresh_open_window_privacy_shield() -> PrivacyShieldReport {
    let enabled = is_privacy_shield_active();
    if let Some(applier) = OS_PRIVACY_APPLIER.get() {
        applier(enabled)
    } else {
        PrivacyShieldReport::fallback(enabled)
    }
}

/// Platform-accurate subtitle shown in Settings explaining how Privacy Shield works on this OS.
#[must_use]
pub const fn platform_privacy_shield_support_note() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Blocks Snipping Tool (Win+Shift+S), PrintScreen, OBS, and Zoom/Teams/Meet/Discord screen sharing across all open windows (Windows SetWindowDisplayAffinity)"
    }
    #[cfg(target_os = "macos")]
    {
        "Hides all open Ecclesia Editor windows from macOS screenshots and screen recording (NSWindowSharingNone)"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "Requests screen-capture exclusion where supported; note that Linux X11/Wayland compositors may still permit privileged root capture"
    }
}

/// Builds a concise toast notification describing the result of toggling Privacy Shield.
#[must_use]
pub fn privacy_shield_toast_message(report: PrivacyShieldReport) -> &'static str {
    if !report.enabled {
        "Privacy Shield OFF: Screenshots & screen recording allowed"
    } else if !report.supported {
        "Privacy Shield enabled (Linux X11/Wayland compositors may still allow root capture)"
    } else if report.mode_label == "Blackout Monitor" {
        "Privacy Shield ON: Window contents blacked out in screenshots & screen recordings"
    } else {
        "Privacy Shield ON: Screenshots & screen recording blocked across all open windows"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_shield_atomic_state_toggles_cleanly() {
        let prev = is_privacy_shield_active();
        set_privacy_shield_quiet(true);
        assert!(is_privacy_shield_active());
        set_privacy_shield_quiet(false);
        assert!(!is_privacy_shield_active());
        set_privacy_shield_quiet(prev);
    }

    #[test]
    fn privacy_shield_toast_and_support_note_are_clear_and_non_empty() {
        assert!(!platform_privacy_shield_support_note().is_empty());
        assert!(
            privacy_shield_toast_message(PrivacyShieldReport {
                enabled: true,
                supported: true,
                windows_updated: 1,
                mode_label: "Exclude from Capture",
            })
            .contains("Privacy Shield ON")
        );
        assert!(
            privacy_shield_toast_message(PrivacyShieldReport {
                enabled: true,
                supported: false,
                windows_updated: 0,
                mode_label: "Compositor-Dependent",
            })
            .contains("Linux")
        );
        assert!(
            privacy_shield_toast_message(PrivacyShieldReport {
                enabled: false,
                supported: true,
                windows_updated: 1,
                mode_label: "Off",
            })
            .contains("Privacy Shield OFF")
        );
    }
}
