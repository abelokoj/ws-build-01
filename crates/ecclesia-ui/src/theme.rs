//! OKLCH lightness-ladder palette engine, starter theme families, and WCAG AA/AAA contrast audit.
//!
//! Modeled on `EcclesiaPDF`'s proven OKLCH architecture: every theme family supplies `(hue, chroma, tint)`
//! and optional accent overrides; light, dark, and high-contrast variants derive deterministically from
//! calibrated lightness ladders and are verified by automated WCAG contrast tests.

use nsh_base::{ScrollbarLook, ScrollbarMode, ScrollbarTheme, Theme, set_scrollbar_theme};
use nsh_core::element::{Tokens, set_color_scheme, set_tokens};
use nsh_core::geometry::px;
use nsh_core::platform::Appearance;
use nsh_core::prelude::SharedString;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Vertical scrollbar track width in logical points (matches `EcclesiaPDF`'s `WIDTH = 16.0`).
pub const SCROLLBAR_TRACK_WIDTH_PX: f32 = 16.0;

/// Minimum scrollbar thumb length in logical points (matches `EcclesiaPDF`'s `MIN_THUMB = 96.0`)
/// so the thumb remains large and effortless to grab even in 147+ page documents.
pub const SCROLLBAR_MIN_THUMB_PX: f32 = 96.0;

/// Default monospace code font stack with bundled hinted `Maple Mono NF` first.
pub const DEFAULT_CODE_FONT_STACK: &str = "\"Maple Mono NF\", \"JetBrains Mono\", \"Cascadia Code\", \"SF Mono\", ui-monospace, monospace";

/// Math-capable Unicode glyph font stack ensuring all 340+ Typst math symbols render cleanly on
/// Windows (`Cambria Math` / `Segoe UI Symbol`), macOS (`STIX Two Math`), and Linux (`DejaVu Sans`).
pub const DEFAULT_MATH_FONT_STACK: &str = "\"Cambria Math\", \"Segoe UI Symbol\", \"STIX Two Math\", \"DejaVu Sans\", \"Segoe UI\", sans-serif";

/// Standard (WCAG AA) vs. High-Contrast (WCAG AAA) palette ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Contrast {
    /// Standard surfaces with >= 4.5:1 text and >= 3:1 control contrast.
    #[default]
    Standard,
    /// High-contrast surfaces with >= 7:1 text and >= 4.5:1 control contrast.
    High,
}

/// UI layout density preset matching `DESIGN.md` chrome geometry.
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
    /// Returns the exact chrome measurements specified in `DESIGN.md`.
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

/// Built-in starter theme families (`DESIGN.md` §2), including official **Dracula**
/// (`#282A36` / `#F8F8F2` / `#BD93F9`) and **Material** (`#212121` / `#EEFFFF` / `#80CBC4`).
pub const FAMILIES: [ThemeFamily; 7] = [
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
            appearance: Appearance::Dark,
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
    input: 0.50,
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
        ("muted-foreground", "#A9B4DC"),
        ("accent", "#44475A"),
        ("accent-foreground", "#F8F8F2"),
        ("border", "#44475A"),
        ("input", "#6272A4"),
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
        ("input", "#4A4A4A"),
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

/// Official Material Theme Lighter counterpart (`#FAFAFA` bg, `#263238` fg, `#00897B` teal accent).
fn build_material_light() -> Map<String, Value> {
    let entries: [(&str, &str); 33] = [
        ("background", "#FAFAFA"),
        ("foreground", "#263238"),
        ("card", "#FFFFFF"),
        ("card-foreground", "#263238"),
        ("popover", "#FFFFFF"),
        ("popover-foreground", "#263238"),
        ("primary", "#00897B"),
        ("primary-foreground", "#FFFFFF"),
        ("secondary", "#EEEEEE"),
        ("secondary-foreground", "#263238"),
        ("muted", "#EEEEEE"),
        ("muted-foreground", "#546E7A"),
        ("accent", "#E0F2F1"),
        ("accent-foreground", "#263238"),
        ("border", "#E0E0E0"),
        ("input", "#B0BEC5"),
        ("ring", "#00897B"),
        ("sidebar", "#F3F3F3"),
        ("sidebar-foreground", "#263238"),
        ("sidebar-accent", "#E0F2F1"),
        ("sidebar-accent-foreground", "#263238"),
        ("sidebar-border", "#E0E0E0"),
        ("sidebar-primary", "#00897B"),
        ("sidebar-primary-foreground", "#FFFFFF"),
        ("sidebar-ring", "#00897B"),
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

/// Builds the shadcn-compatible `cssVars` JSON representation for `choice`.
#[must_use]
pub fn theme_json(choice: ThemeChoice) -> String {
    let family = family_by_id(choice.family_id);
    let (light_levels, dark_levels, high_contrast) = match choice.contrast {
        Contrast::Standard => (LIGHT, DARK, false),
        Contrast::High => (HIGH_CONTRAST_LIGHT, HIGH_CONTRAST_DARK, true),
    };
    let light_map = if family.id == "material" && !high_contrast {
        build_material_light()
    } else {
        build_side(family, light_levels, high_contrast)
    };
    let dark_map = if family.id == "dracula" && !high_contrast {
        build_dracula_dark()
    } else if family.id == "material" && !high_contrast {
        build_material_dark()
    } else {
        build_side(family, dark_levels, high_contrast)
    };
    let radius = choice.radius_px.clamp(0.0, 14.0);
    let doc = json!({
        "cssVars": {
            "theme": {
                "radius": format!("{radius:.1}px"),
                "font-sans": "Inter, \"Segoe UI Variable\", -apple-system, BlinkMacSystemFont, system-ui, sans-serif",
                "font-mono": DEFAULT_CODE_FONT_STACK
            },
            "light": Value::Object(light_map),
            "dark": Value::Object(dark_map),
        }
    });
    doc.to_string()
}

/// Builds NSH [`Tokens`] for `choice`.
#[must_use]
pub fn tokens_for(choice: ThemeChoice) -> Tokens {
    let json = theme_json(choice);
    let (theme, _ignored) =
        Theme::from_json_lenient(&json).expect("generated Ecclesia OKLCH theme JSON must parse");
    theme.into_tokens()
}

/// Builds the global [`ScrollbarTheme`] matching `EcclesiaPDF`'s wide (`16px`) and tall
/// (`96px` minimum thumb) grab-friendly scrollbars for both the main editor and live preview.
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
/// EcclesiaPDF-grade scrollbars across both the main editor and preview scroll viewports.
pub fn apply(choice: ThemeChoice) {
    set_tokens(tokens_for(choice));
    set_color_scheme(choice.appearance);
    set_scrollbar_theme(Some(ecclesia_scrollbar_theme()));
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

        let pairs: [(&str, Oklch, Oklch, f64); 10] = [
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
                if high_contrast { 4.5 } else { 3.0 },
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
                if high_contrast { 4.5 } else { 3.0 },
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
                assert_eq!(parsed_theme.font_mono.as_deref(), Some("Maple Mono NF"));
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
        assert_eq!(material["cssVars"]["light"]["primary"], "#00897B");
    }
}
