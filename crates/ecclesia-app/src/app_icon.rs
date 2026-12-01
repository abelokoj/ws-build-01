//! Runtime Windows taskbar & title-bar icon binder (`RT_GROUP_ICON` resource ID `1`).
//!
//! Ensures every top-level window belonging to this process receives DPI-appropriate `ICON_BIG`
//! (taskbar / Alt+Tab) and `ICON_SMALL` (caption / window list) handles via `WM_SETICON` on
//! startup, complementing the PE icon embedded by `build.rs`.

/// Embedded primary Windows `RT_GROUP_ICON` resource identifier (`build.rs`).
pub const PRIMARY_ICON_RESOURCE_ID: u16 = 1;

/// Applies the embedded application icon (`RT_GROUP_ICON` 1) to every open top-level window
/// owned by the current process. No-op on non-Windows platforms.
pub fn apply_process_window_icons() {
    #[cfg(target_os = "windows")]
    win::apply_to_all_process_windows(PRIMARY_ICON_RESOURCE_ID);
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Handle = *mut c_void;
    type Bool = i32;

    const IMAGE_ICON: u32 = 1;
    const LR_SHARED: u32 = 0x0000_8000;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> Hinstance;
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            cb: Option<unsafe extern "system" fn(Hwnd, isize) -> Bool>,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
        fn GetSystemMetrics(index: i32) -> i32;
        fn LoadImageW(
            hinst: Hinstance,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            load_flags: u32,
        ) -> Handle;
        fn SendMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    }

    struct EnumCtx {
        pid: u32,
        res_id: u16,
    }

    pub(super) fn apply_to_all_process_windows(res_id: u16) {
        // SAFETY: `GetCurrentProcessId` is a pure Win32 query; `EnumCtx` lives on this stack
        // frame for the synchronous duration of `EnumWindows`.
        unsafe {
            let mut ctx = EnumCtx {
                pid: GetCurrentProcessId(),
                res_id,
            };
            let _ = EnumWindows(Some(enum_proc), (&raw mut ctx) as isize);
        }
    }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        if lparam == 0 {
            return 0;
        }
        // SAFETY: `lparam` points to the live stack-allocated `EnumCtx` from `apply_to_all_process_windows`.
        let ctx = unsafe { &*(lparam as *const EnumCtx) };
        let mut win_pid: u32 = 0;
        // SAFETY: `hwnd` is enumerated by `EnumWindows` and `win_pid` is valid writable stack storage.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, &raw mut win_pid);
        }
        if win_pid == ctx.pid {
            apply_to_hwnd(hwnd, ctx.res_id);
        }
        1
    }

    fn apply_to_hwnd(hwnd: Hwnd, res_id: u16) {
        // SAFETY: `LoadImageW` with `LR_SHARED` loads shared icon handles owned by the module for
        // the process lifetime (must not be destroyed), and `SendMessageW(WM_SETICON)` targets our
        // own process's window synchronously.
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            if hinst.is_null() {
                return;
            }
            let resource_ordinal = std::ptr::without_provenance::<u16>(usize::from(res_id));
            let specs = [
                (SM_CXICON, SM_CYICON, ICON_BIG),
                (SM_CXSMICON, SM_CYSMICON, ICON_SMALL),
            ];
            for (mx, my, slot) in specs {
                let cx = GetSystemMetrics(mx).max(16);
                let cy = GetSystemMetrics(my).max(16);
                let hicon = LoadImageW(hinst, resource_ordinal, IMAGE_ICON, cx, cy, LR_SHARED);
                if !hicon.is_null() {
                    let _ = SendMessageW(hwnd, WM_SETICON, slot, hicon as isize);
                }
            }
        }
    }
}
