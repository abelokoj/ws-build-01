//! Embeds `packaging/windows/Assets/ecclesia.ico` as Windows PE `RT_GROUP_ICON` resource ID `1`
//! (used by Windows Explorer, Start Menu / Taskbar shortcuts, Alt+Tab, and NSH's window class
//! `LoadIconW(.., 1)` + runtime `WM_SETICON`).
//!
//! Writes a standard Win32 `.res` file directly without requiring `rc.exe` on `PATH`; the MSVC
//! linker consumes `.res` inputs directly via `cargo:rustc-link-arg-bins`.

use std::path::PathBuf;
use std::{env, fs};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// `MOVEABLE | PURE | DISCARDABLE`, matching `rc.exe` icon resources.
const ICON_FLAGS: u16 = 0x1030;

fn main() {
    let manifest =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let app_icon = manifest.join("../../packaging/windows/Assets/ecclesia.ico");
    println!("cargo:rerun-if-changed={}", app_icon.display());

    let windows_msvc = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !windows_msvc {
        return;
    }

    let ico = fs::read(&app_icon)
        .unwrap_or_else(|e| panic!("failed to read app icon {}: {e}", app_icon.display()));
    let res_path =
        PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("ecclesia-editor.res");
    fs::write(&res_path, build_icon_res(1, &ico)).expect("failed to write ecclesia-editor.res");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

/// Builds a binary Win32 `.res` image containing each sub-image of `ico` as `RT_ICON` (ids `1..`)
/// and the directory header as `RT_GROUP_ICON` `group_id`.
fn build_icon_res(group_id: u16, ico: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // Standard empty leading header record required at offset 0 of every 32-bit `.res` file.
    push_record(&mut out, 0, 0, 0, &[]);

    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let dword = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().expect("four bytes"));
    assert!(
        ico.len() >= 6 && word(0) == 0 && word(2) == 1,
        "packaging/windows/Assets/ecclesia.ico is not a valid .ico file"
    );

    let count = word(4);
    let mut group = Vec::with_capacity(6 + 14 * usize::from(count));
    group.extend_from_slice(&[0, 0, 1, 0]);
    group.extend_from_slice(&count.to_le_bytes());

    for i in 0..count {
        let entry = 6 + 16 * usize::from(i);
        let size = dword(entry + 8) as usize;
        let offset = dword(entry + 12) as usize;
        let icon_id = i.checked_add(1).expect("icon resource id overflow");
        push_record(
            &mut out,
            RT_ICON,
            icon_id,
            ICON_FLAGS,
            &ico[offset..offset + size],
        );
        // Copy ICONDIRENTRY fields (12 bytes) + 2-byte resource ID (replacing 4-byte file offset).
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_record(&mut out, RT_GROUP_ICON, group_id, ICON_FLAGS, &group);
    out
}

/// Appends one language-neutral ordinal-named resource record, 4-byte aligned.
fn push_record(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    let ordinal = |v: u16| [0xff, 0xff, v.to_le_bytes()[0], v.to_le_bytes()[1]];
    let size = u32::try_from(data.len()).expect("icon resource under 4 GiB");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&ordinal(kind));
    out.extend_from_slice(&ordinal(name));
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}
