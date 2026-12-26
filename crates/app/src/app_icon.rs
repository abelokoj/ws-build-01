//! Live OS-wide Windows 12-icon hot-swap binder (`RT_GROUP_ICON` resources `1..=12`).
//!
//! Synchronizes all top-level process windows (`WM_SETICON`, window class icons, and per-window
//! `PKEY_AppUserModel_RelaunchIconResource` property stores) instantaneously without restart, and
//! optionally updates installed `.ico`, Start Menu / Desktop / Taskbar `.lnk` shortcuts, and
//! existing `HKCU` Explorer / Uninstall registry icon entries on a serialized background thread.

#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(any(target_os = "windows", test))]
use std::path::Path;

use ecclesia_ui::app_icons::{AppIconStyle, active_app_icon, set_active_app_icon_quiet};

/// Embedded primary Windows `RT_GROUP_ICON` resource identifier (`#01` default in `build.rs`).
pub const PRIMARY_ICON_RESOURCE_ID: u16 = 1;

const ICON_01_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-01.ico");
const ICON_02_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-02.ico");
const ICON_03_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-03.ico");
const ICON_04_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-04.ico");
const ICON_05_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-05.ico");
const ICON_06_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-06.ico");
const ICON_07_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-07.ico");
const ICON_08_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-08.ico");
const ICON_09_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-09.ico");
const ICON_10_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-10.ico");
const ICON_11_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-11.ico");
const ICON_12_ICO: &[u8] =
    include_bytes!("../../../platforms/windows/Assets/app_icons/app-icon-12.ico");

/// Returns the multi-resolution Windows `.ico` payload embedded for `style` (`#01` through `#12`).
#[must_use]
pub const fn ico_bytes(style: AppIconStyle) -> &'static [u8] {
    match style {
        AppIconStyle::Icon01 => ICON_01_ICO,
        AppIconStyle::Icon02 => ICON_02_ICO,
        AppIconStyle::Icon03 => ICON_03_ICO,
        AppIconStyle::Icon04 => ICON_04_ICO,
        AppIconStyle::Icon05 => ICON_05_ICO,
        AppIconStyle::Icon06 => ICON_06_ICO,
        AppIconStyle::Icon07 => ICON_07_ICO,
        AppIconStyle::Icon08 => ICON_08_ICO,
        AppIconStyle::Icon09 => ICON_09_ICO,
        AppIconStyle::Icon10 => ICON_10_ICO,
        AppIconStyle::Icon11 => ICON_11_ICO,
        AppIconStyle::Icon12 => ICON_12_ICO,
    }
}

/// Applies the currently active [`AppIconStyle`] to every open top-level window of this process.
///
/// Updates `WM_SETICON` (`ICON_BIG` and `ICON_SMALL`), window class icons (`Alt+Space` system
/// menu), and `PKEY_AppUserModel_RelaunchIconResource` on Windows. No-op on other platforms.
pub fn apply_process_window_icons() {
    let style = active_app_icon();
    #[cfg(target_os = "windows")]
    win::apply_to_all_process_windows(style);
    #[cfg(not(target_os = "windows"))]
    let _ = style;
}

/// Applies `style` live across all open process windows and optionally updates Windows Shell icons.
///
/// When `sync_shell_shortcuts` is `true`, spawns a serialized background thread that refreshes any
/// installed `ecclesia.ico`, Start Menu / Desktop / pinned Taskbar `.lnk` shortcuts targeting our
/// executable, and existing `HKCU` context-menu, `DefaultIcon`, and `Uninstall` registry values.
pub fn apply_style_os_wide(style: AppIconStyle, sync_shell_shortcuts: bool) {
    set_active_app_icon_quiet(style);
    #[cfg(target_os = "windows")]
    {
        win::apply_to_all_process_windows(style);
        if sync_shell_shortcuts {
            win::spawn_shell_icon_sync(style);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = sync_shell_shortcuts;
}

/// Compares `target_path`'s trailing filename case-insensitively against `expected_exe_name`.
#[cfg(any(target_os = "windows", test))]
fn same_exe_name(target_path: &str, expected_exe_name: &str) -> bool {
    let target_name = target_path.rsplit(['\\', '/']).next().unwrap_or("");
    !target_name.is_empty() && target_name.eq_ignore_ascii_case(expected_exe_name)
}

/// Formats a Windows icon resource location string (`"{exe_path},{shortcut_icon_index}"`).
#[cfg(any(target_os = "windows", test))]
fn format_icon_resource_location(exe_path: &Path, style: AppIconStyle) -> String {
    format!("{},{}", exe_path.display(), style.shortcut_icon_index())
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::NonNull;
    use std::sync::Mutex;

    use super::{
        AppIconStyle, active_app_icon, format_icon_resource_location, ico_bytes, same_exe_name,
    };

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Handle = *mut c_void;
    type Hkey = *mut c_void;
    type Bool = i32;
    type Hresult = i32;

    const IMAGE_ICON: u32 = 1;
    const LR_SHARED: u32 = 0x0000_8000;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;
    const GCLP_HICON: i32 = -14;
    const GCLP_HICONSM: i32 = -34;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const ICON_RES_VER: u32 = 0x0003_0000;

    const COINIT_APARTMENTTHREADED: u32 = 0x0000_0002;
    const CLSCTX_INPROC_SERVER: u32 = 0x0000_0001;
    const STGM_READWRITE: u32 = 0x0000_0002;
    const VT_EMPTY: u16 = 0;

    const SHCNE_UPDATEITEM: i32 = 0x0000_2000;
    const SHCNE_UPDATEDIR: i32 = 0x0000_1000;
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    const SHCNF_PATHW: u32 = 0x0005;
    const SHCNF_FLUSHNOWAIT: u32 = 0x2000;

    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    /// Sign-extended `((HKEY)(ULONG_PTR)((LONG)0x80000001))` from `winreg.h`.
    const HKEY_CURRENT_USER_RAW: usize = (0x8000_0001u32 as i32 as isize) as usize;

    /// Existing `HKCU` `(subkey, value_name)` pairs updated in place when already installed.
    const HKCU_ICON_TARGETS: &[(&str, &str)] = &[
        (r"Software\Classes\*\shell\OpenWithEcclesia", "Icon"),
        (r"Software\Classes\Directory\shell\OpenWithEcclesia", "Icon"),
        (
            r"Software\Classes\Directory\Background\shell\OpenWithEcclesia",
            "Icon",
        ),
        (r"Software\Classes\Ecclesia.Document\DefaultIcon", ""),
        (
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{5B7A149E-9A41-4C5E-8B2F-71E04C8D9A20}_is1",
            "DisplayIcon",
        ),
    ];

    /// Serializes background `.ico`, `.lnk`, and registry updates across rapid clicks in Settings.
    static SHELL_SYNC_LOCK: Mutex<()> = Mutex::new(());
    /// Process-lifetime cache of decoded fallback `HICON` handles (`(style, cx, cy, raw_hicon)`).
    static DECODED_HICONS: Mutex<Vec<(AppIconStyle, i32, i32, usize)>> = Mutex::new(Vec::new());

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct Guid {
        _data1: u32,
        _data2: u16,
        _data3: u16,
        _data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct PropertyKey {
        _fmtid: Guid,
        _pid: u32,
    }

    /// `PROPVARIANT` layout (`propidlbase.h`): 24 bytes on 64-bit Windows, 16 bytes on 32-bit,
    /// 8-byte aligned, with `VT_LPWSTR`'s `pwszVal` pointer located at byte offset 8.
    #[repr(C, align(8))]
    pub(super) struct PropVariant {
        _vt: u16,
        _w_reserved1: u16,
        _w_reserved2: u16,
        _w_reserved3: u16,
        pub(super) _pwsz_val: *const u16,
        _pad: usize,
    }

    /// `CLSID_ShellLink` (`{00021401-0000-0000-C000-000000000046}`).
    static CLSID_SHELL_LINK: Guid = Guid {
        _data1: 0x0002_1401,
        _data2: 0x0000,
        _data3: 0x0000,
        _data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    /// `IID_IShellLinkW` (`{000214F9-0000-0000-C000-000000000046}`).
    static IID_I_SHELL_LINK_W: Guid = Guid {
        _data1: 0x0002_14F9,
        _data2: 0x0000,
        _data3: 0x0000,
        _data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    /// `IID_IPersistFile` (`{0000010b-0000-0000-C000-000000000046}`).
    static IID_I_PERSIST_FILE: Guid = Guid {
        _data1: 0x0000_010B,
        _data2: 0x0000,
        _data3: 0x0000,
        _data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    /// `IID_IPropertyStore` (`{886d8eeb-8cf2-4446-8d02-cdba1dbdcf99}`).
    static IID_I_PROPERTY_STORE: Guid = Guid {
        _data1: 0x886D_8EEB,
        _data2: 0x8CF2,
        _data3: 0x4446,
        _data4: [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99],
    };

    /// `PKEY_AppUserModel_RelaunchIconResource` (`{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 3`).
    static PKEY_APP_USER_MODEL_RELAUNCH_ICON_RESOURCE: PropertyKey = PropertyKey {
        _fmtid: Guid {
            _data1: 0x9F4C_2855,
            _data2: 0x9F79,
            _data3: 0x4B39,
            _data4: [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3],
        },
        _pid: 3,
    };

    #[repr(C)]
    struct IPropertyStore {
        vtbl: *const IPropertyStoreVtbl,
    }

    #[repr(C)]
    struct IPropertyStoreVtbl {
        _query_interface: unsafe extern "system" fn(
            *mut IPropertyStore,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult,
        _add_ref: unsafe extern "system" fn(*mut IPropertyStore) -> u32,
        release: unsafe extern "system" fn(*mut IPropertyStore) -> u32,
        _get_count: unsafe extern "system" fn(*mut IPropertyStore, *mut u32) -> Hresult,
        _get_at: unsafe extern "system" fn(*mut IPropertyStore, u32, *mut PropertyKey) -> Hresult,
        _get_value: unsafe extern "system" fn(
            *mut IPropertyStore,
            *const PropertyKey,
            *mut PropVariant,
        ) -> Hresult,
        set_value: unsafe extern "system" fn(
            *mut IPropertyStore,
            *const PropertyKey,
            *const PropVariant,
        ) -> Hresult,
        commit: unsafe extern "system" fn(*mut IPropertyStore) -> Hresult,
    }

    #[repr(C)]
    struct IShellLinkW {
        vtbl: *const IShellLinkWVtbl,
    }

    #[repr(C)]
    struct IShellLinkWVtbl {
        query_interface:
            unsafe extern "system" fn(*mut IShellLinkW, *const Guid, *mut *mut c_void) -> Hresult,
        _add_ref: unsafe extern "system" fn(*mut IShellLinkW) -> u32,
        release: unsafe extern "system" fn(*mut IShellLinkW) -> u32,
        get_path:
            unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32, *mut c_void, u32) -> Hresult,
        _get_id_list: unsafe extern "system" fn(*mut IShellLinkW, *mut *mut c_void) -> Hresult,
        _set_id_list: unsafe extern "system" fn(*mut IShellLinkW, *const c_void) -> Hresult,
        _get_description: unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32) -> Hresult,
        _set_description: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> Hresult,
        _get_working_directory:
            unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32) -> Hresult,
        _set_working_directory: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> Hresult,
        _get_arguments: unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32) -> Hresult,
        _set_arguments: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> Hresult,
        _get_hotkey: unsafe extern "system" fn(*mut IShellLinkW, *mut u16) -> Hresult,
        _set_hotkey: unsafe extern "system" fn(*mut IShellLinkW, u16) -> Hresult,
        _get_show_cmd: unsafe extern "system" fn(*mut IShellLinkW, *mut i32) -> Hresult,
        _set_show_cmd: unsafe extern "system" fn(*mut IShellLinkW, i32) -> Hresult,
        _get_icon_location:
            unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32, *mut i32) -> Hresult,
        set_icon_location: unsafe extern "system" fn(*mut IShellLinkW, *const u16, i32) -> Hresult,
        _set_relative_path: unsafe extern "system" fn(*mut IShellLinkW, *const u16, u32) -> Hresult,
        _resolve: unsafe extern "system" fn(*mut IShellLinkW, Hwnd, u32) -> Hresult,
        _set_path: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> Hresult,
    }

    #[repr(C)]
    struct IPersistFile {
        vtbl: *const IPersistFileVtbl,
    }

    #[repr(C)]
    struct IPersistFileVtbl {
        _query_interface:
            unsafe extern "system" fn(*mut IPersistFile, *const Guid, *mut *mut c_void) -> Hresult,
        _add_ref: unsafe extern "system" fn(*mut IPersistFile) -> u32,
        release: unsafe extern "system" fn(*mut IPersistFile) -> u32,
        _get_class_id: unsafe extern "system" fn(*mut IPersistFile, *mut Guid) -> Hresult,
        _is_dirty: unsafe extern "system" fn(*mut IPersistFile) -> Hresult,
        load: unsafe extern "system" fn(*mut IPersistFile, *const u16, u32) -> Hresult,
        save: unsafe extern "system" fn(*mut IPersistFile, *const u16, Bool) -> Hresult,
        _save_completed: unsafe extern "system" fn(*mut IPersistFile, *const u16) -> Hresult,
        _get_cur_file: unsafe extern "system" fn(*mut IPersistFile, *mut *mut u16) -> Hresult,
    }

    // SAFETY: All declarations match the documented Windows SDK `kernel32.dll` `stdcall` exports.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> Hinstance;
        fn GetCurrentProcessId() -> u32;
    }

    // SAFETY: All declarations match the documented Windows SDK `user32.dll` `stdcall` exports.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            cb: Option<unsafe extern "system" fn(Hwnd, isize) -> Bool>,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
        fn GetDpiForWindow(hwnd: Hwnd) -> u32;
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        fn LoadImageW(
            hinst: Hinstance,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            load_flags: u32,
        ) -> Handle;
        fn LookupIconIdFromDirectoryEx(
            presbits: *const u8,
            ficon: Bool,
            cxdesired: i32,
            cydesired: i32,
            flags: u32,
        ) -> i32;
        fn CreateIconFromResourceEx(
            presbits: *const u8,
            dwressize: u32,
            ficon: Bool,
            dwver: u32,
            cxdesired: i32,
            cydesired: i32,
            flags: u32,
        ) -> Handle;
        fn IsWindowVisible(hwnd: Hwnd) -> Bool;
        fn SetWindowPos(
            hwnd: Hwnd,
            hwnd_insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> Bool;
        fn SendMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        #[cfg(target_pointer_width = "64")]
        fn SetClassLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> usize;
        #[cfg(target_pointer_width = "32")]
        #[link_name = "SetClassLongW"]
        fn SetClassLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> usize;
    }

    // SAFETY: All declarations match the documented Windows SDK `dwmapi.dll` `stdcall` exports.
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: Hwnd,
            dw_attribute: u32,
            pv_attribute: *mut c_void,
            cb_attribute: u32,
        ) -> Hresult;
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

    // SAFETY: All declarations match the documented Windows SDK `shell32.dll` `stdcall` exports.
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetPropertyStoreForWindow(
            hwnd: Hwnd,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> Hresult;
        fn SHChangeNotify(event_id: i32, flags: u32, item1: *const c_void, item2: *const c_void);
    }

    // SAFETY: All declarations match the documented Windows SDK `ole32.dll` `stdcall` exports.
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, co_init: u32) -> Hresult;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> Hresult;
    }

    // SAFETY: All declarations match the documented Windows SDK `advapi32.dll` `stdcall` exports.
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegSetValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    /// # Safety
    /// Implementors must be `#[repr(C)]` COM interface types whose `release` delegates to
    /// `IUnknown::Release`.
    unsafe trait ComInterface {
        /// # Safety
        /// `this` must be a live, non-null COM interface pointer with an owned reference count.
        unsafe fn release(this: *mut Self);
    }

    // SAFETY: `IPropertyStore` begins with `IUnknown` (`QueryInterface`, `AddRef`, `Release`).
    unsafe impl ComInterface for IPropertyStore {
        unsafe fn release(this: *mut Self) {
            // SAFETY: Caller upholds that `this` is a live `IPropertyStore` COM pointer.
            unsafe {
                let _ = ((*(*this).vtbl).release)(this);
            }
        }
    }

    // SAFETY: `IShellLinkW` begins with `IUnknown` (`QueryInterface`, `AddRef`, `Release`).
    unsafe impl ComInterface for IShellLinkW {
        unsafe fn release(this: *mut Self) {
            // SAFETY: Caller upholds that `this` is a live `IShellLinkW` COM pointer.
            unsafe {
                let _ = ((*(*this).vtbl).release)(this);
            }
        }
    }

    // SAFETY: `IPersistFile` begins with `IUnknown` (`QueryInterface`, `AddRef`, `Release`).
    unsafe impl ComInterface for IPersistFile {
        unsafe fn release(this: *mut Self) {
            // SAFETY: Caller upholds that `this` is a live `IPersistFile` COM pointer.
            unsafe {
                let _ = ((*(*this).vtbl).release)(this);
            }
        }
    }

    /// RAII smart pointer that calls `IUnknown::Release` when dropped.
    struct ComGuard<T: ComInterface>(NonNull<T>);

    impl<T: ComInterface> ComGuard<T> {
        /// # Safety
        /// If `ptr` is non-null, it must carry an owned COM reference count transferred to `Self`.
        unsafe fn from_raw(ptr: *mut T) -> Option<Self> {
            NonNull::new(ptr).map(Self)
        }

        fn as_ptr(&self) -> *mut T {
            self.0.as_ptr()
        }
    }

    impl<T: ComInterface> Drop for ComGuard<T> {
        fn drop(&mut self) {
            // SAFETY: `self.0` holds the owned COM reference count acquired at construction.
            unsafe {
                T::release(self.0.as_ptr());
            }
        }
    }

    /// RAII guard balancing `CoInitializeEx` with `CoUninitialize` on the current thread.
    struct ComApartmentGuard {
        should_uninit: bool,
    }

    impl ComApartmentGuard {
        fn init() -> Self {
            // SAFETY: Called on our dedicated worker thread; both `S_OK` (0) and `S_FALSE` (1)
            // increment the per-thread COM init count and require `CoUninitialize`.
            let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) };
            Self {
                should_uninit: hr >= 0,
            }
        }
    }

    impl Drop for ComApartmentGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: Balances a successful `CoInitializeEx` call on this thread.
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    /// RAII guard closing an open `HKEY` handle via `RegCloseKey`.
    struct RegKeyGuard(Hkey);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was opened by `RegOpenKeyExW` and is owned exclusively here.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    struct EnumCtx {
        pid: u32,
        hinst: Hinstance,
        style: AppIconStyle,
    }

    fn wide_nul(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn hkey_current_user() -> Hkey {
        std::ptr::without_provenance_mut(HKEY_CURRENT_USER_RAW)
    }

    /// Loads the `HICON` for `(style, cx, cy)` from the executable's embedded `RT_GROUP_ICON`
    /// resource (`LoadImageW` with `LR_SHARED`), falling back to decoding
    /// the embedded `.ico` bytes directly in memory (`CreateIconFromResourceEx`) so every build and
    /// host runner resolves a crisp non-null `HICON`.
    pub(super) fn resolve_hicon(hinst: Hinstance, style: AppIconStyle, cx: i32, cy: i32) -> Handle {
        let resource_ordinal =
            std::ptr::without_provenance::<u16>(usize::from(style.resource_id()));
        if !hinst.is_null() {
            // SAFETY: `LoadImageW` with `LR_SHARED` loads a module-owned shared `HICON` valid for
            // the lifetime of the process (must not be passed to `DestroyIcon`).
            let shared =
                unsafe { LoadImageW(hinst, resource_ordinal, IMAGE_ICON, cx, cy, LR_SHARED) };
            if !shared.is_null() {
                return shared;
            }
        }

        if let Ok(cache) = DECODED_HICONS.lock()
            && let Some(&(_, _, _, raw)) = cache
                .iter()
                .find(|&&(s, w, h, _)| s == style && w == cx && h == cy)
        {
            return std::ptr::without_provenance_mut(raw);
        }

        let ico = ico_bytes(style);
        if ico.len() < 22 {
            return std::ptr::null_mut();
        }
        // Parse the standard `.ico` ICONDIR directly to pick the closest frame >= `cx` (or largest
        // available) and pass its raw PNG/DIB bytes to `CreateIconFromResourceEx`.
        let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
        if ico.len() < 6 + count * 16 {
            return std::ptr::null_mut();
        }
        let mut best_entry: Option<(i32, usize, usize)> = None;
        for idx in 0..count {
            let base = 6 + idx * 16;
            let raw_w = ico[base];
            let side = if raw_w == 0 { 256 } else { i32::from(raw_w) };
            let size =
                u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                    as usize;
            let offset = u32::from_le_bytes([
                ico[base + 12],
                ico[base + 13],
                ico[base + 14],
                ico[base + 15],
            ]) as usize;
            if size == 0 || offset.saturating_add(size) > ico.len() {
                continue;
            }
            let replace = match best_entry {
                None => true,
                Some((best_side, _, _)) => {
                    if best_side < cx && side > best_side {
                        true
                    } else {
                        side >= cx && best_side >= cx && side < best_side
                    }
                }
            };
            if replace {
                best_entry = Some((side, offset, size));
            }
        }

        let created = if let Some((_, offset, size)) = best_entry
            && let Ok(size_u32) = u32::try_from(size)
        {
            // SAFETY: `ico[offset..offset + size]` is a validated bounds-checked subslice of static
            // `.ico` frame data (`PNG` or `BITMAPINFOHEADER` DIB) valid for `CreateIconFromResourceEx`.
            unsafe {
                let h = CreateIconFromResourceEx(
                    ico.as_ptr().add(offset),
                    size_u32,
                    1,
                    ICON_RES_VER,
                    cx,
                    cy,
                    0,
                );
                if !h.is_null() {
                    h
                } else {
                    let dir_off = LookupIconIdFromDirectoryEx(ico.as_ptr(), 1, cx, cy, 0);
                    if dir_off > 0 && (dir_off as usize) < ico.len() {
                        let rem = ico.len() - (dir_off as usize);
                        CreateIconFromResourceEx(
                            ico.as_ptr().add(dir_off as usize),
                            u32::try_from(rem).unwrap_or(0),
                            1,
                            ICON_RES_VER,
                            cx,
                            cy,
                            0,
                        )
                    } else {
                        std::ptr::null_mut()
                    }
                }
            }
        } else {
            std::ptr::null_mut()
        };

        if !created.is_null()
            && let Ok(mut cache) = DECODED_HICONS.lock()
        {
            cache.push((style, cx, cy, created as usize));
        }
        created
    }

    pub(super) fn apply_to_all_process_windows(style: AppIconStyle) {
        // SAFETY: `GetModuleHandleW(null)` and `GetCurrentProcessId()` are pure Win32 queries on
        // the running executable image.
        let (hinst, pid) = unsafe { (GetModuleHandleW(std::ptr::null()), GetCurrentProcessId()) };
        let mut ctx = EnumCtx { pid, hinst, style };
        // SAFETY: `ctx` lives on this stack frame for the entire synchronous `EnumWindows` call,
        // and `enum_proc` only borrows it shared on this thread.
        unsafe {
            let _ = EnumWindows(Some(enum_proc), (&raw mut ctx) as isize);
        }
    }

    /// # Safety
    /// Called synchronously by Win32 `EnumWindows` with a live top-level `hwnd` and `lparam`
    /// pointing to the caller's stack-allocated `EnumCtx`.
    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        if lparam == 0 {
            return 0;
        }
        // SAFETY: `lparam` was passed by `apply_to_all_process_windows` from a live stack `EnumCtx`.
        let ctx = unsafe { &*(lparam as *const EnumCtx) };
        let mut win_pid: u32 = 0;
        // SAFETY: `hwnd` is enumerated by `EnumWindows` and `win_pid` is writable stack storage.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, &raw mut win_pid);
        }
        // Skip hidden or DWM-cloaked internal windows (such as NSH's invisible Window Model v2
        // host HWND, `OleDdeWndClass`, and IME windows).
        // SAFETY: `hwnd` is a live top-level window enumerated by `EnumWindows`.
        if win_pid == ctx.pid && unsafe { IsWindowVisible(hwnd) } != 0 && !is_dwm_cloaked(hwnd) {
            apply_to_hwnd(hwnd, ctx.hinst, ctx.style);
        }
        1
    }

    fn apply_to_hwnd(hwnd: Hwnd, hinst: Hinstance, style: AppIconStyle) {
        // Clear any stale `PKEY_AppUserModel_RelaunchIconResource` property so Windows 10/11
        // Taskbar renders the live `WM_SETICON` (`ICON_BIG` & `ICON_SMALL`) handle immediately.
        clear_window_relaunch_icon_override(hwnd);

        // SAFETY: `hwnd` belongs to the current process (`GetDpiForWindow` returns 0 on failure).
        let raw_dpi = unsafe { GetDpiForWindow(hwnd) };
        let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };

        // SAFETY: `GetSystemMetricsForDpi` is a pure metric lookup for valid `SM_CX*`/`SM_CY*` IDs.
        let (big_cx, big_cy, sm_cx, sm_cy) = unsafe {
            (
                GetSystemMetricsForDpi(SM_CXICON, dpi).max(16),
                GetSystemMetricsForDpi(SM_CYICON, dpi).max(16),
                GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(16),
                GetSystemMetricsForDpi(SM_CYSMICON, dpi).max(16),
            )
        };

        let hicon_big = resolve_hicon(hinst, style, big_cx, big_cy);
        let hicon_small = resolve_hicon(hinst, style, sm_cx, sm_cy);

        if !hicon_small.is_null() {
            // SAFETY: `hwnd` belongs to our process and `hicon_small` is a process-lifetime `HICON`.
            unsafe {
                let _ = SetClassLongPtrW(hwnd, GCLP_HICONSM, hicon_small as isize);
                let _ = SendMessageW(hwnd, WM_SETICON, ICON_SMALL, hicon_small as isize);
            }
        }
        if !hicon_big.is_null() {
            // SAFETY: `hwnd` belongs to our process and `hicon_big` is a process-lifetime `HICON`.
            unsafe {
                let _ = SetClassLongPtrW(hwnd, GCLP_HICON, hicon_big as isize);
                let _ = SendMessageW(hwnd, WM_SETICON, ICON_BIG, hicon_big as isize);
            }
        }

        // SAFETY: `IsWindowVisible` and `SetWindowPos` with `SWP_FRAMECHANGED | SWP_NOACTIVATE`
        // ask DWM and Explorer's Taskbar button controller to flush cached non-client icon state
        // immediately without moving, resizing, or stealing focus.
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                let _ = SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    fn clear_window_relaunch_icon_override(hwnd: Hwnd) {
        let mut raw_store: *mut c_void = std::ptr::null_mut();
        // SAFETY: `hwnd` is a live process window, `IID_I_PROPERTY_STORE` matches `IPropertyStore`,
        // and `raw_store` receives an owned interface pointer on `hr >= 0`.
        let hr = unsafe {
            SHGetPropertyStoreForWindow(hwnd, &raw const IID_I_PROPERTY_STORE, &raw mut raw_store)
        };
        if hr < 0 {
            return;
        }
        // SAFETY: `SHGetPropertyStoreForWindow` succeeded and transferred ownership of `raw_store`.
        let Some(store_guard) = (unsafe { ComGuard::from_raw(raw_store.cast::<IPropertyStore>()) })
        else {
            return;
        };
        let empty_propvar = PropVariant {
            _vt: VT_EMPTY,
            _w_reserved1: 0,
            _w_reserved2: 0,
            _w_reserved3: 0,
            _pwsz_val: std::ptr::null(),
            _pad: 0,
        };
        let store = store_guard.as_ptr();
        // SAFETY: Setting `VT_EMPTY` removes any pinned `RelaunchIconResource` override so Explorer
        // respects dynamic `WM_SETICON` updates.
        unsafe {
            let set_hr = ((*(*store).vtbl).set_value)(
                store,
                &raw const PKEY_APP_USER_MODEL_RELAUNCH_ICON_RESOURCE,
                &raw const empty_propvar,
            );
            if set_hr >= 0 {
                let _ = ((*(*store).vtbl).commit)(store);
            }
        }
    }

    pub(super) fn spawn_shell_icon_sync(requested_style: AppIconStyle) {
        let _ = std::thread::Builder::new()
            .name("app-icon-shell-sync".to_owned())
            .spawn(move || {
                let _guard = SHELL_SYNC_LOCK
                    .lock()
                    .expect("app icon shell sync mutex poisoned");
                // Read the latest process-wide active icon inside the serialized lock so rapid
                // clicks in Settings always converge on the user's final selection.
                let effective = active_app_icon();
                let _ = requested_style;
                sync_shell_artifacts(effective);
            });
    }

    /// Materializes a distinct per-style `.ico` file under `%LOCALAPPDATA%\EcclesiaEditor\icons\`
    /// (`app-icon-01-v3.ico` .. `app-icon-12-v3.ico`). Giving each edition its own distinct `.ico`
    /// path guarantees Windows 11 Start Menu, Desktop, and Pinned Taskbar shortcuts bypass any
    /// stale path-keyed `IconCache` entry instantaneously, even when `{app}` is under `Program Files`.
    fn materialize_user_local_style_ico(style: AppIconStyle) -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)?;
        let icons_dir = base.join("EcclesiaEditor").join("icons");
        std::fs::create_dir_all(&icons_dir).ok()?;
        let ico_file = icons_dir.join(format!("app-icon-{}-v3.ico", style.id()));
        let expected = ico_bytes(style);
        let already_matches = std::fs::metadata(&ico_file)
            .map(|m| m.len() == expected.len() as u64)
            .unwrap_or(false);
        if !already_matches {
            let tmp = icons_dir.join(format!("app-icon-{}-v3.ico.tmp", style.id()));
            std::fs::write(&tmp, expected).ok()?;
            if std::fs::rename(&tmp, &ico_file).is_err() {
                let _ = std::fs::copy(&tmp, &ico_file);
                let _ = std::fs::remove_file(&tmp);
            }
        }
        ico_file.is_file().then_some(ico_file)
    }

    fn sync_shell_artifacts(style: AppIconStyle) {
        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };
        let distinct_ico = materialize_user_local_style_ico(style);
        sync_installed_ico_file(&exe_path, style);

        let _com = ComApartmentGuard::init();
        sync_shell_shortcuts(&exe_path, distinct_ico.as_deref(), style);
        sync_existing_hkcu_registry_icons(&exe_path, distinct_ico.as_deref(), style);

        // SAFETY: `SHCNE_ASSOCCHANGED` with `SHCNF_IDLIST | SHCNF_FLUSHNOWAIT` takes null item
        // pointers and asks Windows Explorer, Taskbar, and Start Menu to flush and repaint cached
        // shortcut, verb, and association icons immediately without blocking.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    fn sync_installed_ico_file(exe_path: &Path, style: AppIconStyle) {
        let Some(exe_dir) = exe_path.parent() else {
            return;
        };
        let ico_path = exe_dir.join("ecclesia.ico");
        if !ico_path.is_file() {
            return;
        }
        let tmp_path = exe_dir.join("ecclesia.ico.tmp");
        if std::fs::write(&tmp_path, ico_bytes(style)).is_err() {
            let _ = std::fs::remove_file(&tmp_path);
            return;
        }
        let replaced = if std::fs::rename(&tmp_path, &ico_path).is_ok() {
            true
        } else {
            let copied = std::fs::copy(&tmp_path, &ico_path).is_ok();
            let _ = std::fs::remove_file(&tmp_path);
            copied
        };
        if replaced {
            let ico_w = wide_nul(ico_path.as_os_str());
            // SAFETY: `ico_w` is a live NUL-terminated UTF-16 path matching `SHCNF_PATHW`.
            unsafe {
                SHChangeNotify(
                    SHCNE_UPDATEITEM,
                    SHCNF_PATHW,
                    ico_w.as_ptr().cast::<c_void>(),
                    std::ptr::null(),
                );
            }
        }
    }

    fn collect_lnk_files(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_file() {
                if path
                    .extension()
                    .and_then(OsStr::to_str)
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                {
                    out.push(path);
                }
            } else if depth > 0 && file_type.is_dir() {
                collect_lnk_files(&path, depth - 1, out);
            }
        }
    }

    fn shortcut_candidates() -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let base = PathBuf::from(appdata);
            collect_lnk_files(
                &base.join(r"Microsoft\Windows\Start Menu\Programs"),
                3,
                &mut out,
            );
            collect_lnk_files(
                &base.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
                1,
                &mut out,
            );
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            collect_lnk_files(&PathBuf::from(profile).join("Desktop"), 0, &mut out);
        }
        out
    }

    fn sync_shell_shortcuts(exe_path: &Path, distinct_ico: Option<&Path>, style: AppIconStyle) {
        let Some(exe_name) = exe_path.file_name().and_then(OsStr::to_str) else {
            return;
        };
        let (icon_target_w, icon_index) = match distinct_ico {
            Some(ico_path) => (wide_nul(ico_path.as_os_str()), 0),
            None => (wide_nul(exe_path.as_os_str()), style.shortcut_icon_index()),
        };
        for lnk in shortcut_candidates() {
            update_one_shortcut(&lnk, exe_name, &icon_target_w, icon_index);
        }
    }

    fn update_one_shortcut(lnk: &Path, exe_name: &str, exe_w: &[u16], icon_index: i32) {
        let mut raw_link: *mut c_void = std::ptr::null_mut();
        // SAFETY: Apartment-threaded COM is initialized on this worker thread, and `raw_link`
        // receives an owned `IShellLinkW` pointer on `hr >= 0`.
        let hr = unsafe {
            CoCreateInstance(
                &raw const CLSID_SHELL_LINK,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &raw const IID_I_SHELL_LINK_W,
                &raw mut raw_link,
            )
        };
        if hr < 0 {
            return;
        }
        // SAFETY: `CoCreateInstance` succeeded and returned an owned `IShellLinkW` pointer.
        let Some(link_guard) = (unsafe { ComGuard::from_raw(raw_link.cast::<IShellLinkW>()) })
        else {
            return;
        };
        let link = link_guard.as_ptr();

        let mut raw_persist: *mut c_void = std::ptr::null_mut();
        // SAFETY: `link` is a valid `IShellLinkW`, and `IID_I_PERSIST_FILE` matches `IPersistFile`.
        let qi_hr = unsafe {
            ((*(*link).vtbl).query_interface)(
                link,
                &raw const IID_I_PERSIST_FILE,
                &raw mut raw_persist,
            )
        };
        if qi_hr < 0 {
            return;
        }
        // SAFETY: `QueryInterface` succeeded and transferred an owned `IPersistFile` reference.
        let Some(persist_guard) =
            (unsafe { ComGuard::from_raw(raw_persist.cast::<IPersistFile>()) })
        else {
            return;
        };
        let persist = persist_guard.as_ptr();

        let lnk_w = wide_nul(lnk.as_os_str());
        // SAFETY: `persist` is valid and `lnk_w` is NUL-terminated UTF-16 for `IPersistFile::Load`.
        let load_hr = unsafe { ((*(*persist).vtbl).load)(persist, lnk_w.as_ptr(), STGM_READWRITE) };
        if load_hr < 0 {
            return;
        }

        let mut target_buf = [0u16; 1024];
        // SAFETY: `target_buf` provides writable storage for `target_buf.len()` UTF-16 code units.
        let path_hr = unsafe {
            ((*(*link).vtbl).get_path)(
                link,
                target_buf.as_mut_ptr(),
                i32::try_from(target_buf.len()).unwrap_or(1024),
                std::ptr::null_mut(),
                0,
            )
        };
        if path_hr < 0 {
            return;
        }
        let end = target_buf
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(target_buf.len());
        let target = String::from_utf16_lossy(&target_buf[..end]);
        if !same_exe_name(&target, exe_name) {
            return;
        }

        // SAFETY: `exe_w` is NUL-terminated UTF-16 and `persist` is loaded from `lnk_w`.
        let saved = unsafe {
            let icon_hr = ((*(*link).vtbl).set_icon_location)(link, exe_w.as_ptr(), icon_index);
            icon_hr >= 0 && ((*(*persist).vtbl).save)(persist, std::ptr::null(), 1) >= 0
        };
        if saved {
            // SAFETY: `lnk_w` (and optional parent directory) are live NUL-terminated UTF-16 paths
            // matching `SHCNF_PATHW`, flushing both the `.lnk` item and its containing Start Menu /
            // Pinned Taskbar folder immediately.
            unsafe {
                SHChangeNotify(
                    SHCNE_UPDATEITEM,
                    SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
                    lnk_w.as_ptr().cast::<c_void>(),
                    std::ptr::null(),
                );
                if let Some(parent) = lnk.parent() {
                    let parent_w = wide_nul(parent.as_os_str());
                    SHChangeNotify(
                        SHCNE_UPDATEDIR,
                        SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
                        parent_w.as_ptr().cast::<c_void>(),
                        std::ptr::null(),
                    );
                }
            }
        }
    }

    fn sync_existing_hkcu_registry_icons(
        exe_path: &Path,
        distinct_ico: Option<&Path>,
        style: AppIconStyle,
    ) {
        let location = match distinct_ico {
            Some(ico_path) => format!("{},0", ico_path.display()),
            None => format_icon_resource_location(exe_path, style),
        };
        let data_w = wide_nul(OsStr::new(&location));
        let Some(cb_data) =
            u32::try_from(data_w.len().saturating_mul(std::mem::size_of::<u16>())).ok()
        else {
            return;
        };

        for &(subkey, value_name) in HKCU_ICON_TARGETS {
            let subkey_w = wide_nul(OsStr::new(subkey));
            let mut raw_key: Hkey = std::ptr::null_mut();
            // SAFETY: `RegOpenKeyExW` only opens an existing `HKCU` subkey (never creates missing
            // keys) and writes the opened handle to `raw_key` when returning `ERROR_SUCCESS`.
            let open_status = unsafe {
                RegOpenKeyExW(
                    hkey_current_user(),
                    subkey_w.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &raw mut raw_key,
                )
            };
            if open_status != ERROR_SUCCESS || raw_key.is_null() {
                continue;
            }
            let key_guard = RegKeyGuard(raw_key);
            let value_w = wide_nul(OsStr::new(value_name));
            let value_ptr = if value_name.is_empty() {
                std::ptr::null()
            } else {
                value_w.as_ptr()
            };
            // SAFETY: `key_guard.0` is an open `HKEY` with `KEY_SET_VALUE` permission, `value_ptr`
            // is null (for `(Default)`) or NUL-terminated UTF-16, and `data_w` is `cb_data` bytes
            // of NUL-terminated UTF-16 (`REG_SZ`).
            unsafe {
                let _ = RegSetValueExW(
                    key_guard.0,
                    value_ptr,
                    0,
                    REG_SZ,
                    data_w.as_ptr().cast::<u8>(),
                    cb_data,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    #[cfg(any(target_os = "windows", test))]
    use std::path::Path;

    use super::*;

    #[test]
    fn all_twelve_embedded_ico_payloads_have_valid_headers_six_plus_entries_and_distinct_bytes() {
        let mut distinct_payloads: HashSet<&'static [u8]> = HashSet::new();
        for style in AppIconStyle::ALL {
            let bytes = ico_bytes(style);
            assert!(
                bytes.len() >= 6,
                "ICO payload for {style:?} is shorter than the 6-byte ICONDIR header"
            );
            assert_eq!(
                &bytes[..4],
                &[0x00, 0x00, 0x01, 0x00],
                "ICO payload for {style:?} must begin with [0x00, 0x00, 0x01, 0x00]"
            );
            let entry_count = u16::from_le_bytes([bytes[4], bytes[5]]);
            assert!(
                entry_count >= 11,
                "ICO payload for {style:?} must embed all 11 Windows DPI sizes, got {entry_count}"
            );
            let min_dir_bytes = 6 + 16 * usize::from(entry_count);
            assert!(
                bytes.len() > min_dir_bytes,
                "ICO payload for {style:?} truncated ({} <= {min_dir_bytes})",
                bytes.len()
            );
            let mut sizes = Vec::with_capacity(usize::from(entry_count));
            for idx in 0..usize::from(entry_count) {
                let base = 6 + idx * 16;
                let side = if bytes[base] == 0 {
                    256u16
                } else {
                    u16::from(bytes[base])
                };
                let size = u32::from_le_bytes([
                    bytes[base + 8],
                    bytes[base + 9],
                    bytes[base + 10],
                    bytes[base + 11],
                ]) as usize;
                let offset = u32::from_le_bytes([
                    bytes[base + 12],
                    bytes[base + 13],
                    bytes[base + 14],
                    bytes[base + 15],
                ]) as usize;
                assert!(
                    offset + size <= bytes.len(),
                    "ICO frame {side}px out of bounds for {style:?}"
                );
                let frame = &bytes[offset..offset + size];
                if side <= 64 {
                    // Small/medium Windows Task Manager & Shell frames must be native 32-bit DIBs.
                    assert!(
                        frame.len() >= 40
                            && u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) == 40
                            && u16::from_le_bytes([frame[14], frame[15]]) == 32,
                        "ICO {side}px frame for {style:?} must be a 32-bit BITMAPINFOHEADER DIB"
                    );
                } else {
                    assert!(
                        frame.starts_with(b"\x89PNG\r\n\x1a\n"),
                        "ICO {side}px frame for {style:?} must be lossless PNG"
                    );
                }
                sizes.push(side);
            }
            for required in [16u16, 20, 24, 28, 32, 40, 48, 56, 64, 128, 256] {
                assert!(
                    sizes.contains(&required),
                    "ICO payload for {style:?} missing Windows DPI size {required}px (found {sizes:?})"
                );
            }
            assert!(
                distinct_payloads.insert(bytes),
                "duplicate ICO payload detected for {style:?}"
            );
        }
        assert_eq!(distinct_payloads.len(), 12);
    }

    #[test]
    fn same_exe_name_matches_case_insensitively_and_rejects_other_binaries() {
        assert!(same_exe_name(
            r"C:\Program Files\Ecclesia Editor\ecclesia-editor.exe",
            "ecclesia-editor.exe"
        ));
        assert!(same_exe_name(
            r"D:\Apps\Local\Programs\ECCLESIA-EDITOR.EXE",
            "ecclesia-editor.exe"
        ));
        assert!(same_exe_name(
            "D:/workspace/EcclesiaEditor/target/release/Ecclesia-Editor.Exe",
            "ecclesia-editor.exe"
        ));
        assert!(!same_exe_name(
            r"C:\Program Files\Ecclesia Editor\bin\ecclesia.exe",
            "ecclesia-editor.exe"
        ));
        assert!(!same_exe_name(
            r"C:\Windows\System32\cmd.exe",
            "ecclesia-editor.exe"
        ));
        assert!(!same_exe_name("", "ecclesia-editor.exe"));
        assert!(!same_exe_name(
            r"C:\Program Files\Ecclesia Editor\",
            "ecclesia-editor.exe"
        ));
    }

    #[test]
    fn format_icon_resource_location_uses_zero_for_default_and_negative_ids_for_alternates() {
        let exe = Path::new(r"C:\Program Files\Ecclesia Editor\ecclesia-editor.exe");
        assert_eq!(
            format_icon_resource_location(exe, AppIconStyle::Icon01),
            r"C:\Program Files\Ecclesia Editor\ecclesia-editor.exe,0"
        );
        for (expected_res_id, style) in (2i32..=12).zip(AppIconStyle::ALL.into_iter().skip(1)) {
            assert_eq!(
                format_icon_resource_location(exe, style),
                format!(r"C:\Program Files\Ecclesia Editor\ecclesia-editor.exe,-{expected_res_id}"),
                "unexpected resource location for {style:?}"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn win32_com_abi_struct_layouts_match_windows_sdk() {
        assert_eq!(std::mem::size_of::<win::Guid>(), 16);
        assert_eq!(std::mem::size_of::<win::PropertyKey>(), 20);
        assert_eq!(std::mem::align_of::<win::PropVariant>(), 8);
        assert_eq!(std::mem::offset_of!(win::PropVariant, _pwsz_val), 8);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<win::PropVariant>(), 24);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(std::mem::size_of::<win::PropVariant>(), 16);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn all_twelve_styles_resolve_valid_non_null_win32_hicons_at_small_and_big_metrics() {
        for side in [16, 20, 24, 28, 32, 40, 48] {
            let mut seen = HashSet::new();
            for style in AppIconStyle::ALL {
                let hicon = win::resolve_hicon(std::ptr::null_mut(), style, side, side);
                assert!(
                    !hicon.is_null(),
                    "resolve_hicon({side}x{side}) returned null for {style:?}"
                );
                assert!(
                    seen.insert(hicon as usize),
                    "duplicate {side}x{side} HICON handle for {style:?}"
                );
            }
        }
    }
}
