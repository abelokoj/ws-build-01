//! Native OS screen-capture protection ("Privacy Shield" / mobile `FLAG_SECURE` equivalent).
//!
//! All OS FFI stays strictly isolated in `crates/app`:
//! - **Windows 10 (v2004+) & Windows 11:** Calls `user32::SetWindowDisplayAffinity` with
//!   `WDA_EXCLUDEFROMCAPTURE` (`0x0000_0011`, falling back to `WDA_MONITOR` `0x0000_0001` on
//!   pre-2004 Windows 10 builds, and `WDA_NONE` `0x0000_0000` when disabled) across every
//!   top-level `HWND` belonging to the current process.
//! - **macOS:** Sets `NSWindow.sharingType` to `NSWindowSharingNone` (`0`) when enabled and
//!   `NSWindowSharingReadOnly` (`1`) when disabled across `[NSApp windows]`.
//! - **Linux / other:** Reports unsupported compositor status gracefully without panicking.

#![deny(unsafe_op_in_unsafe_fn)]

use ecclesia_ui::privacy::{
    PrivacyShieldReport, is_privacy_shield_active, set_privacy_shield_quiet,
};

/// Windows `WDA_NONE`: disables display-affinity capture restrictions.
pub const WDA_NONE: u32 = 0x0000_0000;
/// Windows `WDA_MONITOR`: restricts window content display to local monitors (renders black in captures).
pub const WDA_MONITOR: u32 = 0x0000_0001;
/// Windows `WDA_EXCLUDEFROMCAPTURE` (Windows 10 v2004+ & Windows 11): completely hides windows
/// from screenshots, screen recorders, and screen-sharing applications.
pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

/// Applies screen-capture protection (`enabled`) to every live top-level window of this process
/// instantaneously without restarting.
#[must_use]
pub fn apply_screen_capture_protection(enabled: bool) -> PrivacyShieldReport {
    set_privacy_shield_quiet(enabled);

    #[cfg(target_os = "windows")]
    {
        win::apply_to_all_process_windows(enabled)
    }

    #[cfg(target_os = "macos")]
    {
        macos::apply_to_all_process_windows(enabled)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        PrivacyShieldReport {
            enabled,
            supported: false,
            windows_updated: 0,
            mode_label: if enabled {
                "Compositor-Dependent"
            } else {
                "Off"
            },
        }
    }
}

/// Re-applies the active [`is_privacy_shield_active`] policy to all currently open OS windows.
#[must_use]
pub fn refresh_process_windows() -> PrivacyShieldReport {
    apply_screen_capture_protection(is_privacy_shield_active())
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    use ecclesia_ui::privacy::PrivacyShieldReport;

    use super::{WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE};

    type Hwnd = *mut c_void;
    type Bool = i32;

    // SAFETY: Declarations match documented Windows SDK `kernel32.dll` `stdcall` exports.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    // SAFETY: Declarations match documented Windows SDK `user32.dll` `stdcall` exports.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            cb: Option<unsafe extern "system" fn(Hwnd, isize) -> Bool>,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn IsWindow(hwnd: Hwnd) -> Bool;
        fn IsWindowVisible(hwnd: Hwnd) -> Bool;
        fn SetWindowDisplayAffinity(hwnd: Hwnd, dw_affinity: u32) -> Bool;
        #[cfg(test)]
        fn GetWindowDisplayAffinity(hwnd: Hwnd, pdw_affinity: *mut u32) -> Bool;
    }

    // SAFETY: Declarations match documented Windows SDK `dwmapi.dll` `stdcall` exports.
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: Hwnd,
            dw_attribute: u32,
            pv_attribute: *mut c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    const DWMWA_CLOAKED: u32 = 14;

    fn is_dwm_cloaked(hwnd: Hwnd) -> bool {
        let mut cloaked: u32 = 0;
        // SAFETY: `hwnd` is a live top-level window and `cloaked` is a valid `u32` out buffer.
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        hr == 0 && cloaked != 0
    }

    struct EnumContext {
        pid: u32,
        enabled: bool,
        windows_updated: usize,
        used_exclude: bool,
        used_monitor_fallback: bool,
    }

    /// Applies `WDA_EXCLUDEFROMCAPTURE` (with `WDA_MONITOR` fallback) or `WDA_NONE` to a single
    /// top-level window handle belonging to the current process.
    ///
    /// # Safety
    /// `hwnd` must be a valid top-level Win32 `HWND` owned by the current process.
    pub(super) unsafe fn apply_to_hwnd(
        hwnd: Hwnd,
        enabled: bool,
        used_exclude: &mut bool,
        used_monitor_fallback: &mut bool,
    ) -> bool {
        // SAFETY: Caller guarantees `hwnd` is a valid top-level window handle for this process.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return false;
            }
            if enabled {
                if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0 {
                    *used_exclude = true;
                    return true;
                }
                if SetWindowDisplayAffinity(hwnd, WDA_MONITOR) != 0 {
                    *used_monitor_fallback = true;
                    return true;
                }
                false
            } else {
                SetWindowDisplayAffinity(hwnd, WDA_NONE) != 0
            }
        }
    }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        if lparam == 0 {
            return 0;
        }
        // SAFETY: `lparam` points to the stack-pinned `EnumContext` inside `apply_to_all_process_windows`
        // for the synchronous duration of `EnumWindows`.
        let ctx = unsafe { &mut *(lparam as *mut EnumContext) };
        let mut window_pid: u32 = 0;
        // SAFETY: `hwnd` is supplied by Win32 `EnumWindows`; `window_pid` is a valid stack pointer.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, &raw mut window_pid);
        }
        // Only apply display affinity to visible, non-cloaked top-level windows.
        // SAFETY: `hwnd` belongs to the current process and was enumerated by `EnumWindows`.
        if window_pid == ctx.pid && unsafe { IsWindowVisible(hwnd) } != 0 && !is_dwm_cloaked(hwnd) {
            let ok = unsafe {
                apply_to_hwnd(
                    hwnd,
                    ctx.enabled,
                    &mut ctx.used_exclude,
                    &mut ctx.used_monitor_fallback,
                )
            };
            if ok {
                ctx.windows_updated += 1;
            }
        }
        1
    }

    pub(super) fn apply_to_all_process_windows(enabled: bool) -> PrivacyShieldReport {
        // SAFETY: `GetCurrentProcessId` takes no arguments and always succeeds.
        let pid = unsafe { GetCurrentProcessId() };
        let mut ctx = EnumContext {
            pid,
            enabled,
            windows_updated: 0,
            used_exclude: false,
            used_monitor_fallback: false,
        };
        // SAFETY: `enum_proc` executes synchronously before `EnumWindows` returns, so `&raw mut ctx`
        // stays exclusively alive for the entire enumeration.
        unsafe {
            let _ = EnumWindows(Some(enum_proc), (&raw mut ctx) as isize);
        }

        let mode_label = if !enabled {
            "Off"
        } else if ctx.used_exclude || !ctx.used_monitor_fallback {
            "Exclude from Capture"
        } else {
            "Blackout Monitor"
        };

        PrivacyShieldReport {
            enabled,
            supported: true,
            windows_updated: ctx.windows_updated,
            mode_label,
        }
    }

    #[cfg(test)]
    pub(super) fn verify_round_trip_on_temp_window() -> Option<(u32, u32)> {
        const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
        const CW_USEDEFAULT: i32 = i32::MIN;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn CreateWindowExW(
                dw_ex_style: u32,
                lp_class_name: *const u16,
                lp_window_name: *const u16,
                dw_style: u32,
                x: i32,
                y: i32,
                n_width: i32,
                n_height: i32,
                hwnd_parent: Hwnd,
                h_menu: *mut c_void,
                h_instance: *mut c_void,
                lp_param: *mut c_void,
            ) -> Hwnd;
            fn DestroyWindow(hwnd: Hwnd) -> Bool;
        }

        let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "EcclesiaPrivacyTest\0".encode_utf16().collect();
        // SAFETY: Null-terminated UTF-16 built-in `"STATIC"` class name creates an invisible
        // top-level test window owned by the current thread, destroyed immediately below.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                160,
                120,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return None;
        }

        let mut used_exclude = false;
        let mut used_fallback = false;
        let mut on_affinity = 0u32;
        let mut off_affinity = 0u32;

        // SAFETY: `hwnd` is a live top-level window created above on this thread.
        let ok_on = unsafe {
            let applied = apply_to_hwnd(hwnd, true, &mut used_exclude, &mut used_fallback);
            let read_ok = GetWindowDisplayAffinity(hwnd, &raw mut on_affinity) != 0;
            applied && read_ok
        };
        // SAFETY: `hwnd` is still live; restore `WDA_NONE` and verify before destroying it.
        let ok_off = unsafe {
            let applied = apply_to_hwnd(hwnd, false, &mut used_exclude, &mut used_fallback);
            let read_ok = GetWindowDisplayAffinity(hwnd, &raw mut off_affinity) != 0;
            let _ = DestroyWindow(hwnd);
            applied && read_ok
        };

        if ok_on && ok_off {
            Some((on_affinity, off_affinity))
        } else {
            None
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void};

    use ecclesia_ui::privacy::PrivacyShieldReport;

    /// `NSWindowSharingNone` (`0`): hides window from screenshots and screen recording.
    const NS_WINDOW_SHARING_NONE: usize = 0;
    /// `NSWindowSharingReadOnly` (`1`): standard macOS screen sharing / screenshot visibility.
    const NS_WINDOW_SHARING_READ_ONLY: usize = 1;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    pub(super) fn apply_to_all_process_windows(enabled: bool) -> PrivacyShieldReport {
        type MsgSend0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type MsgSendCount = unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize;
        type MsgSendAt = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
        type MsgSendSetUsize = unsafe extern "C" fn(*mut c_void, *mut c_void, usize);

        let sharing_type = if enabled {
            NS_WINDOW_SHARING_NONE
        } else {
            NS_WINDOW_SHARING_READ_ONLY
        };
        let mut updated = 0usize;

        // SAFETY: Objective-C runtime selectors target standard AppKit `NSApplication`, `NSArray`,
        // and `NSWindow` methods with matching ABI signatures.
        unsafe {
            let send0: MsgSend0 = std::mem::transmute(objc_msgSend as *const ());
            let send_count: MsgSendCount = std::mem::transmute(objc_msgSend as *const ());
            let send_at: MsgSendAt = std::mem::transmute(objc_msgSend as *const ());
            let send_set: MsgSendSetUsize = std::mem::transmute(objc_msgSend as *const ());

            let ns_app_cls = objc_getClass(c"NSApplication".as_ptr());
            if !ns_app_cls.is_null() {
                let app = send0(ns_app_cls, sel_registerName(c"sharedApplication".as_ptr()));
                if !app.is_null() {
                    let windows = send0(app, sel_registerName(c"windows".as_ptr()));
                    if !windows.is_null() {
                        let count = send_count(windows, sel_registerName(c"count".as_ptr()));
                        let sel_at = sel_registerName(c"objectAtIndex:".as_ptr());
                        let sel_set_sharing = sel_registerName(c"setSharingType:".as_ptr());
                        for idx in 0..count {
                            let win = send_at(windows, sel_at, idx);
                            if !win.is_null() {
                                send_set(win, sel_set_sharing, sharing_type);
                                updated += 1;
                            }
                        }
                    }
                }
            }
        }

        PrivacyShieldReport {
            enabled,
            supported: true,
            windows_updated: updated,
            mode_label: if enabled {
                "NSWindowSharingNone"
            } else {
                "Off"
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_display_affinity_constants_match_sdk() {
        assert_eq!(WDA_NONE, 0x0000_0000);
        assert_eq!(WDA_MONITOR, 0x0000_0001);
        assert_eq!(WDA_EXCLUDEFROMCAPTURE, 0x0000_0011);
    }

    #[test]
    fn screen_capture_protection_applies_and_restores_cleanly() {
        let prev = is_privacy_shield_active();
        let on_report = apply_screen_capture_protection(true);
        assert!(on_report.enabled);
        assert!(is_privacy_shield_active());

        let off_report = apply_screen_capture_protection(false);
        assert!(!off_report.enabled);
        assert!(!is_privacy_shield_active());

        #[cfg(target_os = "windows")]
        {
            assert!(on_report.supported);
            assert!(off_report.supported);
            if let Some((on_aff, off_aff)) = win::verify_round_trip_on_temp_window() {
                assert!(
                    on_aff == WDA_EXCLUDEFROMCAPTURE || on_aff == WDA_MONITOR,
                    "expected WDA_EXCLUDEFROMCAPTURE (0x11) or WDA_MONITOR (0x01), got {on_aff:#x}"
                );
                assert_eq!(
                    off_aff, WDA_NONE,
                    "disabling Privacy Shield must restore WDA_NONE (0x0)"
                );
            }
        }

        let _ = apply_screen_capture_protection(prev);
    }
}
