#![forbid(unsafe_code)]
//! Three razor-sharp, vivid, high-clarity colorful vector SVG icon packs for Ecclesia Editor's
//! Left Activity Rail:
//!
//! 1. [`RailIconPack::StudioDuotone`] (`"studio_duotone"`, Default): **Design 1: Vivid Multi-Color Layered 3D**
//!    built from bold, rounded solid 3-tier tonal layers (vivid primary plate + deep saturated
//!    mid-slab + soft-tinted base layer separated by crisp gaps) topped with pure `#FFFFFF`
//!    high-contrast symbols, giving each panel its own unmistakable jewel hue.
//! 2. [`RailIconPack::PrecisionBlueprint`] (`"precision_blueprint"`): **Design 2: Electric Sapphire Layered 3D**
//!    applying the unified 3-tier Electric Azure (`#1686FF`), Deep Royal Cobalt (`#0C52DE`),
//!    Cool Periwinkle (`#829AC9`), and pure `#FFFFFF` layered 3D stack aesthetic across all 12
//!    rail icons for a cohesive pro-studio look.
//! 3. [`RailIconPack::SculptedGlyphs`] (`"sculpted_glyphs"`): **Design 3: Vivid Gradient Squircle Tiles**
//!    pairing rich two-stop vertical `<linearGradient>` rounded squircle tiles (`rx="5"`) with a
//!    single large, ultra-crisp `#FFFFFF` foreground glyph (macOS / iOS Settings badge style).
//!
//! Every icon across all three packs avoids thin wireframe clutter, uses solid geometric slabs
//! with pure `#FFFFFF` foreground marks for crisp contrast on both Dark (`#14151A`) and Light
//! (`#F5F7FA`) activity rails, and undergoes `84%` optical `viewBox` normalization.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};

/// Process-wide active theme family index (`0..crate::theme::FAMILIES.len()`), updated by
/// [`crate::theme::apply`] so theme-synced rail icons always reflect the active theme preset.
static ACTIVE_THEME_FAMILY_IDX: AtomicUsize = AtomicUsize::new(0);

/// Records the active [`crate::theme::ThemeFamily`] identifier for theme-synced rail icons.
pub fn set_active_theme_family_id(family_id: &str) {
    let idx = crate::theme::FAMILIES
        .iter()
        .position(|f| f.id == family_id)
        .unwrap_or(0);
    ACTIVE_THEME_FAMILY_IDX.store(idx, Ordering::Relaxed);
}

/// Returns the active [`crate::theme::FAMILIES`] index (`0..FAMILIES.len()`).
#[must_use]
pub fn active_theme_family_index() -> usize {
    ACTIVE_THEME_FAMILY_IDX.load(Ordering::Relaxed) % crate::theme::FAMILIES.len()
}

/// Target optical ink fill ratio for bold solid-layered rail icons.
const RAIL_OPTICAL_FILL_RATIO: f32 = 0.84;

/// Selectable colorful vector icon design pack for the Left Activity Rail (and top-left Home button).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RailIconPack {
    /// Design 1 (Default): 3-layer solid tonal 3D icons with a distinct vivid hue per panel + `#FFFFFF` glyphs.
    #[default]
    StudioDuotone,
    /// Design 2: Unified Electric Azure / Royal Cobalt / Periwinkle 3-layer 3D icons + `#FFFFFF` glyphs.
    PrecisionBlueprint,
    /// Design 3: Rich gradient rounded squircle tiles (`rx=5`) with bold `#FFFFFF` vector symbols.
    SculptedGlyphs,
}

impl RailIconPack {
    /// All 3 selectable left-rail icon designs in Settings & preview order.
    pub const ALL: [Self; 3] = [
        Self::StudioDuotone,
        Self::PrecisionBlueprint,
        Self::SculptedGlyphs,
    ];

    /// Total number of selectable rail icon packs.
    pub const COUNT: usize = 3;

    /// Dense 0-based index (`0..Self::COUNT`).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::StudioDuotone => 0,
            Self::PrecisionBlueprint => 1,
            Self::SculptedGlyphs => 2,
        }
    }

    /// Stable persisted identifier stored in `.ecclesia/settings.json` (`rail_icon_pack`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::StudioDuotone => "studio_duotone",
            Self::PrecisionBlueprint => "precision_blueprint",
            Self::SculptedGlyphs => "sculpted_glyphs",
        }
    }

    /// Parses a persisted pack identifier (accepting numbers `"1".."3"` and slug aliases).
    #[must_use]
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "01" | "studio_duotone" | "studio-duotone" | "duotone" | "multicolor_3d"
            | "default" => Some(Self::StudioDuotone),
            "2"
            | "02"
            | "precision_blueprint"
            | "precision-blueprint"
            | "blueprint"
            | "sapphire"
            | "sapphire_3d"
            | "line" => Some(Self::PrecisionBlueprint),
            "3" | "03" | "sculpted_glyphs" | "sculpted-glyphs" | "sculpted" | "tiles"
            | "gradient" | "solid" => Some(Self::SculptedGlyphs),
            _ => None,
        }
    }

    /// Human-readable title displayed in Settings -> Appearance.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::StudioDuotone => "Design 1: Vivid Multi-Color Layered 3D",
            Self::PrecisionBlueprint => "Design 2: Electric Sapphire Layered 3D",
            Self::SculptedGlyphs => "Design 3: Vivid Gradient Squircle Tiles",
        }
    }

    /// Concise description of the visual language of this pack.
    #[must_use]
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::StudioDuotone => {
                "Bold 3-tier stepped tonal slabs with distinct vivid panel colors & crisp white glyphs"
            }
            Self::PrecisionBlueprint => {
                "Unified Electric Azure, Royal Cobalt & Periwinkle 3-layer stack icons with crisp white marks"
            }
            Self::SculptedGlyphs => {
                "Rounded vivid gradient squircle badges with bold pure-white symbols (macOS / iOS style)"
            }
        }
    }
}

/// Logical activity slot on the Left Toolbar / Activity Rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailIcon {
    /// Start Page / Home Speed-Dial Dashboard (top-left of title bar above the rail).
    Home,
    /// 1. File Explorer & Project Tree.
    Explorer,
    /// 2. Workspaces & Multi-Window Colored Stacks.
    Workspaces,
    /// 3. Persistent Buffer Notes & Scratchpad.
    BufferNotes,
    /// 4. Search, Replace & Notepad++ Power Tools.
    Search,
    /// 5. Source Control, Git Graph & Multi-Forge.
    SourceControl,
    /// 6. Typst & Tinymist Live Studio.
    TypstStudio,
    /// 7. Document Outline, Headings & Prose Analytics.
    Outline,
    /// 8. LSP Diagnostics, Mason Toolchains & DAP Debugger.
    Diagnostics,
    /// 9. Saved Sessions, Command Chains & Security Vault.
    Sessions,
    /// 10. Integrated Console Terminal & Net Inspector.
    Terminal,
    /// Bottom Settings & Appearance launcher.
    Settings,
}

impl RailIcon {
    /// All 12 left-rail icons in top-to-bottom rail order.
    pub const ALL: [Self; 12] = [
        Self::Home,
        Self::Explorer,
        Self::Workspaces,
        Self::BufferNotes,
        Self::Search,
        Self::SourceControl,
        Self::TypstStudio,
        Self::Outline,
        Self::Diagnostics,
        Self::Sessions,
        Self::Terminal,
        Self::Settings,
    ];

    /// Total number of rail icon slots.
    pub const COUNT: usize = 12;

    /// Dense 0-based index (`0..Self::COUNT`).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Explorer => 1,
            Self::Workspaces => 2,
            Self::BufferNotes => 3,
            Self::Search => 4,
            Self::SourceControl => 5,
            Self::TypstStudio => 6,
            Self::Outline => 7,
            Self::Diagnostics => 8,
            Self::Sessions => 9,
            Self::Terminal => 10,
            Self::Settings => 11,
        }
    }

    /// Short human-readable label for previews and accessibility.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home / Start",
            Self::Explorer => "Explorer",
            Self::Workspaces => "Workspaces",
            Self::BufferNotes => "Buffer Notes",
            Self::Search => "Search in Files",
            Self::SourceControl => "Source Control",
            Self::TypstStudio => "Typst Studio",
            Self::Outline => "Outline & Prose",
            Self::Diagnostics => "LSP & Debugger",
            Self::Sessions => "Sessions & Chains",
            Self::Terminal => "Terminal & Net",
            Self::Settings => "Settings",
        }
    }

    /// Returns the raw inner multi-color SVG elements (`0 0 24 24` coordinate space) for `(pack, self)`.
    #[must_use]
    pub const fn svg_body(self, pack: RailIconPack) -> &'static str {
        match pack {
            RailIconPack::StudioDuotone => self.vivid_multicolor_3d_body(),
            RailIconPack::PrecisionBlueprint => self.sapphire_3d_body(),
            RailIconPack::SculptedGlyphs => self.gradient_tile_body(),
        }
    }

    /// Design 1: Vivid Multi-Color Layered 3D (3-tier tonal slabs + crisp `#FFFFFF` glyphs).
    const fn vivid_multicolor_3d_body(self) -> &'static str {
        match self {
            Self::Home => {
                r##"<rect x="5.2" y="19.2" width="13.6" height="2.4" rx="1.2" fill="#829AC9"/><path d="M4.8 10.2 12 4.3l7.2 5.9v7.4a1.8 1.8 0 0 1-1.8 1.8H6.6a1.8 1.8 0 0 1-1.8-1.8v-7.4Z" fill="#1686FF"/><path d="M2.8 10.8 11.1 3.9a1.4 1.4 0 0 1 1.8 0l8.3 6.9" stroke="#0C52DE" stroke-width="3" fill="none"/><path d="M10 19.4v-4.8a2 2 0 0 1 4 0v4.8Z" fill="#FFFFFF"/>"##
            }
            Self::Explorer => {
                r##"<path d="M2.8 6.2A2.2 2.2 0 0 1 5 4h3.9c.65 0 1.25.3 1.65.8L11.8 6.4H19a2.2 2.2 0 0 1 2.2 2.2v3.2H2.8V6.2Z" fill="#D97706"/><rect x="5.4" y="6.8" width="13.2" height="4.8" rx="1.2" fill="#E0F2FE"/><rect x="2.6" y="9.6" width="18.8" height="10.8" rx="2.5" fill="#FFA800"/><rect x="8.2" y="13.9" width="7.6" height="2.2" rx="1.1" fill="#FFFFFF"/>"##
            }
            Self::Workspaces => {
                r##"<path d="M3.8 17.7 11.1 21.8a1.9 1.9 0 0 0 1.8 0l7.3-4.1" stroke="#829AC9" stroke-width="2.9" fill="none"/><path d="M3.8 13.8 11.1 17.9a1.9 1.9 0 0 0 1.8 0l7.3-4.1" stroke="#0C52DE" stroke-width="2.9" fill="none"/><path d="M10.7 2.3a2.6 2.6 0 0 1 2.6 0l7.3 4.2a1.65 1.65 0 0 1 0 2.9l-7.3 4.2a2.6 2.6 0 0 1-2.6 0L3.4 9.4a1.65 1.65 0 0 1 0-2.9l7.3-4.2Z" fill="#1686FF"/><polyline points="9.3 6.75 7.2 7.95 9.3 9.15" stroke="#FFFFFF" stroke-width="1.8" fill="none"/><line x1="12.65" y1="6.15" x2="11.35" y2="9.75" stroke="#FFFFFF" stroke-width="1.8"/><polyline points="14.7 6.75 16.8 7.95 14.7 9.15" stroke="#FFFFFF" stroke-width="1.8" fill="none"/>"##
            }
            Self::BufferNotes => {
                r##"<rect x="6.4" y="2.4" width="13" height="16" rx="2.4" fill="#6EE7B7"/><rect x="4.9" y="3.9" width="13" height="16" rx="2.4" fill="#047857"/><rect x="3.4" y="5.4" width="13.4" height="16" rx="2.5" fill="#10B981"/><line x1="6.6" y1="10.2" x2="13.6" y2="10.2" stroke="#FFFFFF" stroke-width="2.1"/><line x1="6.6" y1="13.9" x2="12.2" y2="13.9" stroke="#FFFFFF" stroke-width="2.1"/><line x1="6.6" y1="17.6" x2="9.8" y2="17.6" stroke="#FFFFFF" stroke-width="2.1"/><path d="m14.8 18.2 4.6-4.6a1.55 1.55 0 0 1 2.2 2.2l-4.6 4.6-2.8.6.6-2.8Z" fill="#FFA800"/>"##
            }
            Self::Search => {
                r##"<line x1="15.4" y1="15.4" x2="20.6" y2="20.6" stroke="#0C52DE" stroke-width="3.8"/><circle cx="10.6" cy="10.6" r="7.8" fill="#0EA5E9"/><circle cx="10.6" cy="10.6" r="4.9" fill="#0369A1"/><path d="M8.1 8.8A3.3 3.3 0 0 1 12.5 7.8" stroke="#FFFFFF" stroke-width="2.1" fill="none"/>"##
            }
            Self::SourceControl => {
                r##"<path d="M17.4 8.2v2.5a4 4 0 0 1-4 4H7.2" stroke="#7C3AED" stroke-width="3.1" fill="none"/><line x1="6.8" y1="6.2" x2="6.8" y2="18.2" stroke="#FF6B1A" stroke-width="3.2"/><circle cx="6.8" cy="5.8" r="3.4" fill="#FF6B1A"/><circle cx="6.8" cy="5.8" r="1.45" fill="#FFFFFF"/><circle cx="6.8" cy="18.4" r="3.4" fill="#EA580C"/><circle cx="6.8" cy="18.4" r="1.45" fill="#FFFFFF"/><circle cx="17.4" cy="7.2" r="3.4" fill="#8B5CF6"/><circle cx="17.4" cy="7.2" r="1.45" fill="#FFFFFF"/>"##
            }
            Self::TypstStudio => {
                r##"<path d="M3.2 19.3c3.6-.3 6.4.1 8.8 1.4 2.4-1.3 5.2-1.7 8.8-1.4" stroke="#5EEAD4" stroke-width="2.4" fill="none"/><path d="M3.4 4.2c3.6-.3 6.5.2 8.6 1.6v13.2c-2.1-1.3-5-1.8-8.6-1.5a1.2 1.2 0 0 1-1.2-1.2V5.4a1.2 1.2 0 0 1 1.2-1.2Z" fill="#0F766E"/><path d="M20.6 4.2c-3.6-.3-6.5.2-8.6 1.6v13.2c2.1-1.3 5-1.8 8.6-1.5a1.2 1.2 0 0 0 1.2-1.2V5.4a1.2 1.2 0 0 0-1.2-1.2Z" fill="#14B8A6"/><line x1="5.2" y1="8.6" x2="9.4" y2="8.6" stroke="#FFFFFF" stroke-width="1.95"/><line x1="5.2" y1="12.1" x2="9.4" y2="12.1" stroke="#FFFFFF" stroke-width="1.95"/><line x1="5.2" y1="15.6" x2="7.8" y2="15.6" stroke="#FFFFFF" stroke-width="1.95"/><polyline points="19 8.2 15 8.2 17.4 11.6 15 15 19 15" stroke="#FFFFFF" stroke-width="1.95" fill="none"/>"##
            }
            Self::Outline => {
                r##"<rect x="2.6" y="3.2" width="18.8" height="5" rx="2.1" fill="#8B5CF6"/><circle cx="5.7" cy="5.7" r="1.25" fill="#FFFFFF"/><line x1="8.8" y1="5.7" x2="18.4" y2="5.7" stroke="#FFFFFF" stroke-width="2"/><rect x="6.2" y="9.9" width="15.2" height="4.8" rx="2" fill="#6D28D9"/><line x1="9.4" y1="12.3" x2="18.4" y2="12.3" stroke="#FFFFFF" stroke-width="2"/><rect x="9.8" y="16.4" width="11.6" height="4.6" rx="2" fill="#A78BFA"/><line x1="12.8" y1="18.7" x2="18.4" y2="18.7" stroke="#FFFFFF" stroke-width="2"/>"##
            }
            Self::Diagnostics => {
                r##"<line x1="3" y1="10.6" x2="21" y2="10.6" stroke="#9F1239" stroke-width="2.5"/><line x1="2.6" y1="14.6" x2="21.4" y2="14.6" stroke="#9F1239" stroke-width="2.5"/><line x1="4.2" y1="18.6" x2="19.8" y2="18.6" stroke="#9F1239" stroke-width="2.4"/><line x1="7.4" y1="3.8" x2="9.6" y2="6" stroke="#FB7185" stroke-width="2.2"/><line x1="16.6" y1="3.8" x2="14.4" y2="6" stroke="#FB7185" stroke-width="2.2"/><path d="M8.8 8a3.2 3.2 0 0 1 6.4 0v1.4H8.8V8Z" fill="#BE123C"/><rect x="6.5" y="8" width="11" height="12.8" rx="5.5" fill="#F43F5E"/><line x1="8.9" y1="11.6" x2="15.1" y2="11.6" stroke="#FFFFFF" stroke-width="2"/><line x1="12" y1="11.6" x2="12" y2="18" stroke="#FFFFFF" stroke-width="2"/>"##
            }
            Self::Sessions => {
                r##"<rect x="6.2" y="17" width="11.6" height="4.4" rx="2" fill="#93C5FD"/><rect x="4.8" y="14.5" width="14.4" height="4.6" rx="2.2" fill="#3730A3"/><rect x="3.2" y="2.8" width="17.6" height="14.6" rx="3.4" fill="#6366F1"/><path d="M13.3 4.9 8.6 10.6h3.2l-1 4.4 4.7-5.6h-3.2l1-4.5Z" fill="#FFFFFF"/>"##
            }
            Self::Terminal => {
                r##"<rect x="5.4" y="18.4" width="13.2" height="2.8" rx="1.4" fill="#829AC9"/><rect x="2.6" y="3.4" width="18.8" height="15.4" rx="2.8" fill="#1686FF"/><path d="M2.6 6.2A2.8 2.8 0 0 1 5.4 3.4h13.2a2.8 2.8 0 0 1 2.8 2.8V8H2.6V6.2Z" fill="#0C52DE"/><polyline points="6.8 11 10.1 13.6 6.8 16.2" stroke="#FFFFFF" stroke-width="2.25" fill="none"/><line x1="12" y1="16.2" x2="16.8" y2="16.2" stroke="#FFFFFF" stroke-width="2.25"/>"##
            }
            Self::Settings => {
                r##"<rect x="2.8" y="4.2" width="18.4" height="4" rx="2" fill="#1686FF"/><circle cx="8.4" cy="6.2" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/><rect x="2.8" y="10" width="18.4" height="4" rx="2" fill="#0C52DE"/><circle cx="15.6" cy="12" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/><rect x="2.8" y="15.8" width="18.4" height="4" rx="2" fill="#7D96C7"/><circle cx="10.4" cy="17.8" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/>"##
            }
        }
    }

    /// Design 2: Unified Electric Sapphire Layered 3D (`#1686FF` / `#0C52DE` / `#829AC9` / `#FFFFFF`).
    const fn sapphire_3d_body(self) -> &'static str {
        match self {
            Self::Home => {
                r##"<rect x="5.2" y="19.2" width="13.6" height="2.4" rx="1.2" fill="#829AC9"/><path d="M4.8 10.2 12 4.3l7.2 5.9v7.4a1.8 1.8 0 0 1-1.8 1.8H6.6a1.8 1.8 0 0 1-1.8-1.8v-7.4Z" fill="#1686FF"/><path d="M2.8 10.8 11.1 3.9a1.4 1.4 0 0 1 1.8 0l8.3 6.9" stroke="#0C52DE" stroke-width="3" fill="none"/><path d="M10 19.4v-4.8a2 2 0 0 1 4 0v4.8Z" fill="#FFFFFF"/>"##
            }
            Self::Explorer => {
                r##"<path d="M2.8 6.2A2.2 2.2 0 0 1 5 4h3.9c.65 0 1.25.3 1.65.8L11.8 6.4H19a2.2 2.2 0 0 1 2.2 2.2v3.2H2.8V6.2Z" fill="#0C52DE"/><rect x="5.4" y="6.8" width="13.2" height="4.8" rx="1.2" fill="#829AC9"/><rect x="2.6" y="9.6" width="18.8" height="10.8" rx="2.5" fill="#1686FF"/><rect x="8.2" y="13.9" width="7.6" height="2.2" rx="1.1" fill="#FFFFFF"/>"##
            }
            Self::Workspaces => {
                r##"<path d="M3.8 17.7 11.1 21.8a1.9 1.9 0 0 0 1.8 0l7.3-4.1" stroke="#829AC9" stroke-width="2.9" fill="none"/><path d="M3.8 13.8 11.1 17.9a1.9 1.9 0 0 0 1.8 0l7.3-4.1" stroke="#0C52DE" stroke-width="2.9" fill="none"/><path d="M10.7 2.3a2.6 2.6 0 0 1 2.6 0l7.3 4.2a1.65 1.65 0 0 1 0 2.9l-7.3 4.2a2.6 2.6 0 0 1-2.6 0L3.4 9.4a1.65 1.65 0 0 1 0-2.9l7.3-4.2Z" fill="#1686FF"/><polyline points="9.3 6.75 7.2 7.95 9.3 9.15" stroke="#FFFFFF" stroke-width="1.8" fill="none"/><line x1="12.65" y1="6.15" x2="11.35" y2="9.75" stroke="#FFFFFF" stroke-width="1.8"/><polyline points="14.7 6.75 16.8 7.95 14.7 9.15" stroke="#FFFFFF" stroke-width="1.8" fill="none"/>"##
            }
            Self::BufferNotes => {
                r##"<rect x="6.4" y="2.4" width="13" height="16" rx="2.4" fill="#829AC9"/><rect x="4.9" y="3.9" width="13" height="16" rx="2.4" fill="#0C52DE"/><rect x="3.4" y="5.4" width="13.6" height="16" rx="2.5" fill="#1686FF"/><line x1="6.6" y1="10.2" x2="13.8" y2="10.2" stroke="#FFFFFF" stroke-width="2.1"/><line x1="6.6" y1="13.9" x2="12.4" y2="13.9" stroke="#FFFFFF" stroke-width="2.1"/><line x1="6.6" y1="17.6" x2="10" y2="17.6" stroke="#FFFFFF" stroke-width="2.1"/>"##
            }
            Self::Search => {
                r##"<line x1="15.4" y1="15.4" x2="20.6" y2="20.6" stroke="#829AC9" stroke-width="3.8"/><circle cx="10.6" cy="10.6" r="7.8" fill="#1686FF"/><circle cx="10.6" cy="10.6" r="4.9" fill="#0C52DE"/><path d="M8.1 8.8A3.3 3.3 0 0 1 12.5 7.8" stroke="#FFFFFF" stroke-width="2.1" fill="none"/>"##
            }
            Self::SourceControl => {
                r##"<path d="M17.4 8.2v2.5a4 4 0 0 1-4 4H7.2" stroke="#829AC9" stroke-width="3.1" fill="none"/><line x1="6.8" y1="6.2" x2="6.8" y2="18.2" stroke="#0C52DE" stroke-width="3.2"/><circle cx="6.8" cy="5.8" r="3.4" fill="#1686FF"/><circle cx="6.8" cy="5.8" r="1.45" fill="#FFFFFF"/><circle cx="6.8" cy="18.4" r="3.4" fill="#0C52DE"/><circle cx="6.8" cy="18.4" r="1.45" fill="#FFFFFF"/><circle cx="17.4" cy="7.2" r="3.4" fill="#1686FF"/><circle cx="17.4" cy="7.2" r="1.45" fill="#FFFFFF"/>"##
            }
            Self::TypstStudio => {
                r##"<path d="M3.2 19.3c3.6-.3 6.4.1 8.8 1.4 2.4-1.3 5.2-1.7 8.8-1.4" stroke="#829AC9" stroke-width="2.4" fill="none"/><path d="M3.4 4.2c3.6-.3 6.5.2 8.6 1.6v13.2c-2.1-1.3-5-1.8-8.6-1.5a1.2 1.2 0 0 1-1.2-1.2V5.4a1.2 1.2 0 0 1 1.2-1.2Z" fill="#0C52DE"/><path d="M20.6 4.2c-3.6-.3-6.5.2-8.6 1.6v13.2c2.1-1.3 5-1.8 8.6-1.5a1.2 1.2 0 0 0 1.2-1.2V5.4a1.2 1.2 0 0 0-1.2-1.2Z" fill="#1686FF"/><line x1="5.2" y1="8.6" x2="9.4" y2="8.6" stroke="#FFFFFF" stroke-width="1.95"/><line x1="5.2" y1="12.1" x2="9.4" y2="12.1" stroke="#FFFFFF" stroke-width="1.95"/><line x1="5.2" y1="15.6" x2="7.8" y2="15.6" stroke="#FFFFFF" stroke-width="1.95"/><polyline points="19 8.2 15 8.2 17.4 11.6 15 15 19 15" stroke="#FFFFFF" stroke-width="1.95" fill="none"/>"##
            }
            Self::Outline => {
                r##"<rect x="2.6" y="3.2" width="18.8" height="5" rx="2.1" fill="#1686FF"/><circle cx="5.7" cy="5.7" r="1.25" fill="#FFFFFF"/><line x1="8.8" y1="5.7" x2="18.4" y2="5.7" stroke="#FFFFFF" stroke-width="2"/><rect x="6.2" y="9.9" width="15.2" height="4.8" rx="2" fill="#0C52DE"/><line x1="9.4" y1="12.3" x2="18.4" y2="12.3" stroke="#FFFFFF" stroke-width="2"/><rect x="9.8" y="16.4" width="11.6" height="4.6" rx="2" fill="#829AC9"/><line x1="12.8" y1="18.7" x2="18.4" y2="18.7" stroke="#FFFFFF" stroke-width="2"/>"##
            }
            Self::Diagnostics => {
                r##"<line x1="3" y1="10.6" x2="21" y2="10.6" stroke="#829AC9" stroke-width="2.5"/><line x1="2.6" y1="14.6" x2="21.4" y2="14.6" stroke="#829AC9" stroke-width="2.5"/><line x1="4.2" y1="18.6" x2="19.8" y2="18.6" stroke="#829AC9" stroke-width="2.4"/><line x1="7.4" y1="3.8" x2="9.6" y2="6" stroke="#829AC9" stroke-width="2.2"/><line x1="16.6" y1="3.8" x2="14.4" y2="6" stroke="#829AC9" stroke-width="2.2"/><path d="M8.8 8a3.2 3.2 0 0 1 6.4 0v1.4H8.8V8Z" fill="#0C52DE"/><rect x="6.5" y="8" width="11" height="12.8" rx="5.5" fill="#1686FF"/><line x1="8.9" y1="11.6" x2="15.1" y2="11.6" stroke="#FFFFFF" stroke-width="2"/><line x1="12" y1="11.6" x2="12" y2="18" stroke="#FFFFFF" stroke-width="2"/>"##
            }
            Self::Sessions => {
                r##"<rect x="6.2" y="17" width="11.6" height="4.4" rx="2" fill="#829AC9"/><rect x="4.8" y="14.5" width="14.4" height="4.6" rx="2.2" fill="#0C52DE"/><rect x="3.2" y="2.8" width="17.6" height="14.6" rx="3.4" fill="#1686FF"/><path d="M13.3 4.9 8.6 10.6h3.2l-1 4.4 4.7-5.6h-3.2l1-4.5Z" fill="#FFFFFF"/>"##
            }
            Self::Terminal => {
                r##"<rect x="5.4" y="18.4" width="13.2" height="2.8" rx="1.4" fill="#829AC9"/><rect x="2.6" y="3.4" width="18.8" height="15.4" rx="2.8" fill="#1686FF"/><path d="M2.6 6.2A2.8 2.8 0 0 1 5.4 3.4h13.2a2.8 2.8 0 0 1 2.8 2.8V8H2.6V6.2Z" fill="#0C52DE"/><polyline points="6.8 11 10.1 13.6 6.8 16.2" stroke="#FFFFFF" stroke-width="2.25" fill="none"/><line x1="12" y1="16.2" x2="16.8" y2="16.2" stroke="#FFFFFF" stroke-width="2.25"/>"##
            }
            Self::Settings => {
                r##"<rect x="2.8" y="4.2" width="18.4" height="4" rx="2" fill="#1686FF"/><circle cx="8.4" cy="6.2" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/><rect x="2.8" y="10" width="18.4" height="4" rx="2" fill="#0C52DE"/><circle cx="15.6" cy="12" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/><rect x="2.8" y="15.8" width="18.4" height="4" rx="2" fill="#829AC9"/><circle cx="10.4" cy="17.8" r="2.7" fill="#FFFFFF" stroke="#0C52DE" stroke-width="1.7"/>"##
            }
        }
    }

    /// Design 3: Vivid Gradient Squircle App Tiles (`rx="5"` + bold pure `#FFFFFF` vector glyphs).
    const fn gradient_tile_body(self) -> &'static str {
        match self {
            Self::Home => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#38BDF8"/><stop offset="100%" stop-color="#1D4ED8"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><path d="M12 6.2 6.2 11v6.2a1.2 1.2 0 0 0 1.2 1.2h2.8v-4a1.8 1.8 0 0 1 3.6 0v4h2.8a1.2 1.2 0 0 0 1.2-1.2V11L12 6.2Z" fill="#FFFFFF"/>"##
            }
            Self::Explorer => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FBBF24"/><stop offset="100%" stop-color="#EA580C"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><path d="M6.2 8.2A1.4 1.4 0 0 1 7.6 6.8h2.6l1.3 1.4h4.9a1.4 1.4 0 0 1 1.4 1.4v6.2a1.4 1.4 0 0 1-1.4 1.4H7.6a1.4 1.4 0 0 1-1.4-1.4V8.2Z" fill="#FFFFFF"/>"##
            }
            Self::Workspaces => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#2294FF"/><stop offset="100%" stop-color="#0C52DE"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><path d="m12 6.2 5.8 3.2L12 12.6 6.2 9.4 12 6.2Z" fill="#FFFFFF"/><path d="m6.5 12.8 5.5 3 5.5-3" stroke="#FFFFFF" stroke-width="1.95" fill="none"/><path d="m6.5 15.8 5.5 3 5.5-3" stroke="#BFDBFE" stroke-width="1.95" fill="none"/>"##
            }
            Self::BufferNotes => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#34D399"/><stop offset="100%" stop-color="#059669"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><line x1="7.2" y1="8.6" x2="16.8" y2="8.6" stroke="#FFFFFF" stroke-width="2.2"/><line x1="7.2" y1="12.2" x2="14.8" y2="12.2" stroke="#FFFFFF" stroke-width="2.2"/><line x1="7.2" y1="15.8" x2="11.8" y2="15.8" stroke="#FFFFFF" stroke-width="2.2"/>"##
            }
            Self::Search => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#22D3EE"/><stop offset="100%" stop-color="#0284C7"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><circle cx="11" cy="11" r="4.3" stroke="#FFFFFF" stroke-width="2.3" fill="none"/><line x1="14.2" y1="14.2" x2="17.4" y2="17.4" stroke="#FFFFFF" stroke-width="2.5"/>"##
            }
            Self::SourceControl => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FB923C"/><stop offset="100%" stop-color="#DC2626"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><line x1="8.6" y1="8" x2="8.6" y2="16" stroke="#FFFFFF" stroke-width="2.2"/><path d="M15.4 9.5v1.6a2.8 2.8 0 0 1-2.8 2.8H8.8" stroke="#FFFFFF" stroke-width="2.2" fill="none"/><circle cx="8.6" cy="7.6" r="2" fill="#FFFFFF"/><circle cx="8.6" cy="16.4" r="2" fill="#FFFFFF"/><circle cx="15.4" cy="8.4" r="2" fill="#FFFFFF"/>"##
            }
            Self::TypstStudio => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#2DD4BF"/><stop offset="100%" stop-color="#0F766E"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><polyline points="16.2 7.6 8.2 7.6 12.6 12 8.2 16.4 16.2 16.4" stroke="#FFFFFF" stroke-width="2.3" fill="none"/>"##
            }
            Self::Outline => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#A78BFA"/><stop offset="100%" stop-color="#6D28D9"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><rect x="6.4" y="7" width="11.2" height="2.4" rx="1.2" fill="#FFFFFF"/><rect x="8.8" y="10.8" width="8.8" height="2.4" rx="1.2" fill="#FFFFFF"/><rect x="11" y="14.6" width="6.6" height="2.4" rx="1.2" fill="#E9D5FF"/>"##
            }
            Self::Diagnostics => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FB7185"/><stop offset="100%" stop-color="#BE123C"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><polyline points="6.2 12.2 9.2 12.2 10.8 8.2 13.2 15.8 14.8 12.2 17.8 12.2" stroke="#FFFFFF" stroke-width="2.2" fill="none"/>"##
            }
            Self::Sessions => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#818CF8"/><stop offset="100%" stop-color="#4338CA"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><path d="M13.4 5.8 8.2 12.4h3.5l-1.1 5.8 5.2-6.6h-3.5l1.1-5.8Z" fill="#FFFFFF"/>"##
            }
            Self::Terminal => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#3B82F6"/><stop offset="100%" stop-color="#1E3A8A"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><polyline points="7.4 9.2 11 12 7.4 14.8" stroke="#FFFFFF" stroke-width="2.3" fill="none"/><line x1="12.6" y1="15" x2="16.8" y2="15" stroke="#67E8F9" stroke-width="2.3"/>"##
            }
            Self::Settings => {
                r##"<defs><linearGradient id="gt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#38BDF8"/><stop offset="100%" stop-color="#0369A1"/></linearGradient></defs><rect x="2.4" y="2.4" width="19.2" height="19.2" rx="5.2" fill="url(#gt)"/><line x1="6.8" y1="8.6" x2="17.2" y2="8.6" stroke="#BAE6FD" stroke-width="2"/><circle cx="10" cy="8.6" r="1.9" fill="#FFFFFF"/><line x1="6.8" y1="12.2" x2="17.2" y2="12.2" stroke="#BAE6FD" stroke-width="2"/><circle cx="14.4" cy="12.2" r="1.9" fill="#FFFFFF"/><line x1="6.8" y1="15.8" x2="17.2" y2="15.8" stroke="#BAE6FD" stroke-width="2"/><circle cx="10.8" cy="15.8" r="1.9" fill="#FFFFFF"/>"##
            }
        }
    }

    /// Computes and caches the optically normalized square `viewBox` (`84%` ink fill) for `(pack, self)`.
    #[must_use]
    pub fn normalized_view_box(self, pack: RailIconPack) -> (f32, f32, f32, f32) {
        const TOTAL: usize = RailIconPack::COUNT * RailIcon::COUNT;
        static CACHE: [OnceLock<(f32, f32, f32, f32)>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let slot = pack.index() * Self::COUNT + self.index();
        *CACHE[slot].get_or_init(|| {
            let raw_svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
                self.svg_body(pack)
            );
            let Ok(raster) = nsh_core::svg::rasterize(raw_svg.as_bytes(), 64) else {
                return (0.0, 0.0, 24.0, 24.0);
            };
            let w = raster.width as usize;
            let h = raster.height as usize;
            if w == 0 || h == 0 {
                return (0.0, 0.0, 24.0, 24.0);
            }
            let mut min_x = w;
            let mut min_y = h;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            let mut any = false;
            for y in 0..h {
                for x in 0..w {
                    let alpha = raster.pixels[(y * w + x) * 4 + 3];
                    if alpha > 16 {
                        any = true;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if !any {
                return (0.0, 0.0, 24.0, 24.0);
            }
            let scale_x = 24.0 / w as f32;
            let scale_y = 24.0 / h as f32;
            let x0 = min_x as f32 * scale_x;
            let y0 = min_y as f32 * scale_y;
            let x1 = (max_x + 1) as f32 * scale_x;
            let y1 = (max_y + 1) as f32 * scale_y;
            let ink_w = (x1 - x0).max(1.0);
            let ink_h = (y1 - y0).max(1.0);
            let side = (ink_w.max(ink_h) / RAIL_OPTICAL_FILL_RATIO).clamp(8.0, 32.0);
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;
            (cx - side * 0.5, cy - side * 0.5, side, side)
        })
    }

    /// Returns standalone optically normalized full-color SVG markup for `(pack, self)`.
    #[must_use]
    pub fn to_svg(self, pack: RailIconPack, _fallback_color: &str) -> String {
        let (vx, vy, vw, vh) = self.normalized_view_box(pack);
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="{vx:.2} {vy:.2} {vw:.2} {vh:.2}" fill="none" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
            self.svg_body(pack)
        )
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI for zero-allocation multi-color UI redraws.
    #[must_use]
    pub fn data_uri(self, pack: RailIconPack) -> String {
        const TOTAL: usize = RailIconPack::COUNT * RailIcon::COUNT;
        static CACHE: [OnceLock<String>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let slot = pack.index() * Self::COUNT + self.index();
        CACHE[slot]
            .get_or_init(|| {
                let markup = self.to_svg(pack, "currentColor");
                format!(
                    "data:image/svg+xml;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(markup.as_bytes())
                )
            })
            .clone()
    }

    /// Returns standalone SVG markup recolored to harmonize with built-in theme `family_idx`
    /// (`0..crate::theme::FAMILIES.len()`, wrapping safely).
    #[must_use]
    pub fn themed_svg(self, pack: RailIconPack, family_idx: usize) -> String {
        let palette = ThemeIconPalette::for_family_index(family_idx);
        let base = self.to_svg(pack, "currentColor");
        palette.apply_to_svg(&base, pack)
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI recolored for built-in theme `family_idx`.
    #[must_use]
    pub fn themed_data_uri(self, pack: RailIconPack, family_idx: usize) -> String {
        const FAMILY_COUNT: usize = crate::theme::FAMILIES.len();
        const TOTAL: usize = RailIconPack::COUNT * RailIcon::COUNT * FAMILY_COUNT;
        static THEMED_CACHE: [OnceLock<String>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let fam = family_idx % FAMILY_COUNT;
        let slot = (pack.index() * Self::COUNT + self.index()) * FAMILY_COUNT + fam;
        THEMED_CACHE[slot]
            .get_or_init(|| {
                let markup = self.themed_svg(pack, fam);
                format!(
                    "data:image/svg+xml;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(markup.as_bytes())
                )
            })
            .clone()
    }
}

/// Curated 3-tier + accent icon palette paired with each built-in [`crate::theme::FAMILIES`] entry.
#[derive(Debug, Clone, Copy)]
struct ThemeIconPalette {
    bright: &'static str,
    deep: &'static str,
    soft: &'static str,
    warm: &'static str,
    warm_deep: &'static str,
    mint: &'static str,
    mint_deep: &'static str,
    violet: &'static str,
    violet_deep: &'static str,
    rose: &'static str,
    rose_deep: &'static str,
}

impl ThemeIconPalette {
    const ALL: [Self; crate::theme::FAMILIES.len()] = [
        // 0: Ecclesia Cobalt ("ecclesia-neutral")
        Self {
            bright: "#1686FF",
            deep: "#0C52DE",
            soft: "#829AC9",
            warm: "#FFA800",
            warm_deep: "#D97706",
            mint: "#10B981",
            mint_deep: "#047857",
            violet: "#8B5CF6",
            violet_deep: "#6D28D9",
            rose: "#F43F5E",
            rose_deep: "#BE123C",
        },
        // 1: Dracula ("dracula" - #BD93F9 purple, #FF79C6 pink, #50FA7B green, #8BE9FD cyan, #FFB86C orange)
        Self {
            bright: "#AD7BF8",
            deep: "#6D28D9",
            soft: "#EE72C2",
            warm: "#F59E42",
            warm_deep: "#C26A1B",
            mint: "#22C55E",
            mint_deep: "#15803D",
            violet: "#EC4899",
            violet_deep: "#BE185D",
            rose: "#F43F5E",
            rose_deep: "#9F1239",
        },
        // 2: Material ("material" - #14B8A6 teal, #0F766E deep teal, #80CBC4 soft aqua)
        Self {
            bright: "#14B8A6",
            deep: "#0F766E",
            soft: "#64B5B0",
            warm: "#F59E0B",
            warm_deep: "#B45309",
            mint: "#06B6D4",
            mint_deep: "#0E7490",
            violet: "#26A69A",
            violet_deep: "#00695C",
            rose: "#F97316",
            rose_deep: "#C2410C",
        },
        // 3: Tokyo Night ("tokyo-night" - #7AA2F7 blue, #3D59A1 indigo, #BB9AF7 lavender)
        Self {
            bright: "#5A8DEE",
            deep: "#324B96",
            soft: "#A78BFA",
            warm: "#FF9E64",
            warm_deep: "#C25E24",
            mint: "#2AC3DE",
            mint_deep: "#0E7490",
            violet: "#9D7CD8",
            violet_deep: "#5B3E96",
            rose: "#F7768E",
            rose_deep: "#BE185D",
        },
        // 4: Catppuccin ("catppuccin" - #CBA6F7 mauve, #8839EF violet, #F5C2E7 pink)
        Self {
            bright: "#9D5CE8",
            deep: "#6B21A8",
            soft: "#E899CC",
            warm: "#F29B5C",
            warm_deep: "#C25E1D",
            mint: "#22B8CF",
            mint_deep: "#0E7490",
            violet: "#D946EF",
            violet_deep: "#86198F",
            rose: "#EC4899",
            rose_deep: "#9D174D",
        },
        // 5: Crimson Slate ("crimson-slate")
        Self {
            bright: "#F43F5E",
            deep: "#BE123C",
            soft: "#E08A9B",
            warm: "#F97316",
            warm_deep: "#C2410C",
            mint: "#EC4899",
            mint_deep: "#9D174D",
            violet: "#E11D48",
            violet_deep: "#881337",
            rose: "#FB7185",
            rose_deep: "#9F1239",
        },
        // 6: Paper Typst ("paper-typst" - Typst Cerulean & Ocean Teal)
        Self {
            bright: "#0EA5E9",
            deep: "#0369A1",
            soft: "#76B5D9",
            warm: "#06B6D4",
            warm_deep: "#0E7490",
            mint: "#14B8A6",
            mint_deep: "#0F766E",
            violet: "#0284C7",
            violet_deep: "#075985",
            rose: "#2563EB",
            rose_deep: "#1E40AF",
        },
        // 7: Forest Pine ("forest-pine" - Pine Emerald & Sage)
        Self {
            bright: "#10B981",
            deep: "#047857",
            soft: "#65B891",
            warm: "#D97706",
            warm_deep: "#92400E",
            mint: "#14B8A6",
            mint_deep: "#0F766E",
            violet: "#059669",
            violet_deep: "#065F46",
            rose: "#84CC16",
            rose_deep: "#3F6212",
        },
        // 8: Amethyst Dusk ("amethyst-dusk")
        Self {
            bright: "#A855F7",
            deep: "#6B21A8",
            soft: "#C499E8",
            warm: "#EC4899",
            warm_deep: "#9D174D",
            mint: "#8B5CF6",
            mint_deep: "#5B21B6",
            violet: "#C084FC",
            violet_deep: "#7E22CE",
            rose: "#F43F5E",
            rose_deep: "#9F1239",
        },
    ];

    const fn for_family_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }

    fn apply_to_svg(self, base_svg: &str, pack: RailIconPack) -> String {
        // Use simultaneous placeholder tokens so sequential hex swaps never collide.
        let pairs: &[(&str, &str)] = match pack {
            RailIconPack::PrecisionBlueprint => &[
                ("#1686FF", self.bright),
                ("#0C52DE", self.deep),
                ("#829AC9", self.soft),
            ],
            RailIconPack::StudioDuotone => &[
                ("#1686FF", self.bright),
                ("#0C52DE", self.deep),
                ("#829AC9", self.soft),
                ("#7D96C7", self.soft),
                ("#93C5FD", self.soft),
                ("#6366F1", self.bright),
                ("#3730A3", self.deep),
                ("#FFA800", self.warm),
                ("#D97706", self.warm_deep),
                ("#FF6B1A", self.warm),
                ("#EA580C", self.warm_deep),
                ("#10B981", self.mint),
                ("#047857", self.mint_deep),
                ("#6EE7B7", self.soft),
                ("#14B8A6", self.mint),
                ("#0F766E", self.mint_deep),
                ("#5EEAD4", self.soft),
                ("#0EA5E9", self.bright),
                ("#0369A1", self.deep),
                ("#8B5CF6", self.violet),
                ("#7C3AED", self.violet_deep),
                ("#6D28D9", self.violet_deep),
                ("#A78BFA", self.soft),
                ("#F43F5E", self.rose),
                ("#BE123C", self.rose_deep),
                ("#9F1239", self.rose_deep),
                ("#FB7185", self.soft),
            ],
            RailIconPack::SculptedGlyphs => &[
                ("#38BDF8", self.bright),
                ("#2294FF", self.bright),
                ("#22D3EE", self.bright),
                ("#3B82F6", self.bright),
                ("#818CF8", self.bright),
                ("#1D4ED8", self.deep),
                ("#0C52DE", self.deep),
                ("#0284C7", self.deep),
                ("#0369A1", self.deep),
                ("#1E3A8A", self.deep),
                ("#4338CA", self.deep),
                ("#FBBF24", self.warm),
                ("#FB923C", self.warm),
                ("#EA580C", self.warm_deep),
                ("#DC2626", self.rose_deep),
                ("#34D399", self.mint),
                ("#2DD4BF", self.mint),
                ("#059669", self.mint_deep),
                ("#0F766E", self.mint_deep),
                ("#A78BFA", self.violet),
                ("#6D28D9", self.violet_deep),
                ("#FB7185", self.rose),
                ("#BE123C", self.rose_deep),
            ],
        };

        let mut staged = base_svg.to_owned();
        for (i, &(src, _)) in pairs.iter().enumerate() {
            staged = staged.replace(src, &format!("__THEME_SLOT_{i:02}__"));
        }
        for (i, &(_, dst)) in pairs.iter().enumerate() {
            staged = staged.replace(&format!("__THEME_SLOT_{i:02}__"), dst);
        }
        staged
    }
}

/// Renders `icon` from `pack` at `size_px` preserving its vivid multi-color vector palette (or
/// dynamically recoloring to the active theme family when [`crate::icons::icons_follow_theme`] is enabled).
pub fn rail_icon_view(icon: RailIcon, pack: RailIconPack, size_px: f32) -> impl IntoElement {
    svg(move || {
        let _ = nsh_base::theme();
        if crate::icons::icons_follow_theme() {
            icon.themed_data_uri(pack, active_theme_family_index())
        } else {
            icon.data_uri(pack)
        }
    })
    .w(px(size_px))
    .h(px(size_px))
}

/// Renders `icon` reactively following `pack` and `size_px` signals/closures while preserving its
/// vivid multi-color vector palette (and dynamically shifting colors with the active theme when
/// [`crate::icons::icons_follow_theme`] is enabled).
pub fn rail_icon_view_reactive(
    icon: RailIcon,
    pack: impl Fn() -> RailIconPack + Copy + 'static,
    size_px: impl Fn() -> f32 + Copy + 'static,
    tint: impl Fn() -> nsh_core::element::AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    svg(move || {
        let _ = nsh_base::theme();
        let p = pack();
        if crate::icons::icons_follow_theme() {
            icon.themed_data_uri(p, active_theme_family_index())
        } else {
            icon.data_uri(p)
        }
    })
    .w(move || px(size_px()))
    .h(move || px(size_px()))
    .text_color(tint)
}

/// Renders `icon` reactively following `pack`, `sync_with_theme`, `family_idx`, and `size_px` so
/// enabling **Sync Icon Colors with Active Theme** dynamically recolors all left-rail icons
/// whenever the user changes themes.
pub fn rail_icon_view_themed(
    icon: RailIcon,
    pack: impl Fn() -> RailIconPack + Copy + 'static,
    sync_with_theme: impl Fn() -> bool + Copy + 'static,
    family_idx: impl Fn() -> usize + Copy + 'static,
    size_px: impl Fn() -> f32 + Copy + 'static,
    tint: impl Fn() -> nsh_core::element::AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    svg(move || {
        let p = pack();
        if sync_with_theme() {
            icon.themed_data_uri(p, family_idx())
        } else {
            icon.data_uri(p)
        }
    })
    .w(move || px(size_px()))
    .h(move || px(size_px()))
    .text_color(tint)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_three_rail_icon_packs_round_trip_and_render_colorful_svgs() {
        assert_eq!(RailIconPack::default(), RailIconPack::StudioDuotone);
        for pack in RailIconPack::ALL {
            assert_eq!(RailIconPack::from_id(pack.id()), Some(pack));
        }

        for icon in RailIcon::ALL {
            let mut pack_uris = HashSet::new();
            for pack in RailIconPack::ALL {
                // Home & Workspaces & Terminal & Settings in Design 1 and Design 2 intentionally share
                // the signature Electric Sapphire 3-tier palette while sibling panels vary by hue in Design 1.
                let uri = icon.data_uri(pack);
                assert!(uri.starts_with("data:image/svg+xml;base64,"));
                if pack == RailIconPack::SculptedGlyphs {
                    assert!(!pack_uris.contains(&uri));
                }
                pack_uris.insert(uri);

                let markup = icon.to_svg(pack, "currentColor");
                let drawing = nsh_core::svg::drawing(&markup).unwrap_or_else(|e| {
                    panic!("rail icon ({pack:?}, {icon:?}) failed svg::drawing: {e}")
                });
                assert!(
                    !drawing.ops.is_empty(),
                    "rail icon ({pack:?}, {icon:?}) produced empty drawing ops"
                );

                let raster = nsh_core::svg::rasterize(markup.as_bytes(), 64).unwrap_or_else(|e| {
                    panic!("rail icon ({pack:?}, {icon:?}) failed rasterize: {e}")
                });
                let mut visible = 0usize;
                let mut colorful_pixels = 0usize;
                for px in raster.pixels.as_chunks::<4>().0 {
                    if px[3] > 24 {
                        visible += 1;
                        let max_c = px[0].max(px[1]).max(px[2]);
                        let min_c = px[0].min(px[1]).min(px[2]);
                        if max_c.saturating_sub(min_c) >= 18 {
                            colorful_pixels += 1;
                        }
                    }
                }
                assert!(
                    visible > 120,
                    "rail icon ({pack:?}, {icon:?}) rendered too few pixels ({visible})"
                );
                assert!(
                    colorful_pixels > 80,
                    "rail icon ({pack:?}, {icon:?}) should render rich vivid color pixels (got {colorful_pixels})"
                );
            }
        }
    }

    #[test]
    fn themed_rail_icons_shift_colors_across_all_nine_theme_families() {
        for pack in RailIconPack::ALL {
            for icon in RailIcon::ALL {
                let cobalt_uri = icon.themed_data_uri(pack, 0);
                let dracula_uri = icon.themed_data_uri(pack, 1);
                let material_uri = icon.themed_data_uri(pack, 2);
                let forest_uri = icon.themed_data_uri(pack, 7);
                assert_ne!(
                    cobalt_uri, dracula_uri,
                    "({pack:?}, {icon:?}) must recolor between Cobalt and Dracula"
                );
                assert_ne!(
                    dracula_uri, material_uri,
                    "({pack:?}, {icon:?}) must recolor between Dracula and Material"
                );
                assert_ne!(
                    material_uri, forest_uri,
                    "({pack:?}, {icon:?}) must recolor between Material and Forest Pine"
                );

                for fam_idx in 0..crate::theme::FAMILIES.len() {
                    let themed_markup = icon.themed_svg(pack, fam_idx);
                    assert!(
                        !themed_markup.contains("__THEME_SLOT_"),
                        "placeholder leaked in ({pack:?}, {icon:?}, family {fam_idx})"
                    );
                    let drawing = nsh_core::svg::drawing(&themed_markup).unwrap_or_else(|e| {
                        panic!("themed ({pack:?}, {icon:?}, fam {fam_idx}) drawing failed: {e}")
                    });
                    assert!(!drawing.ops.is_empty());
                }
            }
        }
    }
}
