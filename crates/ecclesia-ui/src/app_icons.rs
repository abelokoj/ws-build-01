#![forbid(unsafe_code)]
//! Selectable flagship Main App Icons (`#01` through `#12`, `_v3` 3D-inscribed studio editions)
//! with cached `data:image/png;base64,...` UI previews and an OS-level live hot-swap hook.
//!
//! [`AppIconStyle::Icon01`] (`#01 Royal Ultramarine & Coral`) is the default application icon
//! (`RT_GROUP_ICON` `1`). Selecting any of the 12 styles in **Settings -> Appearance** updates
//! reactive in-app surfaces instantaneously and invokes the registered OS applier (`ecclesia-app`)
//! to hot-swap the live Windows Taskbar, System Menu (`Alt+Space`), `Alt+Tab`, window title bars,
//! Start Menu `.lnk`, Desktop `.lnk`, pinned Taskbar `.lnk`, and Explorer context-menu icons
//! without restarting the application.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

const ICON_01_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-01-64.png");
const ICON_02_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-02-64.png");
const ICON_03_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-03-64.png");
const ICON_04_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-04-64.png");
const ICON_05_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-05-64.png");
const ICON_06_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-06-64.png");
const ICON_07_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-07-64.png");
const ICON_08_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-08-64.png");
const ICON_09_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-09-64.png");
const ICON_10_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-10-64.png");
const ICON_11_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-11-64.png");
const ICON_12_PNG: &[u8] = include_bytes!("../assets/app_icons/app-icon-12-64.png");

/// Selectable Main App Icon style (`#01` default through `#12`).
///
/// Embedded Windows `RT_GROUP_ICON` resource IDs (`1..=12`) stay strictly synchronized with
/// `crates/ecclesia-app/build.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AppIconStyle {
    /// `#01` (Default): Royal Ultramarine & Coral Fountain Pen (`RT_GROUP_ICON` `1`).
    #[default]
    Icon01,
    /// `#02`: Imperial Malachite & Amber 18k Gold Fountain Pen (`RT_GROUP_ICON` `2`).
    Icon02,
    /// `#03`: Warm Ceramic Alabaster & Bordeaux Rose-Gold Pen (`RT_GROUP_ICON` `3`).
    Icon03,
    /// `#04`: Piano-Black Onyx & 24k Solid Gold Bullion Pen (`RT_GROUP_ICON` `4`).
    Icon04,
    /// `#05`: Nord Aurora Indigo & Ice-Cyan Titanium Pen (`RT_GROUP_ICON` `5`).
    Icon05,
    /// `#06`: Sunset Siena-Terracotta & Satin-Platinum Stylus (`RT_GROUP_ICON` `6`).
    Icon06,
    /// `#07`: Aegean Turquoise-Lagoon & Mandarin Ribbon Pen (`RT_GROUP_ICON` `7`).
    Icon07,
    /// `#08`: Royal Cyber-Violet Studio Console (`RT_GROUP_ICON` `8`).
    Icon08,
    /// `#09`: Sky-Cerulean Manuscript & Emerald-Jade Pen (`RT_GROUP_ICON` `9`).
    Icon09,
    /// `#10`: Space-Graphite Titanium & International-Orange Pen (`RT_GROUP_ICON` `10`).
    Icon10,
    /// `#11`: Luminous Jade-Emerald Glass Prompt Console (`RT_GROUP_ICON` `11`).
    Icon11,
    /// `#12`: Royal Rose-Amethyst Couture Manuscript (`RT_GROUP_ICON` `12`).
    Icon12,
}

impl AppIconStyle {
    /// All 12 flagship app icon editions in Settings display order (`#01` default first).
    pub const ALL: [Self; 12] = [
        Self::Icon01,
        Self::Icon02,
        Self::Icon03,
        Self::Icon04,
        Self::Icon05,
        Self::Icon06,
        Self::Icon07,
        Self::Icon08,
        Self::Icon09,
        Self::Icon10,
        Self::Icon11,
        Self::Icon12,
    ];

    /// 1-based edition number (`1..=12`).
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::Icon01 => 1,
            Self::Icon02 => 2,
            Self::Icon03 => 3,
            Self::Icon04 => 4,
            Self::Icon05 => 5,
            Self::Icon06 => 6,
            Self::Icon07 => 7,
            Self::Icon08 => 8,
            Self::Icon09 => 9,
            Self::Icon10 => 10,
            Self::Icon11 => 11,
            Self::Icon12 => 12,
        }
    }

    /// Stable persisted identifier stored in `.ecclesia/settings.json` (`app_icon_style`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Icon01 => "01",
            Self::Icon02 => "02",
            Self::Icon03 => "03",
            Self::Icon04 => "04",
            Self::Icon05 => "05",
            Self::Icon06 => "06",
            Self::Icon07 => "07",
            Self::Icon08 => "08",
            Self::Icon09 => "09",
            Self::Icon10 => "10",
            Self::Icon11 => "11",
            Self::Icon12 => "12",
        }
    }

    /// Parses a persisted style identifier (`"01".."12"`, `"1".."12"`, `"default"`, or slug aliases).
    #[must_use]
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "01" | "1" | "icon01" | "icon-01" | "default" | "ultramarine" => Some(Self::Icon01),
            "02" | "2" | "icon02" | "icon-02" | "malachite" | "amber" => Some(Self::Icon02),
            "03" | "3" | "icon03" | "icon-03" | "alabaster" | "silver" => Some(Self::Icon03),
            "04" | "4" | "icon04" | "icon-04" | "onyx" | "gold" => Some(Self::Icon04),
            "05" | "5" | "icon05" | "icon-05" | "nord" | "gunmetal" => Some(Self::Icon05),
            "06" | "6" | "icon06" | "icon-06" | "terracotta" => Some(Self::Icon06),
            "07" | "7" | "icon07" | "icon-07" | "turquoise" => Some(Self::Icon07),
            "08" | "8" | "icon08" | "icon-08" | "cyber-violet" | "violet" => Some(Self::Icon08),
            "09" | "9" | "icon09" | "icon-09" | "cerulean" => Some(Self::Icon09),
            "10" | "icon10" | "icon-10" | "titanium" | "orange" => Some(Self::Icon10),
            "11" | "icon11" | "icon-11" | "jade" | "mint" => Some(Self::Icon11),
            "12" | "icon12" | "icon-12" | "amethyst" | "rose-amethyst" => Some(Self::Icon12),
            _ => None,
        }
    }

    /// Human-readable display label shown in Settings -> Appearance.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Icon01 => "#01 Royal Ultramarine & Coral (Default)",
            Self::Icon02 => "#02 Imperial Malachite & Amber",
            Self::Icon03 => "#03 Warm Alabaster & Bordeaux",
            Self::Icon04 => "#04 Piano-Black Onyx & 24k Gold",
            Self::Icon05 => "#05 Nord Indigo & Ice-Cyan",
            Self::Icon06 => "#06 Sunset Terracotta & Titanium",
            Self::Icon07 => "#07 Aegean Turquoise & Mandarin",
            Self::Icon08 => "#08 Cyber-Violet Studio Console",
            Self::Icon09 => "#09 Cerulean Manuscript & Jade",
            Self::Icon10 => "#10 Space-Titanium & Intl Orange",
            Self::Icon11 => "#11 Jade-Emerald Glass Console",
            Self::Icon12 => "#12 Rose-Amethyst Couture Sheet",
        }
    }

    /// Compact title suitable for narrow grid tiles in Settings.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Icon01 => "#01 Ultramarine",
            Self::Icon02 => "#02 Malachite",
            Self::Icon03 => "#03 Alabaster",
            Self::Icon04 => "#04 Onyx 24k",
            Self::Icon05 => "#05 Nord Cyan",
            Self::Icon06 => "#06 Terracotta",
            Self::Icon07 => "#07 Turquoise",
            Self::Icon08 => "#08 Cyber-Violet",
            Self::Icon09 => "#09 Cerulean",
            Self::Icon10 => "#10 Intl Orange",
            Self::Icon11 => "#11 Jade Console",
            Self::Icon12 => "#12 Rose-Amethyst",
        }
    }

    /// Embedded Windows PE `RT_GROUP_ICON` resource identifier (`1..=12`).
    #[must_use]
    pub const fn resource_id(self) -> u16 {
        self.number() as u16
    }

    /// Converts an embedded `RT_GROUP_ICON` resource identifier (`1..=12`) back to [`AppIconStyle`].
    #[must_use]
    pub const fn from_resource_id(res_id: u16) -> Self {
        match res_id {
            2 => Self::Icon02,
            3 => Self::Icon03,
            4 => Self::Icon04,
            5 => Self::Icon05,
            6 => Self::Icon06,
            7 => Self::Icon07,
            8 => Self::Icon08,
            9 => Self::Icon09,
            10 => Self::Icon10,
            11 => Self::Icon11,
            12 => Self::Icon12,
            _ => Self::Icon01,
        }
    }

    /// Windows Shell icon index passed to `IShellLinkW::SetIconLocation(exe, index)` and registry
    /// `DefaultIcon` / `DisplayIcon` entries (`0` for primary `RT_GROUP_ICON` 1, `-<res_id>` for
    /// alternate embedded `RT_GROUP_ICON` resources `2..=12`).
    #[must_use]
    pub const fn shortcut_icon_index(self) -> i32 {
        match self {
            Self::Icon01 => 0,
            other => -(other.resource_id() as i32),
        }
    }

    /// Raw 64x64 RGBA PNG bytes for this icon style.
    #[must_use]
    pub const fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Icon01 => ICON_01_PNG,
            Self::Icon02 => ICON_02_PNG,
            Self::Icon03 => ICON_03_PNG,
            Self::Icon04 => ICON_04_PNG,
            Self::Icon05 => ICON_05_PNG,
            Self::Icon06 => ICON_06_PNG,
            Self::Icon07 => ICON_07_PNG,
            Self::Icon08 => ICON_08_PNG,
            Self::Icon09 => ICON_09_PNG,
            Self::Icon10 => ICON_10_PNG,
            Self::Icon11 => ICON_11_PNG,
            Self::Icon12 => ICON_12_PNG,
        }
    }

    /// Cached `data:image/png;base64,...` URI for rendering inside NSH `image(...)` elements.
    #[must_use]
    pub fn data_uri(self) -> String {
        static CACHE: [OnceLock<String>; 12] = [
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
        ];
        let slot = usize::from(self.number() - 1);
        CACHE[slot]
            .get_or_init(|| {
                format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(self.png_bytes())
                )
            })
            .clone()
    }
}

/// Process-wide active `RT_GROUP_ICON` resource ID (`1..=12`, defaulting to `1` = [`AppIconStyle::Icon01`]).
static ACTIVE_RESOURCE_ID: AtomicU16 = AtomicU16::new(1);

/// Registered platform callback (`ecclesia-app`) that pushes icon changes to OS windows, Taskbar,
/// System Menu, Start Menu `.lnk` shortcuts, and Explorer context-menu entries immediately.
static OS_ICON_APPLIER: OnceLock<fn(AppIconStyle, bool)> = OnceLock::new();

/// Returns the currently active process-wide [`AppIconStyle`].
#[must_use]
pub fn active_app_icon() -> AppIconStyle {
    AppIconStyle::from_resource_id(ACTIVE_RESOURCE_ID.load(Ordering::Relaxed))
}

/// Records `style` as the active process-wide icon without invoking OS shortcut sync.
pub fn set_active_app_icon_quiet(style: AppIconStyle) {
    ACTIVE_RESOURCE_ID.store(style.resource_id(), Ordering::Relaxed);
}

/// Registers the desktop binary's OS icon applier callback `(style, update_shell_shortcuts)`.
pub fn register_os_app_icon_applier(applier: fn(AppIconStyle, bool)) {
    let _ = OS_ICON_APPLIER.set(applier);
}

/// Applies `style` across all live OS windows (`WM_SETICON` / taskbar / system menu) immediately,
/// and when `sync_shell_shortcuts` is `true`, also refreshes Start Menu, Desktop, pinned Taskbar,
/// and Explorer icon entries asynchronously.
pub fn apply_os_app_icon(style: AppIconStyle, sync_shell_shortcuts: bool) {
    set_active_app_icon_quiet(style);
    if let Some(applier) = OS_ICON_APPLIER.get() {
        applier(style, sync_shell_shortcuts);
    }
}

/// Re-stamps [`active_app_icon`] onto all currently open OS windows of this process (e.g. right
/// after opening the standalone Settings window or a detached preview window).
pub fn refresh_open_window_icons() {
    let current = active_app_icon();
    if let Some(applier) = OS_ICON_APPLIER.get() {
        applier(current, false);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_twelve_app_icons_round_trip_and_encode_distinct_valid_pngs() {
        assert_eq!(AppIconStyle::default(), AppIconStyle::Icon01);
        assert_eq!(AppIconStyle::ALL.len(), 12);

        let mut seen_uris = HashSet::new();
        for (idx, style) in AppIconStyle::ALL.into_iter().enumerate() {
            let expected_num = u8::try_from(idx + 1).expect("1..=12");
            assert_eq!(style.number(), expected_num);
            assert_eq!(style.resource_id(), u16::from(expected_num));
            assert_eq!(AppIconStyle::from_resource_id(style.resource_id()), style);
            assert_eq!(AppIconStyle::from_id(style.id()), Some(style));
            assert_eq!(
                AppIconStyle::from_id(&expected_num.to_string()),
                Some(style)
            );
            if idx == 0 {
                assert_eq!(style.shortcut_icon_index(), 0);
            } else {
                assert_eq!(style.shortcut_icon_index(), -i32::from(style.resource_id()));
            }

            let bytes = style.png_bytes();
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "style {style:?} must embed valid PNG bytes"
            );
            let uri = style.data_uri();
            assert!(uri.starts_with("data:image/png;base64,"));
            assert!(
                seen_uris.insert(uri),
                "duplicate PNG data URI for {style:?}"
            );
        }
        assert_eq!(seen_uris.len(), 12);
    }

    #[test]
    fn active_app_icon_atomic_state_updates_cleanly() {
        let prev = active_app_icon();
        set_active_app_icon_quiet(AppIconStyle::Icon08);
        assert_eq!(active_app_icon(), AppIconStyle::Icon08);
        set_active_app_icon_quiet(prev);
        assert_eq!(active_app_icon(), prev);
    }
}
