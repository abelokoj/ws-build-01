#![forbid(unsafe_code)]
//! OKLCH lightness-ladder palette engine, starter theme families, and WCAG AA/AAA contrast audit.
//!
//! Built on a calibrated OKLCH architecture: every theme family supplies `(hue, chroma, tint)`
//! and optional accent overrides; light, dark, and high-contrast variants derive deterministically from
//! calibrated lightness ladders and are verified by automated WCAG contrast tests.

use nsh_base::{ScrollbarLook, ScrollbarMode, ScrollbarTheme, Theme};
use nsh_core::element::{Tokens, set_color_scheme, set_tokens};
use nsh_core::geometry::px;
use nsh_core::platform::Appearance;
use nsh_core::prelude::SharedString;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use crate::scrollbar::{
    SCROLLBAR_IDLE_WIDTH_PX, SCROLLBAR_MAX_RAIL_FRACTION, SCROLLBAR_MAX_THUMB_PX,
    SCROLLBAR_MIN_THUMB_PX, SCROLLBAR_TRACK_WIDTH_PX, compute_bounded_thumb_length,
    compute_scrollbar_display_width, install_global_scrollbar,
};

/// Default monospace code font stack with bundled hinted `Maple Mono NF` first.
pub const DEFAULT_CODE_FONT_STACK: &str = "\"Maple Mono NF\", \"JetBrains Mono\", \"Cascadia Code\", \"SF Mono\", ui-monospace, monospace";

/// Default primary code font family name (bundled with Regular, Bold, Italic & Bold Italic).
pub const DEFAULT_CODE_FONT_FAMILY: &str = "Maple Mono NF";

/// Builds a CSS-style monospace font fallback stack prioritizing `primary_family` (preserving
/// its native Regular, Bold, Italic, and Bold Italic faces) before [`DEFAULT_CODE_FONT_STACK`].
#[must_use]
pub fn code_font_stack_for(primary_family: &str) -> String {
    let trimmed = primary_family.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT_CODE_FONT_FAMILY) {
        return DEFAULT_CODE_FONT_STACK.to_owned();
    }
    let sanitized = trimmed.replace('"', "");
    format!("\"{sanitized}\", {DEFAULT_CODE_FONT_STACK}")
}

/// Math-capable Unicode glyph font stack prioritizing bundled OFL `Fira Math` (`FiraMath-Regular.otf`)
/// so all 580+ Typst math symbols render identically across Windows, macOS, and Linux, falling back
/// to `Cambria Math`, `STIX Two Math`, and `DejaVu Sans`.
pub const DEFAULT_MATH_FONT_STACK: &str = "\"Fira Math\", \"Cambria Math\", \"STIX Two Math\", \"Segoe UI Symbol\", \"DejaVu Sans\", \"Segoe UI\", sans-serif";

/// Standard (WCAG AA) vs. High-Contrast (WCAG AAA) palette ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Contrast {
    /// Standard surfaces with >= 4.5:1 text and >= 3:1 control contrast.
    #[default]
    Standard,
    /// High-contrast surfaces with >= 7:1 text and >= 4.5:1 control contrast.
    High,
}

/// UI layout density preset governing shell bar and panel geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Density {
    /// Tighter heights (`32px` title bar, `32px` rail, `22px` status bar).
    Compact,
    /// Balanced default (`40px` title bar, `38px` rail, `26px` status bar).
    #[default]
    Regular,
    /// Airier spacing (`46px` title bar, `44px` rail, `30px` status bar).
    Spacious,
}

/// Chrome dimension metrics derived from [`Density`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChromeMetrics {
    /// Title / Top tab bar height in points.
    pub title_bar_height: f32,
    /// Individual floating tab pill height in points.
    pub tab_height: f32,
    /// Two-level tab stack sub-bar height in points.
    pub stack_subbar_height: f32,
    /// Address / breadcrumb toolbar height in points.
    pub address_bar_height: f32,
    /// Side icon rail width in points.
    pub rail_width: f32,
    /// Default side panel drawer width in points.
    pub drawer_default_width: f32,
    /// Bottom status bar height in points.
    pub status_bar_height: f32,
}

impl Density {
    /// Returns the shell bar and panel measurements for this density preset.
    #[must_use]
    pub const fn metrics(self) -> ChromeMetrics {
        match self {
            Self::Compact => ChromeMetrics {
                title_bar_height: 32.0,
                tab_height: 26.0,
                stack_subbar_height: 28.0,
                address_bar_height: 30.0,
                rail_width: 32.0,
                drawer_default_width: 236.0,
                status_bar_height: 22.0,
            },
            Self::Regular => ChromeMetrics {
                title_bar_height: 40.0,
                tab_height: 30.0,
                stack_subbar_height: 34.0,
                address_bar_height: 36.0,
                rail_width: 38.0,
                drawer_default_width: 260.0,
                status_bar_height: 26.0,
            },
            Self::Spacious => ChromeMetrics {
                title_bar_height: 46.0,
                tab_height: 34.0,
                stack_subbar_height: 38.0,
                address_bar_height: 42.0,
                rail_width: 44.0,
                drawer_default_width: 300.0,
                status_bar_height: 30.0,
            },
        }
    }
}

/// OKLCH hue/chroma/tint parameters defining a built-in theme family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeFamily {
    /// Stable machine identifier stored in settings.
    pub id: &'static str,
    /// Human-readable display name.
    pub label: &'static str,
    /// Primary accent OKLCH hue in degrees (`0.0..360.0`).
    pub hue: f32,
    /// Accent chroma (`0.0..0.24`).
    pub chroma: f32,
    /// Subtle surface tint multiplier (`0.0..1.0`).
    pub tint: f32,
}

/// Built-in starter theme families, including **Dracula**
/// (`#282A36` / `#F8F8F2` / `#BD93F9`), **Material** (`#212121` / `#EEFFFF` / `#80CBC4`),
/// **Tokyo Night** (`#1A1B26` / `#C0CAF5` / `#7AA2F7`), and **Catppuccin**
/// (`#1E1E2E` / `#CDD6F4` / `#CBA6F7`).
pub const FAMILIES: [ThemeFamily; 9] = [
    ThemeFamily {
        id: "ecclesia-neutral",
        label: "Ecclesia Cobalt",
        hue: 255.0,
        chroma: 0.16,
        tint: 0.06,
    },
    ThemeFamily {
        id: "dracula",
        label: "Dracula",
        hue: 280.0,
        chroma: 0.16,
        tint: 0.08,
    },
    ThemeFamily {
        id: "material",
        label: "Material",
        hue: 175.0,
        chroma: 0.12,
        tint: 0.0,
    },
    ThemeFamily {
        id: "tokyo-night",
        label: "Tokyo Night",
        hue: 262.0,
        chroma: 0.15,
        tint: 0.07,
    },
    ThemeFamily {
        id: "catppuccin",
        label: "Catppuccin",
        hue: 295.0,
        chroma: 0.15,
        tint: 0.07,
    },
    ThemeFamily {
        id: "crimson-slate",
        label: "Crimson Slate",
        hue: 22.0,
        chroma: 0.17,
        tint: 0.05,
    },
    ThemeFamily {
        id: "paper-typst",
        label: "Paper Typst",
        hue: 205.0,
        chroma: 0.13,
        tint: 0.07,
    },
    ThemeFamily {
        id: "forest-pine",
        label: "Forest Pine",
        hue: 155.0,
        chroma: 0.14,
        tint: 0.06,
    },
    ThemeFamily {
        id: "amethyst-dusk",
        label: "Amethyst Dusk",
        hue: 295.0,
        chroma: 0.15,
        tint: 0.06,
    },
];

/// Fixed semantic hues that remain constant across all theme families.
const HUE_DESTRUCTIVE: f32 = 27.0;
const HUE_WARNING: f32 = 70.0;
const HUE_SUCCESS: f32 = 150.0;
const HUE_INFO: f32 = 255.0;
const HUE_TYPST: f32 = 205.0;

/// User-selected theme configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeChoice {
    /// Selected color family.
    pub family_id: &'static str,
    /// Standard AA or High-Contrast AAA ladder.
    pub contrast: Contrast,
    /// Light, Dark, or follow System appearance.
    pub appearance: Appearance,
    /// Corner radius base in points (`0.0..=14.0`, default `8.0`).
    pub radius_px: f32,
    /// Layout density preset.
    pub density: Density,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            family_id: FAMILIES[0].id,
            contrast: Contrast::Standard,
            appearance: Appearance::Light,
            radius_px: 8.0,
            density: Density::Regular,
        }
    }
}

/// Finds a built-in [`ThemeFamily`] by ID, falling back to the default family.
#[must_use]
pub fn family_by_id(id: &str) -> ThemeFamily {
    FAMILIES
        .iter()
        .copied()
        .find(|f| f.id == id)
        .unwrap_or(FAMILIES[0])
}

/// Lightness ladder for one variant (light or dark, standard or high-contrast).
#[derive(Debug, Clone, Copy)]
struct Levels {
    background: f32,
    foreground: f32,
    card: f32,
    popover: f32,
    primary: f32,
    primary_chroma: f32,
    on_primary: f32,
    secondary: f32,
    on_secondary: f32,
    muted: f32,
    muted_foreground: f32,
    accent: f32,
    on_accent: f32,
    border: f32,
    input: f32,
    sidebar: f32,
    sidebar_accent: f32,
    sidebar_foreground: f32,
    tab_bar: f32,
    editor_bg: f32,
    destructive: f32,
    success: f32,
    warning: f32,
    info: f32,
    typst: f32,
    on_semantic: f32,
}

const LIGHT: Levels = Levels {
    background: 0.985,
    foreground: 0.20,
    card: 0.996,
    popover: 0.998,
    primary: 0.48,
    primary_chroma: 1.0,
    on_primary: 0.99,
    secondary: 0.95,
    on_secondary: 0.22,
    muted: 0.95,
    muted_foreground: 0.45,
    accent: 0.925,
    on_accent: 0.20,
    border: 0.87,
    input: 0.60,
    sidebar: 0.96,
    sidebar_accent: 0.91,
    sidebar_foreground: 0.20,
    tab_bar: 0.94,
    editor_bg: 0.994,
    destructive: 0.50,
    success: 0.47,
    warning: 0.48,
    info: 0.48,
    typst: 0.49,
    on_semantic: 0.99,
};

const DARK: Levels = Levels {
    background: 0.17,
    foreground: 0.945,
    card: 0.205,
    popover: 0.225,
    primary: 0.72,
    primary_chroma: 0.88,
    on_primary: 0.15,
    secondary: 0.255,
    on_secondary: 0.945,
    muted: 0.24,
    muted_foreground: 0.74,
    accent: 0.29,
    on_accent: 0.96,
    border: 0.30,
    input: 0.54,
    sidebar: 0.155,
    sidebar_accent: 0.26,
    sidebar_foreground: 0.94,
    tab_bar: 0.135,
    editor_bg: 0.18,
    destructive: 0.70,
    success: 0.75,
    warning: 0.80,
    info: 0.72,
    typst: 0.74,
    on_semantic: 0.14,
};

const HIGH_CONTRAST_LIGHT: Levels = Levels {
    background: 1.0,
    foreground: 0.0,
    card: 1.0,
    popover: 1.0,
    primary: 0.36,
    primary_chroma: 0.85,
    on_primary: 1.0,
    secondary: 0.94,
    on_secondary: 0.0,
    muted: 0.94,
    muted_foreground: 0.28,
    accent: 0.90,
    on_accent: 0.0,
    border: 0.45,
    input: 0.38,
    sidebar: 0.965,
    sidebar_accent: 0.88,
    sidebar_foreground: 0.0,
    tab_bar: 0.93,
    editor_bg: 1.0,
    destructive: 0.38,
    success: 0.35,
    warning: 0.36,
    info: 0.36,
    typst: 0.36,
    on_semantic: 1.0,
};

const HIGH_CONTRAST_DARK: Levels = Levels {
    background: 0.0,
    foreground: 1.0,
    card: 0.06,
    popover: 0.08,
    primary: 0.82,
    primary_chroma: 0.75,
    on_primary: 0.0,
    secondary: 0.14,
    on_secondary: 1.0,
    muted: 0.12,
    muted_foreground: 0.85,
    accent: 0.18,
    on_accent: 1.0,
    border: 0.68,
    input: 0.72,
    sidebar: 0.04,
    sidebar_accent: 0.18,
    sidebar_foreground: 1.0,
    tab_bar: 0.02,
    editor_bg: 0.0,
    destructive: 0.78,
    success: 0.84,
    warning: 0.88,
    info: 0.82,
    typst: 0.83,
    on_semantic: 0.0,
};

#[derive(Debug, Clone, Copy)]
struct Oklch {
    l: f32,
    c: f32,
    h: f32,
}

impl Oklch {
    fn css(self) -> String {
        format!("oklch({:.4} {:.4} {:.1})", self.l, self.c, self.h)
    }

    #[cfg(test)]
    /// Converts OKLCH to clamped linear-sRGB `[r, g, b]` for exact WCAG relative luminance checks.
    fn to_linear_srgb(self) -> [f64; 3] {
        let l = f64::from(self.l);
        let c = f64::from(self.c);
        let h_rad = f64::from(self.h).to_radians();
        let a = c * h_rad.cos();
        let b = c * h_rad.sin();

        let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
        let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
        let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;

        let l3 = l_ * l_ * l_;
        let m3 = m_ * m_ * m_;
        let s3 = s_ * s_ * s_;

        let r =
            (4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3).clamp(0.0, 1.0);
        let g =
            (-1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3).clamp(0.0, 1.0);
        let b_out =
            (-0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3).clamp(0.0, 1.0);
        [r, g, b_out]
    }

    #[cfg(test)]
    fn relative_luminance(self) -> f64 {
        let [r, g, b] = self.to_linear_srgb();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
}

/// Computes the WCAG 2.x contrast ratio (`1.0..=21.0`) between two OKLCH colors.
#[cfg(test)]
fn contrast_ratio(a: Oklch, b: Oklch) -> f64 {
    let la = a.relative_luminance();
    let lb = b.relative_luminance();
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn build_side(family: ThemeFamily, levels: Levels, high_contrast: bool) -> Map<String, Value> {
    let surface_c = if high_contrast {
        0.0
    } else {
        (family.chroma * family.tint).min(0.018)
    };
    let accent_c = family.chroma * levels.primary_chroma;

    let mut map = Map::new();
    let mut put = |k: &str, color: Oklch| {
        map.insert(k.to_owned(), Value::String(color.css()));
    };

    put(
        "background",
        Oklch {
            l: levels.background,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "foreground",
        Oklch {
            l: levels.foreground,
            c: surface_c * 0.5,
            h: family.hue,
        },
    );
    put(
        "card",
        Oklch {
            l: levels.card,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "card-foreground",
        Oklch {
            l: levels.foreground,
            c: surface_c * 0.5,
            h: family.hue,
        },
    );
    put(
        "popover",
        Oklch {
            l: levels.popover,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "popover-foreground",
        Oklch {
            l: levels.foreground,
            c: surface_c * 0.5,
            h: family.hue,
        },
    );
    put(
        "primary",
        Oklch {
            l: levels.primary,
            c: accent_c,
            h: family.hue,
        },
    );
    put(
        "primary-foreground",
        Oklch {
            l: levels.on_primary,
            c: 0.0,
            h: family.hue,
        },
    );
    put(
        "secondary",
        Oklch {
            l: levels.secondary,
            c: surface_c * 1.2,
            h: family.hue,
        },
    );
    put(
        "secondary-foreground",
        Oklch {
            l: levels.on_secondary,
            c: 0.0,
            h: family.hue,
        },
    );
    put(
        "muted",
        Oklch {
            l: levels.muted,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "muted-foreground",
        Oklch {
            l: levels.muted_foreground,
            c: surface_c * 0.6,
            h: family.hue,
        },
    );
    put(
        "accent",
        Oklch {
            l: levels.accent,
            c: surface_c * 1.5,
            h: family.hue,
        },
    );
    put(
        "accent-foreground",
        Oklch {
            l: levels.on_accent,
            c: 0.0,
            h: family.hue,
        },
    );
    put(
        "border",
        Oklch {
            l: levels.border,
            c: surface_c * 1.1,
            h: family.hue,
        },
    );
    put(
        "input",
        Oklch {
            l: levels.input,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "ring",
        Oklch {
            l: levels.primary,
            c: accent_c,
            h: family.hue,
        },
    );
    put(
        "sidebar",
        Oklch {
            l: levels.sidebar,
            c: surface_c * 1.1,
            h: family.hue,
        },
    );
    put(
        "sidebar-foreground",
        Oklch {
            l: levels.sidebar_foreground,
            c: surface_c * 0.4,
            h: family.hue,
        },
    );
    put(
        "sidebar-accent",
        Oklch {
            l: levels.sidebar_accent,
            c: surface_c * 1.5,
            h: family.hue,
        },
    );
    put(
        "sidebar-accent-foreground",
        Oklch {
            l: levels.on_accent,
            c: 0.0,
            h: family.hue,
        },
    );
    put(
        "sidebar-border",
        Oklch {
            l: levels.border,
            c: surface_c,
            h: family.hue,
        },
    );
    put(
        "sidebar-primary",
        Oklch {
            l: levels.primary,
            c: accent_c,
            h: family.hue,
        },
    );
    put(
        "sidebar-primary-foreground",
        Oklch {
            l: levels.on_primary,
            c: 0.0,
            h: family.hue,
        },
    );
    put(
        "sidebar-ring",
        Oklch {
            l: levels.primary,
            c: accent_c,
            h: family.hue,
        },
    );
    put(
        "destructive",
        Oklch {
            l: levels.destructive,
            c: 0.18,
            h: HUE_DESTRUCTIVE,
        },
    );
    put(
        "destructive-foreground",
        Oklch {
            l: levels.on_semantic,
            c: 0.0,
            h: HUE_DESTRUCTIVE,
        },
    );

    // Ecclesia-specific semantic tokens
    put(
        "tab-bar",
        Oklch {
            l: levels.tab_bar,
            c: surface_c * 1.2,
            h: family.hue,
        },
    );
    put(
        "editor-bg",
        Oklch {
            l: levels.editor_bg,
            c: surface_c * 0.5,
            h: family.hue,
        },
    );
    put(
        "success",
        Oklch {
            l: levels.success,
            c: 0.14,
            h: HUE_SUCCESS,
        },
    );
    put(
        "warning",
        Oklch {
            l: levels.warning,
            c: 0.14,
            h: HUE_WARNING,
        },
    );
    put(
        "info",
        Oklch {
            l: levels.info,
            c: 0.15,
            h: HUE_INFO,
        },
    );
    put(
        "typst-accent",
        Oklch {
            l: levels.typst,
            c: 0.13,
            h: HUE_TYPST,
        },
    );

    map
}

/// Official Dracula Dark surface & accent tokens (`#282A36` bg, `#F8F8F2` fg, `#BD93F9` accent).
fn build_dracula_dark() -> Map<String, Value> {
    let entries: [(&str, &str); 32] = [
        ("background", "#282A36"),
        ("foreground", "#F8F8F2"),
        ("card", "#2D2F3D"),
        ("card-foreground", "#F8F8F2"),
        ("popover", "#2E303E"),
        ("popover-foreground", "#F8F8F2"),
        ("primary", "#BD93F9"),
        ("primary-foreground", "#282A36"),
        ("secondary", "#343746"),
        ("secondary-foreground", "#F8F8F2"),
        ("muted", "#343746"),
        ("muted-foreground", "#ABB6DE"),
        ("accent", "#44475A"),
        ("accent-foreground", "#F8F8F2"),
        ("border", "#44475A"),
        ("input", "#6E7FB3"),
        ("ring", "#BD93F9"),
        ("sidebar", "#21222C"),
        ("sidebar-foreground", "#F8F8F2"),
        ("sidebar-accent", "#44475A"),
        ("sidebar-accent-foreground", "#F8F8F2"),
        ("sidebar-border", "#44475A"),
        ("sidebar-primary", "#BD93F9"),
        ("sidebar-primary-foreground", "#282A36"),
        ("sidebar-ring", "#BD93F9"),
        ("destructive", "#FF5555"),
        ("destructive-foreground", "#1E1F29"),
        ("tab-bar", "#1E1F29"),
        ("editor-bg", "#282A36"),
        ("success", "#50FA7B"),
        ("warning", "#FFB86C"),
        ("info", "#8BE9FD"),
    ];
    let mut map: Map<String, Value> = entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect();
    map.insert(
        "typst-accent".to_owned(),
        Value::String("#FF79C6".to_owned()),
    );
    map
}

/// Official Material Theme Darker (ChatGPT Desktop Material) surface & accent tokens
/// (`#212121` bg, `#EEFFFF` fg, `#80CBC4` teal accent, neutral charcoal surfaces).
fn build_material_dark() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#212121"),
        ("foreground", "#EEFFFF"),
        ("card", "#262626"),
        ("card-foreground", "#EEFFFF"),
        ("popover", "#292929"),
        ("popover-foreground", "#EEFFFF"),
        ("primary", "#80CBC4"),
        ("primary-foreground", "#212121"),
        ("secondary", "#2B2B2B"),
        ("secondary-foreground", "#EEFFFF"),
        ("muted", "#2A2A2A"),
        ("muted-foreground", "#9E9E9E"),
        ("accent", "#323232"),
        ("accent-foreground", "#EEFFFF"),
        ("border", "#303030"),
        ("input", "#737373"),
        ("ring", "#80CBC4"),
        ("sidebar", "#1A1A1A"),
        ("sidebar-foreground", "#EEFFFF"),
        ("sidebar-accent", "#323232"),
        ("sidebar-accent-foreground", "#EEFFFF"),
        ("sidebar-border", "#2E2E2E"),
        ("sidebar-primary", "#80CBC4"),
        ("sidebar-primary-foreground", "#212121"),
        ("sidebar-ring", "#80CBC4"),
        ("destructive", "#FF5370"),
        ("destructive-foreground", "#1A1A1A"),
        ("tab-bar", "#181818"),
        ("editor-bg", "#212121"),
        ("success", "#C3E88D"),
        ("warning", "#FFCB6B"),
        ("info", "#82AAFF"),
        ("typst-accent", "#C792EA"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Official Material Theme Lighter counterpart (`#FAFAFA` bg, `#263238` fg, `#00796B` teal accent).
fn build_material_light() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#FAFAFA"),
        ("foreground", "#263238"),
        ("card", "#FFFFFF"),
        ("card-foreground", "#263238"),
        ("popover", "#FFFFFF"),
        ("popover-foreground", "#263238"),
        ("primary", "#00796B"),
        ("primary-foreground", "#FFFFFF"),
        ("secondary", "#EEEEEE"),
        ("secondary-foreground", "#263238"),
        ("muted", "#EEEEEE"),
        ("muted-foreground", "#546E7A"),
        ("accent", "#E0F2F1"),
        ("accent-foreground", "#263238"),
        ("border", "#E0E0E0"),
        ("input", "#78909C"),
        ("ring", "#00796B"),
        ("sidebar", "#F3F3F3"),
        ("sidebar-foreground", "#263238"),
        ("sidebar-accent", "#E0F2F1"),
        ("sidebar-accent-foreground", "#263238"),
        ("sidebar-border", "#E0E0E0"),
        ("sidebar-primary", "#00796B"),
        ("sidebar-primary-foreground", "#FFFFFF"),
        ("sidebar-ring", "#00796B"),
        ("destructive", "#D32F2F"),
        ("destructive-foreground", "#FFFFFF"),
        ("tab-bar", "#ECECEC"),
        ("editor-bg", "#FAFAFA"),
        ("success", "#2E7D32"),
        ("warning", "#E65100"),
        ("info", "#1565C0"),
        ("typst-accent", "#651FFF"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Official Tokyo Night Dark surface & accent tokens (`#1A1B26` bg, `#16161E` sidebar,
/// `#C0CAF5` fg, `#7AA2F7` blue primary accent, `#BB9AF7` magenta secondary accent).
fn build_tokyo_night_dark() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#1A1B26"),
        ("foreground", "#C0CAF5"),
        ("card", "#1F2335"),
        ("card-foreground", "#C0CAF5"),
        ("popover", "#24283B"),
        ("popover-foreground", "#C0CAF5"),
        ("primary", "#7AA2F7"),
        ("primary-foreground", "#1A1B26"),
        ("secondary", "#24283B"),
        ("secondary-foreground", "#C0CAF5"),
        ("muted", "#24283B"),
        ("muted-foreground", "#9AA5CE"),
        ("accent", "#292E42"),
        ("accent-foreground", "#C0CAF5"),
        ("border", "#292E42"),
        ("input", "#626C99"),
        ("ring", "#7AA2F7"),
        ("sidebar", "#16161E"),
        ("sidebar-foreground", "#C0CAF5"),
        ("sidebar-accent", "#292E42"),
        ("sidebar-accent-foreground", "#C0CAF5"),
        ("sidebar-border", "#292E42"),
        ("sidebar-primary", "#7AA2F7"),
        ("sidebar-primary-foreground", "#1A1B26"),
        ("sidebar-ring", "#7AA2F7"),
        ("destructive", "#F7768E"),
        ("destructive-foreground", "#16161E"),
        ("tab-bar", "#16161E"),
        ("editor-bg", "#1A1B26"),
        ("success", "#9ECE6A"),
        ("warning", "#E0AF68"),
        ("info", "#7DCFFF"),
        ("typst-accent", "#BB9AF7"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Official Tokyo Night Day light counterpart (`#E1E2E7` bg, `#D5D6DB` sidebar, `#343B58` fg,
/// `#3760BF` primary accent).
fn build_tokyo_night_light() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#E1E2E7"),
        ("foreground", "#343B58"),
        ("card", "#E9E9ED"),
        ("card-foreground", "#343B58"),
        ("popover", "#EDEEF2"),
        ("popover-foreground", "#343B58"),
        ("primary", "#3760BF"),
        ("primary-foreground", "#FFFFFF"),
        ("secondary", "#D5D6DB"),
        ("secondary-foreground", "#343B58"),
        ("muted", "#D5D6DB"),
        ("muted-foreground", "#4E5266"),
        ("accent", "#C4C8DA"),
        ("accent-foreground", "#343B58"),
        ("border", "#C4C8DA"),
        ("input", "#6C7080"),
        ("ring", "#3760BF"),
        ("sidebar", "#D5D6DB"),
        ("sidebar-foreground", "#343B58"),
        ("sidebar-accent", "#C4C8DA"),
        ("sidebar-accent-foreground", "#343B58"),
        ("sidebar-border", "#C4C8DA"),
        ("sidebar-primary", "#3760BF"),
        ("sidebar-primary-foreground", "#FFFFFF"),
        ("sidebar-ring", "#3760BF"),
        ("destructive", "#C64343"),
        ("destructive-foreground", "#FFFFFF"),
        ("tab-bar", "#CFD1D8"),
        ("editor-bg", "#E1E2E7"),
        ("success", "#485E30"),
        ("warning", "#8C6C3E"),
        ("info", "#007197"),
        ("typst-accent", "#7847BD"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Official Catppuccin Mocha dark surface & accent tokens (`#1E1E2E` Base bg, `#181825` Mantle
/// sidebar, `#CDD6F4` Text fg, `#CBA6F7` Mauve primary accent).
fn build_catppuccin_dark() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#1E1E2E"),
        ("foreground", "#CDD6F4"),
        ("card", "#252536"),
        ("card-foreground", "#CDD6F4"),
        ("popover", "#313244"),
        ("popover-foreground", "#CDD6F4"),
        ("primary", "#CBA6F7"),
        ("primary-foreground", "#1E1E2E"),
        ("secondary", "#313244"),
        ("secondary-foreground", "#CDD6F4"),
        ("muted", "#313244"),
        ("muted-foreground", "#B2B8D2"),
        ("accent", "#45475A"),
        ("accent-foreground", "#CDD6F4"),
        ("border", "#45475A"),
        ("input", "#6E738D"),
        ("ring", "#CBA6F7"),
        ("sidebar", "#181825"),
        ("sidebar-foreground", "#CDD6F4"),
        ("sidebar-accent", "#313244"),
        ("sidebar-accent-foreground", "#CDD6F4"),
        ("sidebar-border", "#313244"),
        ("sidebar-primary", "#CBA6F7"),
        ("sidebar-primary-foreground", "#1E1E2E"),
        ("sidebar-ring", "#CBA6F7"),
        ("destructive", "#F38BA8"),
        ("destructive-foreground", "#181825"),
        ("tab-bar", "#11111B"),
        ("editor-bg", "#1E1E2E"),
        ("success", "#A6E3A1"),
        ("warning", "#F9E2AF"),
        ("info", "#89B4FA"),
        ("typst-accent", "#F5C2E7"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Official Catppuccin Latte light counterpart (`#EFF1F5` Base bg, `#E6E9EF` Mantle sidebar,
/// `#4C4F69` Text fg, `#8839EF` Mauve primary accent).
fn build_catppuccin_light() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#EFF1F5"),
        ("foreground", "#4C4F69"),
        ("card", "#F5F7FA"),
        ("card-foreground", "#4C4F69"),
        ("popover", "#FFFFFF"),
        ("popover-foreground", "#4C4F69"),
        ("primary", "#8839EF"),
        ("primary-foreground", "#FFFFFF"),
        ("secondary", "#E6E9EF"),
        ("secondary-foreground", "#4C4F69"),
        ("muted", "#E6E9EF"),
        ("muted-foreground", "#52556C"),
        ("accent", "#CCD0DA"),
        ("accent-foreground", "#4C4F69"),
        ("border", "#CCD0DA"),
        ("input", "#7C7F93"),
        ("ring", "#8839EF"),
        ("sidebar", "#E6E9EF"),
        ("sidebar-foreground", "#4C4F69"),
        ("sidebar-accent", "#CCD0DA"),
        ("sidebar-accent-foreground", "#4C4F69"),
        ("sidebar-border", "#CCD0DA"),
        ("sidebar-primary", "#8839EF"),
        ("sidebar-primary-foreground", "#FFFFFF"),
        ("sidebar-ring", "#8839EF"),
        ("destructive", "#D20F39"),
        ("destructive-foreground", "#FFFFFF"),
        ("tab-bar", "#DCE0E8"),
        ("editor-bg", "#EFF1F5"),
        ("success", "#2E7D20"),
        ("warning", "#9A5B06"),
        ("info", "#1E66F5"),
        ("typst-accent", "#179299"),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect()
}

/// Builds the shadcn-compatible `cssVars` JSON representation for `choice`.
#[must_use]
pub fn theme_json(choice: ThemeChoice) -> String {
    let family = family_by_id(choice.family_id);
    let (light_levels, dark_levels, high_contrast) = match choice.contrast {
        Contrast::Standard => (LIGHT, DARK, false),
        Contrast::High => (HIGH_CONTRAST_LIGHT, HIGH_CONTRAST_DARK, true),
    };
    let light_map = if !high_contrast {
        match family.id {
            "material" => build_material_light(),
            "tokyo-night" => build_tokyo_night_light(),
            "catppuccin" => build_catppuccin_light(),
            _ => build_side(family, light_levels, high_contrast),
        }
    } else {
        build_side(family, light_levels, high_contrast)
    };
    let dark_map = if !high_contrast {
        match family.id {
            "dracula" => build_dracula_dark(),
            "material" => build_material_dark(),
            "tokyo-night" => build_tokyo_night_dark(),
            "catppuccin" => build_catppuccin_dark(),
            _ => build_side(family, dark_levels, high_contrast),
        }
    } else {
        build_side(family, dark_levels, high_contrast)
    };
    let radius = choice.radius_px.clamp(0.0, 14.0);
    let doc = json!({
        "cssVars": {
            "theme": {
                "radius": format!("{radius:.1}px"),
                "high-contrast": if high_contrast { "1" } else { "0" },
                "font-sans": "Inter, \"Segoe UI Variable\", -apple-system, BlinkMacSystemFont, system-ui, sans-serif",
                "font-mono": DEFAULT_CODE_FONT_STACK
            },
            "light": Value::Object(light_map),
            "dark": Value::Object(dark_map),
        }
    });
    doc.to_string()
}

/// Returns `true` when the active theme tokens use the High-Contrast AAA ladder (`Contrast::High`).
#[must_use]
pub fn is_high_contrast() -> bool {
    nsh_base::theme()
        .number("high-contrast")
        .is_some_and(|v| v > 0.5)
}

/// Builds NSH [`Tokens`] for `choice`.
#[must_use]
pub fn tokens_for(choice: ThemeChoice) -> Tokens {
    let json = theme_json(choice);
    let (theme, _ignored) =
        Theme::from_json_lenient(&json).expect("generated Ecclesia OKLCH theme JSON must parse");
    theme.into_tokens()
}

/// Builds the global [`ScrollbarTheme`] with wide (`16 px`) tracks and a minimum `4 cm`
/// (`152 px` at 96 dpi) grab-friendly thumb across both the main editor and live preview.
#[must_use]
pub fn ecclesia_scrollbar_theme() -> ScrollbarTheme {
    let mut vertical = ScrollbarLook::default();
    vertical.class = Some(SharedString::from(
        "absolute inset-y-0 right-0 w-4 p-0.5 bg-sidebar/60 border-l border-border/50",
    ));
    vertical.thumb_class = Some(SharedString::from(
        "w-full rounded-full bg-foreground/35 hover:bg-foreground/55 active:bg-foreground/75",
    ));
    vertical.accessibility_label = Some(SharedString::from("Vertical scrollbar"));

    let mut horizontal = ScrollbarLook::default();
    horizontal.class = Some(SharedString::from(
        "absolute inset-x-0 bottom-0 h-4 p-0.5 bg-sidebar/60 border-t border-border/50",
    ));
    horizontal.thumb_class = Some(SharedString::from(
        "h-full rounded-full bg-foreground/35 hover:bg-foreground/55 active:bg-foreground/75",
    ));
    horizontal.accessibility_label = Some(SharedString::from("Horizontal scrollbar"));

    let mut sb = ScrollbarTheme::default();
    sb.mode = ScrollbarMode::Always;
    sb.min_thumb_length = px(SCROLLBAR_MIN_THUMB_PX);
    sb.vertical = Some(vertical);
    sb.horizontal = Some(horizontal);
    sb
}

/// Applies `choice` immediately across the live NSH reactive tree without restarting, and installs
/// Ecclesia's bounded-length (`16 px` wide, `152..=200 px` / `>= 4 cm` thumb) global scrollbar
/// across both the main editor and preview scroll viewports.
pub fn apply(choice: ThemeChoice) {
    crate::rail_icons::set_active_theme_family_id(choice.family_id);
    crate::rail_icons::set_active_dark_mode(matches!(choice.appearance, Appearance::Dark));
    set_tokens(tokens_for(choice));
    set_color_scheme(choice.appearance);
    install_global_scrollbar();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_side_passes_contrast(
        family: ThemeFamily,
        levels: Levels,
        high_contrast: bool,
        label: &str,
    ) {
        let min_text = if high_contrast { 7.0 } else { 4.5 };
        let surface_c = if high_contrast {
            0.0
        } else {
            (family.chroma * family.tint).min(0.018)
        };
        let accent_c = family.chroma * levels.primary_chroma;

        let min_control = if high_contrast { 4.5 } else { 3.0 };
        let pairs: [(&str, Oklch, Oklch, f64); 15] = [
            (
                "foreground/background",
                Oklch {
                    l: levels.foreground,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                Oklch {
                    l: levels.background,
                    c: surface_c,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "foreground/editor-bg",
                Oklch {
                    l: levels.foreground,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                Oklch {
                    l: levels.editor_bg,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "muted-foreground/background",
                Oklch {
                    l: levels.muted_foreground,
                    c: surface_c * 0.6,
                    h: family.hue,
                },
                Oklch {
                    l: levels.background,
                    c: surface_c,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "muted-foreground/accent",
                Oklch {
                    l: levels.muted_foreground,
                    c: surface_c * 0.6,
                    h: family.hue,
                },
                Oklch {
                    l: levels.accent,
                    c: surface_c * 1.5,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "muted-foreground/tab-bar",
                Oklch {
                    l: levels.muted_foreground,
                    c: surface_c * 0.6,
                    h: family.hue,
                },
                Oklch {
                    l: levels.tab_bar,
                    c: surface_c * 1.2,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "sidebar-foreground/sidebar",
                Oklch {
                    l: levels.sidebar_foreground,
                    c: surface_c * 0.4,
                    h: family.hue,
                },
                Oklch {
                    l: levels.sidebar,
                    c: surface_c * 1.1,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "primary-foreground/primary",
                Oklch {
                    l: levels.on_primary,
                    c: 0.0,
                    h: family.hue,
                },
                Oklch {
                    l: levels.primary,
                    c: accent_c,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "accent-foreground/accent",
                Oklch {
                    l: levels.on_accent,
                    c: 0.0,
                    h: family.hue,
                },
                Oklch {
                    l: levels.accent,
                    c: surface_c * 1.5,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "secondary-foreground/secondary",
                Oklch {
                    l: levels.on_secondary,
                    c: 0.0,
                    h: family.hue,
                },
                Oklch {
                    l: levels.secondary,
                    c: surface_c * 1.2,
                    h: family.hue,
                },
                min_text,
            ),
            (
                "destructive-fg/destructive",
                Oklch {
                    l: levels.on_semantic,
                    c: 0.0,
                    h: HUE_DESTRUCTIVE,
                },
                Oklch {
                    l: levels.destructive,
                    c: 0.18,
                    h: HUE_DESTRUCTIVE,
                },
                min_text,
            ),
            (
                "input/background",
                Oklch {
                    l: levels.input,
                    c: surface_c,
                    h: family.hue,
                },
                Oklch {
                    l: levels.background,
                    c: surface_c,
                    h: family.hue,
                },
                min_control,
            ),
            (
                "input/card",
                Oklch {
                    l: levels.input,
                    c: surface_c,
                    h: family.hue,
                },
                Oklch {
                    l: levels.card,
                    c: surface_c,
                    h: family.hue,
                },
                min_control,
            ),
            (
                "success/editor-bg",
                Oklch {
                    l: levels.success,
                    c: 0.14,
                    h: HUE_SUCCESS,
                },
                Oklch {
                    l: levels.editor_bg,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                min_control,
            ),
            (
                "warning/editor-bg",
                Oklch {
                    l: levels.warning,
                    c: 0.14,
                    h: HUE_WARNING,
                },
                Oklch {
                    l: levels.editor_bg,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                min_control,
            ),
            (
                "typst-accent/editor-bg",
                Oklch {
                    l: levels.typst,
                    c: 0.13,
                    h: HUE_TYPST,
                },
                Oklch {
                    l: levels.editor_bg,
                    c: surface_c * 0.5,
                    h: family.hue,
                },
                min_control,
            ),
        ];

        for (name, fg, bg, required) in pairs {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= required,
                "{} [{label}] pair `{name}` contrast {ratio:.2}:1 < required {required:.1}:1",
                family.id
            );
        }
    }

    #[test]
    fn every_theme_passes_contrast() {
        for family in FAMILIES {
            assert_side_passes_contrast(family, LIGHT, false, "light-standard");
            assert_side_passes_contrast(family, DARK, false, "dark-standard");
            assert_side_passes_contrast(family, HIGH_CONTRAST_LIGHT, true, "light-high");
            assert_side_passes_contrast(family, HIGH_CONTRAST_DARK, true, "dark-high");
        }

        // Also audit all 7 curated hex presets against WCAG AA text (4.5:1) and non-text UI (3.0:1).
        for (family_id, sides) in [
            ("dracula", &["dark"][..]),
            ("material", &["light", "dark"][..]),
            ("tokyo-night", &["light", "dark"][..]),
            ("catppuccin", &["light", "dark"][..]),
        ] {
            let raw = theme_json(ThemeChoice {
                family_id,
                contrast: Contrast::Standard,
                ..Default::default()
            });
            let parsed: Value = serde_json::from_str(&raw).expect("valid preset JSON");
            for &side in sides {
                assert_hex_variant_contrast(
                    &parsed["cssVars"][side],
                    &format!("{family_id} {side}"),
                );
            }
        }
    }

    #[test]
    fn every_theme_parses_into_nsh_tokens() {
        for family in FAMILIES {
            for contrast in [Contrast::Standard, Contrast::High] {
                let choice = ThemeChoice {
                    family_id: family.id,
                    contrast,
                    ..Default::default()
                };
                let json = theme_json(choice);
                let (parsed_theme, ignored) =
                    Theme::from_json_lenient(&json).expect("theme JSON should parse cleanly");
                assert!(
                    ignored.is_empty(),
                    "unexpected ignored keys in {}: {ignored:?}",
                    family.id
                );
                assert_eq!(
                    parsed_theme.font_mono.as_deref(),
                    Some(DEFAULT_CODE_FONT_STACK)
                );
            }
        }
    }

    #[test]
    fn dracula_and_material_presets_match_exact_specifications() {
        let dracula_json = theme_json(ThemeChoice {
            family_id: "dracula",
            ..Default::default()
        });
        let dracula: Value = serde_json::from_str(&dracula_json).expect("valid JSON");
        assert_eq!(dracula["cssVars"]["dark"]["background"], "#282A36");
        assert_eq!(dracula["cssVars"]["dark"]["foreground"], "#F8F8F2");
        assert_eq!(dracula["cssVars"]["dark"]["primary"], "#BD93F9");

        let material_json = theme_json(ThemeChoice {
            family_id: "material",
            ..Default::default()
        });
        let material: Value = serde_json::from_str(&material_json).expect("valid JSON");
        assert_eq!(material["cssVars"]["dark"]["background"], "#212121");
        assert_eq!(material["cssVars"]["dark"]["foreground"], "#EEFFFF");
        assert_eq!(material["cssVars"]["dark"]["primary"], "#80CBC4");
        assert_eq!(material["cssVars"]["dark"]["sidebar"], "#1A1A1A");
        assert_eq!(material["cssVars"]["light"]["background"], "#FAFAFA");
        assert_eq!(material["cssVars"]["light"]["foreground"], "#263238");
        assert_eq!(material["cssVars"]["light"]["primary"], "#00796B");
    }

    fn hex_relative_luminance(hex: &str) -> f64 {
        let hex = hex.strip_prefix('#').expect("hex color must start with #");
        assert_eq!(hex.len(), 6, "expected 6-digit hex color");
        let to_linear = |range: std::ops::Range<usize>| {
            let v = f64::from(u8::from_str_radix(&hex[range], 16).expect("valid hex byte")) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * to_linear(0..2) + 0.7152 * to_linear(2..4) + 0.0722 * to_linear(4..6)
    }

    fn hex_contrast_ratio(fg: &str, bg: &str) -> f64 {
        let la = hex_relative_luminance(fg);
        let lb = hex_relative_luminance(bg);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn assert_hex_variant_contrast(variant: &Value, label: &str) {
        let pairs = [
            ("foreground", "background", 4.5),
            ("foreground", "editor-bg", 4.5),
            ("muted-foreground", "background", 4.5),
            ("muted-foreground", "accent", 4.5),
            ("muted-foreground", "tab-bar", 4.5),
            ("sidebar-foreground", "sidebar", 4.5),
            ("primary-foreground", "primary", 4.5),
            ("accent-foreground", "accent", 4.5),
            ("secondary-foreground", "secondary", 4.5),
            ("destructive-foreground", "destructive", 4.5),
            ("input", "background", 3.0),
            ("input", "card", 3.0),
            ("success", "editor-bg", 3.0),
            ("warning", "editor-bg", 3.0),
            ("typst-accent", "editor-bg", 3.0),
        ];
        for (fg_key, bg_key, required) in pairs {
            let fg = variant[fg_key].as_str().expect("fg hex token");
            let bg = variant[bg_key].as_str().expect("bg hex token");
            let ratio = hex_contrast_ratio(fg, bg);
            assert!(
                ratio >= required,
                "{label} pair `{fg_key}/{bg_key}` ({fg} on {bg}) contrast {ratio:.2}:1 < {required:.1}:1"
            );
        }
    }

    #[test]
    fn tokyo_night_and_catppuccin_presets_match_exact_specifications() {
        let tokyo_family = family_by_id("tokyo-night");
        assert_eq!(tokyo_family.id, "tokyo-night");
        assert_eq!(tokyo_family.label, "Tokyo Night");

        let tokyo_json = theme_json(ThemeChoice {
            family_id: "tokyo-night",
            ..Default::default()
        });
        let tokyo: Value = serde_json::from_str(&tokyo_json).expect("valid JSON");
        assert_eq!(tokyo["cssVars"]["dark"]["background"], "#1A1B26");
        assert_eq!(tokyo["cssVars"]["dark"]["sidebar"], "#16161E");
        assert_eq!(tokyo["cssVars"]["dark"]["foreground"], "#C0CAF5");
        assert_eq!(tokyo["cssVars"]["dark"]["primary"], "#7AA2F7");
        assert_eq!(tokyo["cssVars"]["dark"]["typst-accent"], "#BB9AF7");
        assert_eq!(tokyo["cssVars"]["light"]["background"], "#E1E2E7");
        assert_eq!(tokyo["cssVars"]["light"]["sidebar"], "#D5D6DB");
        assert_eq!(tokyo["cssVars"]["light"]["primary"], "#3760BF");
        assert_eq!(tokyo["cssVars"]["light"]["foreground"], "#343B58");
        assert_hex_variant_contrast(&tokyo["cssVars"]["dark"], "tokyo-night dark");
        assert_hex_variant_contrast(&tokyo["cssVars"]["light"], "tokyo-night light");

        let cat_family = family_by_id("catppuccin");
        assert_eq!(cat_family.id, "catppuccin");
        assert_eq!(cat_family.label, "Catppuccin");

        let cat_json = theme_json(ThemeChoice {
            family_id: "catppuccin",
            ..Default::default()
        });
        let cat: Value = serde_json::from_str(&cat_json).expect("valid JSON");
        assert_eq!(cat["cssVars"]["dark"]["background"], "#1E1E2E");
        assert_eq!(cat["cssVars"]["dark"]["sidebar"], "#181825");
        assert_eq!(cat["cssVars"]["dark"]["foreground"], "#CDD6F4");
        assert_eq!(cat["cssVars"]["dark"]["primary"], "#CBA6F7");
        assert_eq!(cat["cssVars"]["light"]["background"], "#EFF1F5");
        assert_eq!(cat["cssVars"]["light"]["sidebar"], "#E6E9EF");
        assert_eq!(cat["cssVars"]["light"]["foreground"], "#4C4F69");
        assert_eq!(cat["cssVars"]["light"]["primary"], "#8839EF");
        assert_hex_variant_contrast(&cat["cssVars"]["dark"], "catppuccin dark");
        assert_hex_variant_contrast(&cat["cssVars"]["light"], "catppuccin light");
    }

    #[test]
    fn code_font_stack_prioritizes_selected_family_with_fallbacks() {
        assert_eq!(code_font_stack_for(""), DEFAULT_CODE_FONT_STACK);
        assert_eq!(
            code_font_stack_for("Maple Mono NF"),
            DEFAULT_CODE_FONT_STACK
        );
        let custom = code_font_stack_for("Victor Mono");
        assert!(custom.starts_with("\"Victor Mono\", \"Maple Mono NF\""));
    }
}
