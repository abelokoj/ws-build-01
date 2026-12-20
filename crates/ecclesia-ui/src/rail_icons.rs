#![forbid(unsafe_code)]
//! Five razor-sharp, vivid, high-clarity colorful vector SVG icon packs for Ecclesia Editor's
//! Left Activity Rail (with the exact Adobe Acrobat 2026 v2 / Ecclesia Model Icons pattern as
//! the new default, mirroring `EcclesiaPDF`'s `pro_tool_icons.rs`):
//!
//! 1. [`RailIconPack::AcrobatModel`] (`"acrobat_model"`, Default): **Acrobat 2026 Model (Pastel Duotone)**
//!    built with the exact `EcclesiaPDF` `assets/pro_tools_acrobat_v2/` pattern: standalone `48x48`
//!    pure-vector SVGs (`assets/rail_icons_acrobat_v2/`), `2.05px` rounded monoline strokes,
//!    single-hue `20-24%` translucent pastel fills, `#FFFFFF` layered front sheets, and crisp
//!    white-halo corner badges verified on both Light and Dark surfaces.
//! 2. [`RailIconPack::StudioDuotone`] (`"studio_duotone"`): **Design 1: Vivid Multi-Color Layered 3D**
//!    built from bold, rounded solid 3-tier tonal layers topped with pure `#FFFFFF` symbols.
//! 3. [`RailIconPack::PrecisionBlueprint`] (`"precision_blueprint"`): **Design 2: Electric Sapphire Layered 3D**
//!    applying the unified 3-tier Electric Azure / Royal Cobalt / Periwinkle stack aesthetic.
//! 4. [`RailIconPack::SculptedGlyphs`] (`"sculpted_glyphs"`): **Design 3: Vivid Gradient Squircle Tiles**
//!    pairing rich two-stop vertical `<linearGradient>` rounded squircle tiles (`rx="5"`) with bold
//!    `#FFFFFF` symbols.
//! 5. [`RailIconPack::ClassicTactileAero`] (`"classic_tactile"`): **Design 4: Classic Tactile Desktop (Aero / Silk)**
//!    with crisp `1px` dark material contours, multi-stop gradients, golden folders, paper sheets & glass.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use base64::Engine as _;
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};

/// Process-wide active theme family index (`0..crate::theme::FAMILIES.len()`), updated by
/// [`crate::theme::apply`] so theme-synced rail icons always reflect the active theme preset.
static ACTIVE_THEME_FAMILY_IDX: AtomicUsize = AtomicUsize::new(0);

/// Process-wide dark-mode indicator updated by [`crate::theme::apply`] so AcrobatModel icons
/// adapt stroke luminosity, search-lens specular arc, and badge moats live between Light & Dark.
static ACTIVE_DARK_MODE: AtomicBool = AtomicBool::new(false);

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

/// Records whether the active UI theme uses a dark appearance.
pub fn set_active_dark_mode(dark: bool) {
    ACTIVE_DARK_MODE.store(dark, Ordering::Relaxed);
}

/// Returns `true` when the active UI theme uses a dark appearance.
#[must_use]
pub fn active_dark_mode() -> bool {
    ACTIVE_DARK_MODE.load(Ordering::Relaxed)
}

/// Target optical ink fill ratio for bold solid-layered rail icons.
const RAIL_OPTICAL_FILL_RATIO: f32 = 0.84;

/// Embedded standalone `48x48` Adobe Acrobat 2026 v2 / Ecclesia Model rail SVG assets
/// (mirrors `EcclesiaPDF`'s `embed_pack!` compile-time SVG embedding pattern).
macro_rules! embed_acrobat_rail_pack {
    () => {
        [
            include_str!("../assets/rail_icons_acrobat_v2/01-home.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/02-explorer.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/03-workspaces.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/04-buffer-notes.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/05-search.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/06-source-control.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/07-typst-studio.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/08-outline.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/09-diagnostics.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/10-sessions.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/11-terminal.svg"),
            include_str!("../assets/rail_icons_acrobat_v2/12-settings.svg"),
        ]
    };
}

const PACK_ACROBAT_MODEL_SVGS: [&str; RailIcon::COUNT] = embed_acrobat_rail_pack!();

/// Selectable colorful vector icon design pack for the Left Activity Rail (and top-left Home button).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RailIconPack {
    /// Exact Adobe Acrobat 2026 v2 / Ecclesia Model Icons (`48x48` monoline + `22%` pastel duotone).
    #[default]
    AcrobatModel,
    /// Design 1: 3-layer solid tonal 3D icons with a distinct vivid hue per panel + `#FFFFFF` glyphs.
    StudioDuotone,
    /// Design 2: Unified Electric Azure / Royal Cobalt / Periwinkle 3-layer 3D icons + `#FFFFFF` glyphs.
    PrecisionBlueprint,
    /// Design 3: Rich gradient rounded squircle tiles (`rx=5`) with bold `#FFFFFF` vector symbols.
    SculptedGlyphs,
    /// Design 4: Classic tactile desktop toolbar icons (Aero / Silk / XYplorer style) with crisp
    /// `1px` material contours, multi-stop gradients, paper/wood/metal/glass textures, and sub-badges.
    ClassicTactileAero,
}

impl RailIconPack {
    /// All 5 selectable left-rail icon designs in Settings & preview order.
    pub const ALL: [Self; 5] = [
        Self::AcrobatModel,
        Self::StudioDuotone,
        Self::PrecisionBlueprint,
        Self::SculptedGlyphs,
        Self::ClassicTactileAero,
    ];

    /// Total number of selectable rail icon packs.
    pub const COUNT: usize = 5;

    /// Dense 0-based index (`0..Self::COUNT`).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::AcrobatModel => 0,
            Self::StudioDuotone => 1,
            Self::PrecisionBlueprint => 2,
            Self::SculptedGlyphs => 3,
            Self::ClassicTactileAero => 4,
        }
    }

    /// Stable persisted identifier stored in `.ecclesia/settings.json` (`rail_icon_pack`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::AcrobatModel => "acrobat_model",
            Self::StudioDuotone => "studio_duotone",
            Self::PrecisionBlueprint => "precision_blueprint",
            Self::SculptedGlyphs => "sculpted_glyphs",
            Self::ClassicTactileAero => "classic_tactile",
        }
    }

    /// Parses a persisted pack identifier (accepting numbers `"0".."5"` and slug aliases).
    #[must_use]
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "5" | "05" | "acrobat_model" | "acrobat-model" | "acrobat_2026"
            | "acrobat-2026" | "acrobat_v2" | "acrobat" | "ecclesia_model" | "model"
            | "default" => Some(Self::AcrobatModel),
            "1" | "01" | "studio_duotone" | "studio-duotone" | "duotone" | "multicolor_3d" => {
                Some(Self::StudioDuotone)
            }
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
            "4" | "04" | "classic_tactile" | "classic-tactile" | "aero" | "silk" | "tactile"
            | "classic" => Some(Self::ClassicTactileAero),
            _ => None,
        }
    }

    /// Human-readable title displayed in Settings -> Appearance.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AcrobatModel => "Acrobat 2026 Model (Pastel Duotone)",
            Self::StudioDuotone => "Design 1: Vivid Multi-Color Layered 3D",
            Self::PrecisionBlueprint => "Design 2: Electric Sapphire Layered 3D",
            Self::SculptedGlyphs => "Design 3: Vivid Gradient Squircle Tiles",
            Self::ClassicTactileAero => "Design 4: Classic Tactile Desktop (Aero / Silk)",
        }
    }

    /// Concise description of the visual language of this pack.
    #[must_use]
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::AcrobatModel => {
                "Exact EcclesiaPDF Acrobat 2026 v2 pattern: 48x48 pure vectors, 2.05px rounded monoline strokes, 22% pastel fills & white-halo badges"
            }
            Self::StudioDuotone => {
                "Bold 3-tier stepped tonal slabs with distinct vivid panel colors & crisp white glyphs"
            }
            Self::PrecisionBlueprint => {
                "Unified Electric Azure, Royal Cobalt & Periwinkle 3-layer stack icons with crisp white marks"
            }
            Self::SculptedGlyphs => {
                "Rounded vivid gradient squircle badges with bold pure-white symbols (macOS / iOS style)"
            }
            Self::ClassicTactileAero => {
                "Crisp 1px dark material borders, glossy Aero gradients, golden folders, paper sheets & LCD glass"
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

    /// Returns the raw inner multi-color SVG elements (`0 0 24 24` coordinate space) for legacy
    /// inline packs, or the complete standalone `48x48` SVG markup for [`RailIconPack::AcrobatModel`].
    #[must_use]
    pub const fn svg_body(self, pack: RailIconPack) -> &'static str {
        match pack {
            RailIconPack::AcrobatModel => PACK_ACROBAT_MODEL_SVGS[self.index()],
            RailIconPack::StudioDuotone => self.vivid_multicolor_3d_body(),
            RailIconPack::PrecisionBlueprint => self.sapphire_3d_body(),
            RailIconPack::SculptedGlyphs => self.gradient_tile_body(),
            RailIconPack::ClassicTactileAero => self.classic_tactile_body(),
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

    /// Design 4: Classic Tactile Desktop (Windows Aero / Silk / XYplorer miniature-object style
    /// with crisp `~1px` dark material contours, multi-stop gradients, and specular glass highlights).
    const fn classic_tactile_body(self) -> &'static str {
        match self {
            Self::Home => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#DCE6F2"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FF8A65"/><stop offset="55%" stop-color="#DC2626"/><stop offset="100%" stop-color="#991B1B"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#D99B52"/><stop offset="100%" stop-color="#8B5320"/></linearGradient><linearGradient id="ct4" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#BAE6FD"/><stop offset="100%" stop-color="#0284C7"/></linearGradient></defs><rect x="15.4" y="4.1" width="2.7" height="4.8" rx="0.4" fill="url(#ct2)" stroke="#7F1D1D" stroke-width="0.95"/><path d="M4.6 10.6h14.8v9.4a1 1 0 0 1-1 1H5.6a1 1 0 0 1-1-1v-9.4Z" fill="url(#ct1)" stroke="#64748B" stroke-width="1"/><rect x="5.1" y="10.9" width="13.8" height="1.3" fill="#94A3B8" fill-opacity="0.35"/><path d="M2.3 11.4 12 3.1l9.7 8.3-1.5 1.7L12 6.0l-8.2 7.1-1.5-1.7Z" fill="url(#ct2)" stroke="#7F1D1D" stroke-width="1"/><path d="M4.2 10.9 12 4.3l7.8 6.6" stroke="#FECACA" stroke-width="0.7" fill="none"/><rect x="6.7" y="13.2" width="4.4" height="7.8" rx="0.5" fill="url(#ct3)" stroke="#5C330E" stroke-width="0.95"/><circle cx="10.0" cy="17.2" r="0.55" fill="#FDE047"/><rect x="12.9" y="13.2" width="4.4" height="4.2" rx="0.5" fill="url(#ct4)" stroke="#1E40AF" stroke-width="0.95"/><line x1="15.1" y1="13.6" x2="15.1" y2="17.0" stroke="#FFFFFF" stroke-width="0.8"/><line x1="13.3" y1="15.3" x2="16.9" y2="15.3" stroke="#FFFFFF" stroke-width="0.8"/>"##
            }
            Self::Explorer => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FDE68A"/><stop offset="100%" stop-color="#D99314"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFBEB"/><stop offset="35%" stop-color="#F7CB46"/><stop offset="100%" stop-color="#DE9B18"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#E2ECF7"/></linearGradient><linearGradient id="ct4" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#93C5FD"/><stop offset="45%" stop-color="#2563EB"/><stop offset="100%" stop-color="#1249B5"/></linearGradient></defs><path d="M2.6 5.6A1.3 1.3 0 0 1 3.9 4.3h4.8l1.6 1.8h9.2a1.3 1.3 0 0 1 1.3 1.3v11.2H2.6V5.6Z" fill="url(#ct1)" stroke="#8F5E0A" stroke-width="1"/><rect x="4.9" y="5.4" width="12.6" height="7.4" rx="0.6" fill="url(#ct3)" stroke="#6E7F94" stroke-width="0.9"/><line x1="6.4" y1="7.3" x2="13.4" y2="7.3" stroke="#3B82F6" stroke-width="1"/><line x1="6.4" y1="9.1" x2="11.8" y2="9.1" stroke="#64748B" stroke-width="0.95"/><path d="M2.1 9.5h19.6l-1.1 10.1a1.3 1.3 0 0 1-1.3 1.2H4.5a1.3 1.3 0 0 1-1.3-1.2L2.1 9.5Z" fill="url(#ct2)" stroke="#8F5E0A" stroke-width="1"/><line x1="3.1" y1="10.5" x2="20.7" y2="10.5" stroke="#FFFFFF" stroke-opacity="0.85" stroke-width="0.9"/><path d="M15.6 4.8 21.0 10.1h-3.0c-.3 4.3-2.2 7.1-6.1 8.4 1.9-2.2 2.7-4.9 2.6-8.4h-2.9L15.6 4.8Z" fill="url(#ct4)" stroke="#0E3484" stroke-width="0.95"/>"##
            }
            Self::Workspaces => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="100%" stop-color="#CBD5E1"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#38BDF8"/><stop offset="100%" stop-color="#0284C7"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#E6EEF8"/></linearGradient><linearGradient id="ct4" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#60A5FA"/><stop offset="100%" stop-color="#1D4ED8"/></linearGradient></defs><rect x="2.3" y="2.8" width="14.4" height="12.2" rx="1.3" fill="url(#ct1)" stroke="#64748B" stroke-width="0.95"/><path d="M2.3 4.1A1.3 1.3 0 0 1 3.6 2.8h11.8a1.3 1.3 0 0 1 1.3 1.3v2.2H2.3V4.1Z" fill="url(#ct2)" stroke="#0369A1" stroke-width="0.9"/><rect x="5.3" y="6.6" width="16.3" height="14.4" rx="1.4" fill="url(#ct3)" stroke="#475569" stroke-width="1"/><path d="M5.3 8.0A1.4 1.4 0 0 1 6.7 6.6h13.5A1.4 1.4 0 0 1 21.6 8.0v2.8H5.3V8.0Z" fill="url(#ct4)" stroke="#1E3A8A" stroke-width="1"/><line x1="6.7" y1="7.5" x2="17.2" y2="7.5" stroke="#BFDBFE" stroke-opacity="0.8" stroke-width="0.75"/><rect x="18.7" y="7.7" width="1.6" height="1.5" rx="0.3" fill="#EF4444"/><rect x="7.5" y="12.1" width="5.1" height="3.2" rx="0.5" fill="#EF4444" stroke="#991B1B" stroke-width="0.8"/><rect x="14.3" y="12.1" width="5.1" height="3.2" rx="0.5" fill="#2563EB" stroke="#1E3A8A" stroke-width="0.8"/><rect x="7.5" y="16.3" width="5.1" height="3.2" rx="0.5" fill="#16A34A" stroke="#14532D" stroke-width="0.8"/><rect x="14.3" y="16.3" width="5.1" height="3.2" rx="0.5" fill="#F59E0B" stroke="#92400E" stroke-width="0.8"/>"##
            }
            Self::BufferNotes => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#D49454"/><stop offset="100%" stop-color="#8F531E"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#94A3B8"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#EBF2FA"/></linearGradient><linearGradient id="ct4" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#FEF08A"/><stop offset="100%" stop-color="#EAB308"/></linearGradient></defs><rect x="2.8" y="4.2" width="14.8" height="17.2" rx="1.5" fill="url(#ct1)" stroke="#5A320F" stroke-width="1.05"/><rect x="4.6" y="6.4" width="11.2" height="13.2" rx="0.6" fill="url(#ct3)" stroke="#7A8B9E" stroke-width="0.85"/><line x1="6.2" y1="9.4" x2="14.0" y2="9.4" stroke="#2563EB" stroke-width="1.1"/><line x1="6.2" y1="12.0" x2="13.6" y2="12.0" stroke="#64748B" stroke-width="1"/><line x1="6.2" y1="14.6" x2="12.4" y2="14.6" stroke="#64748B" stroke-width="1"/><line x1="6.2" y1="17.2" x2="10.6" y2="17.2" stroke="#64748B" stroke-width="1"/><path d="M7.1 3.7a1.1 1.1 0 0 1 1.1-1.1h4.0a1.1 1.1 0 0 1 1.1 1.1v1.0h1.1a.8.8 0 0 1 .8.8v1.5H5.2V5.5a.8.8 0 0 1 .8-.8h1.1V3.7Z" fill="url(#ct2)" stroke="#475569" stroke-width="0.95"/><path d="m18.6 11.0 2.5 2.5-5.8 5.8-2.5-2.5 5.8-5.8Z" fill="url(#ct4)" stroke="#854D0E" stroke-width="0.85"/><path d="m19.6 10.0.8-.8a1.2 1.2 0 0 1 1.7 0l.8.8a1.2 1.2 0 0 1 0 1.7l-.8.8-2.5-2.5Z" fill="#F472B6" stroke="#9D174D" stroke-width="0.8"/><path d="m12.8 16.8 2.5 2.5-3.6 1.1 1.1-3.6Z" fill="#FDE68A" stroke="#78350F" stroke-width="0.8"/><path d="m12.2 18.7 1.2 1.2-1.7.5.5-1.7Z" fill="#1E293B"/>"##
            }
            Self::Search => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#E2ECF7"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#60A5FA"/><stop offset="100%" stop-color="#1E3A8A"/></linearGradient></defs><path d="M3.0 3.6A1 1 0 0 1 4.0 2.6h8.8l3.6 3.6v12.2a1 1 0 0 1-1 1H4.0a1 1 0 0 1-1-1V3.6Z" fill="url(#ct1)" stroke="#6E7F94" stroke-width="1"/><path d="M12.8 2.6v3.6h3.6Z" fill="#CBD5E1" stroke="#6E7F94" stroke-width="0.9"/><line x1="4.9" y1="6.8" x2="11.0" y2="6.8" stroke="#2563EB" stroke-width="1.05"/><rect x="4.7" y="9.3" width="7.3" height="2.2" rx="0.4" fill="#FEF08A" stroke="#CA8A04" stroke-width="0.65"/><line x1="5.2" y1="10.4" x2="11.2" y2="10.4" stroke="#1D4ED8" stroke-width="1.05"/><line x1="4.9" y1="13.5" x2="9.6" y2="13.5" stroke="#64748B" stroke-width="1"/><line x1="4.9" y1="16.2" x2="8.8" y2="16.2" stroke="#64748B" stroke-width="1"/><path d="m15.7 14.9 5.3 5.3a1.3 1.3 0 0 1-1.8 1.8l-5.3-5.3 1.8-1.8Z" fill="url(#ct2)" stroke="#0F172A" stroke-width="0.95"/><path d="m14.8 14.0 1.7 1.7-1.4 1.4-1.7-1.7 1.4-1.4Z" fill="#E2E8F0" stroke="#475569" stroke-width="0.8"/><circle cx="12.2" cy="11.6" r="4.8" fill="#BAE6FD" fill-opacity="0.62" stroke="#334155" stroke-width="1.3"/><circle cx="12.2" cy="11.6" r="3.85" stroke="#FFFFFF" stroke-opacity="0.85" stroke-width="0.7" fill="none"/><path d="M9.6 10.2A2.9 2.9 0 0 1 13.4 8.9" stroke="#FFFFFF" stroke-width="1.2" fill="none"/>"##
            }
            Self::SourceControl => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#86EFAC"/><stop offset="55%" stop-color="#16A34A"/><stop offset="100%" stop-color="#15803D"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#93C5FD"/><stop offset="55%" stop-color="#2563EB"/><stop offset="100%" stop-color="#1D4ED8"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FDE047"/><stop offset="55%" stop-color="#F97316"/><stop offset="100%" stop-color="#C2410C"/></linearGradient></defs><path d="M17.2 8.0v2.5a3.8 3.8 0 0 1-3.8 3.8H7.0" stroke="#475569" stroke-width="3.2" fill="none"/><path d="M17.2 8.0v2.5a3.8 3.8 0 0 1-3.8 3.8H7.0" stroke="#E2E8F0" stroke-width="1.4" fill="none"/><line x1="7.0" y1="6.0" x2="7.0" y2="18.0" stroke="#475569" stroke-width="3.2"/><line x1="7.0" y1="6.0" x2="7.0" y2="18.0" stroke="#F1F5F9" stroke-width="1.4"/><circle cx="7.0" cy="5.8" r="3.3" fill="url(#ct1)" stroke="#14532D" stroke-width="1"/><ellipse cx="6.1" cy="4.8" rx="1.2" ry="0.75" fill="#FFFFFF" fill-opacity="0.78"/><circle cx="17.2" cy="7.4" r="3.3" fill="url(#ct2)" stroke="#1E3A8A" stroke-width="1"/><ellipse cx="16.3" cy="6.4" rx="1.2" ry="0.75" fill="#FFFFFF" fill-opacity="0.78"/><circle cx="7.0" cy="18.2" r="3.3" fill="url(#ct3)" stroke="#7C2D12" stroke-width="1"/><ellipse cx="6.1" cy="17.2" rx="1.2" ry="0.75" fill="#FFFFFF" fill-opacity="0.78"/>"##
            }
            Self::TypstStudio => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#2DD4BF"/><stop offset="100%" stop-color="#0F766E"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#E2ECF7"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#EDF3FA"/></linearGradient></defs><rect x="2.1" y="4.5" width="19.8" height="14.6" rx="1.6" fill="url(#ct1)" stroke="#134E4A" stroke-width="1"/><path d="M3.6 5.2c3.4-.3 6.2.1 8.4 1.3v11.6c-2.2-1.1-5.0-1.5-8.4-1.2V5.2Z" fill="url(#ct2)" stroke="#64748B" stroke-width="0.9"/><path d="M20.4 5.2c-3.4-.3-6.2.1-8.4 1.3v11.6c2.2-1.1 5.0-1.5 8.4-1.2V5.2Z" fill="url(#ct3)" stroke="#64748B" stroke-width="0.9"/><path d="M10.9 17.6h2.2v4.0l-1.1-1.0-1.1 1.0v-4.0Z" fill="#EF4444" stroke="#991B1B" stroke-width="0.8"/><line x1="5.2" y1="8.3" x2="9.8" y2="8.3" stroke="#2563EB" stroke-width="1.15"/><line x1="5.2" y1="11.1" x2="9.8" y2="11.1" stroke="#64748B" stroke-width="1.05"/><line x1="5.2" y1="13.9" x2="8.2" y2="13.9" stroke="#64748B" stroke-width="1.05"/><polyline points="18.6 8.2 14.3 8.2 16.8 11.3 14.3 14.4 18.6 14.4" stroke="#1D4ED8" stroke-width="1.55" fill="none"/>"##
            }
            Self::Outline => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#E6EEF8"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#60A5FA"/><stop offset="100%" stop-color="#2563EB"/></linearGradient></defs><rect x="2.6" y="2.6" width="18.8" height="18.8" rx="1.8" fill="url(#ct1)" stroke="#64748B" stroke-width="1.05"/><path d="M2.6 4.4A1.8 1.8 0 0 1 4.4 2.6h15.2a1.8 1.8 0 0 1 1.8 1.8v1.7H2.6V4.4Z" fill="url(#ct2)" stroke="#1E3A8A" stroke-width="0.95"/><path d="M6.4 9.8v8.0h2.2M6.4 13.6h2.2" stroke="#64748B" stroke-width="1.05" fill="none"/><rect x="4.6" y="7.4" width="3.7" height="2.6" rx="0.5" fill="#FBBF24" stroke="#92400E" stroke-width="0.85"/><line x1="9.8" y1="8.7" x2="18.6" y2="8.7" stroke="#1E293B" stroke-width="1.4"/><rect x="8.6" y="12.3" width="3.5" height="2.5" rx="0.5" fill="#3B82F6" stroke="#1E3A8A" stroke-width="0.85"/><line x1="13.5" y1="13.55" x2="18.8" y2="13.55" stroke="#334155" stroke-width="1.25"/><rect x="8.6" y="16.5" width="3.5" height="2.5" rx="0.5" fill="#22C55E" stroke="#14532D" stroke-width="0.85"/><line x1="13.5" y1="17.75" x2="18.2" y2="17.75" stroke="#334155" stroke-width="1.25"/>"##
            }
            Self::Diagnostics => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="100%" stop-color="#94A3B8"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FCA5A5"/><stop offset="45%" stop-color="#EF4444"/><stop offset="100%" stop-color="#991B1B"/></linearGradient></defs><path d="M3.2 10.2 6.8 11.2M20.8 10.2 17.2 11.2M2.6 14.4h4.2M17.2 14.4h4.2M3.6 18.6l3.4-1.2M20.4 18.6l-3.4-1.2M7.6 3.4l2.2 2.4M16.4 3.4l-2.2 2.4" stroke="#64748B" stroke-width="1.8" fill="none"/><path d="M8.6 8.2a3.4 3.4 0 0 1 6.8 0v1.4H8.6V8.2Z" fill="url(#ct1)" stroke="#334155" stroke-width="0.95"/><rect x="6.4" y="8.2" width="11.2" height="12.8" rx="5.6" fill="url(#ct2)" stroke="#7F1D1D" stroke-width="1.05"/><line x1="6.7" y1="11.4" x2="17.3" y2="11.4" stroke="#7F1D1D" stroke-width="0.95"/><line x1="12.0" y1="11.4" x2="12.0" y2="20.8" stroke="#7F1D1D" stroke-width="0.95"/><ellipse cx="9.6" cy="13.6" rx="1.4" ry="2.4" fill="#FFFFFF" fill-opacity="0.45"/><circle cx="17.8" cy="17.8" r="3.2" fill="#FDE047" stroke="#92400E" stroke-width="0.9"/><line x1="17.8" y1="16.3" x2="17.8" y2="18.0" stroke="#78350F" stroke-width="1.2"/><circle cx="17.8" cy="19.4" r="0.55" fill="#78350F"/>"##
            }
            Self::Sessions => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#BAE6FD"/><stop offset="45%" stop-color="#38BDF8"/><stop offset="100%" stop-color="#0284C7"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="45%" stop-color="#FEF08A"/><stop offset="100%" stop-color="#F59E0B"/></linearGradient></defs><circle cx="10.8" cy="12.6" r="8.0" fill="url(#ct1)" stroke="#1E3A8A" stroke-width="1.05"/><ellipse cx="9.6" cy="8.2" rx="4.6" ry="2.2" fill="#FFFFFF" fill-opacity="0.35"/><path d="M7.0 12.6a3.8 3.8 0 1 1 1.2 2.8" stroke="#FFFFFF" stroke-width="1.4" fill="none"/><polyline points="6.6 12.4 7.0 15.2 9.6 14.8" stroke="#FFFFFF" stroke-width="1.25" fill="none"/><path d="M15.4 2.4 9.2 11.4h4.3l-1.5 9.2 7.8-10.4h-4.4l1.6-7.8Z" fill="url(#ct2)" stroke="#451A03" stroke-width="1.05"/>"##
            }
            Self::Terminal => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="100%" stop-color="#94A3B8"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#E2E8F0"/><stop offset="100%" stop-color="#64748B"/></linearGradient><linearGradient id="ct3" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#38BDF8"/><stop offset="55%" stop-color="#0284C7"/><stop offset="100%" stop-color="#0369A1"/></linearGradient></defs><rect x="9.8" y="16.4" width="4.4" height="3.2" fill="url(#ct1)" stroke="#475569" stroke-width="0.95"/><path d="M6.4 19.3h11.2a.9.9 0 0 1 .9.9v.7H5.5v-.7a.9.9 0 0 1 .9-.9Z" fill="url(#ct1)" stroke="#475569" stroke-width="0.95"/><rect x="2.1" y="2.9" width="19.8" height="14.0" rx="1.6" fill="url(#ct2)" stroke="#334155" stroke-width="1"/><rect x="3.1" y="3.9" width="17.8" height="12.0" rx="1.0" fill="#1E293B"/><rect x="3.9" y="4.7" width="16.2" height="10.4" rx="0.5" fill="url(#ct3)"/><polygon points="3.9,4.7 13.6,4.7 8.4,15.1 3.9,15.1" fill="#FFFFFF" fill-opacity="0.24"/><polyline points="6.1 7.9 9.0 10.0 6.1 12.1" stroke="#FFFFFF" stroke-width="1.65" fill="none"/><line x1="10.5" y1="12.2" x2="14.6" y2="12.2" stroke="#FEF08A" stroke-width="1.65"/>"##
            }
            Self::Settings => {
                r##"<defs><linearGradient id="ct1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="55%" stop-color="#CBD5E1"/><stop offset="100%" stop-color="#94A3B8"/></linearGradient><linearGradient id="ct2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#60A5FA"/><stop offset="100%" stop-color="#1D4ED8"/></linearGradient></defs><path d="M21.38 10.51 21.38 13.49 19.08 13.77 18.26 15.76 19.69 17.58 17.58 19.69 15.76 18.26 13.77 19.08 13.49 21.38 10.51 21.38 10.23 19.08 8.24 18.26 6.42 19.69 4.31 17.58 5.74 15.76 4.92 13.77 2.62 13.49 2.62 10.51 4.92 10.23 5.74 8.24 4.31 6.42 6.42 4.31 8.24 5.74 10.23 4.92 10.51 2.62 13.49 2.62 13.77 4.92 15.76 5.74 17.58 4.31 19.69 6.42 18.26 8.24 19.08 10.23Z" fill="url(#ct1)" stroke="#475569" stroke-width="1.05"/><circle cx="12.0" cy="12.0" r="5.1" fill="url(#ct2)" stroke="#1E3A8A" stroke-width="0.95"/><ellipse cx="11.1" cy="9.4" rx="2.5" ry="1.1" fill="#FFFFFF" fill-opacity="0.38"/><circle cx="12.0" cy="12.0" r="2.2" fill="#F8FAFC" stroke="#475569" stroke-width="0.9"/>"##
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

    /// Returns standalone full-color SVG markup for `(pack, self)` in Light mode (`dark_mode = false`).
    ///
    /// [`RailIconPack::AcrobatModel`] returns the precision-authored `48x48` SVG asset directly
    /// (exact `EcclesiaPDF` `pro_tool_icons.rs` pattern); legacy `24x24` packs undergo `84%`
    /// optical viewBox normalization.
    #[must_use]
    pub fn to_svg(self, pack: RailIconPack, fallback_color: &str) -> String {
        self.to_svg_for_mode(pack, fallback_color, false)
    }

    /// Returns standalone full-color SVG markup for `(pack, self)` adapted for Light or Dark mode.
    #[must_use]
    pub fn to_svg_for_mode(
        self,
        pack: RailIconPack,
        _fallback_color: &str,
        dark_mode: bool,
    ) -> String {
        if matches!(pack, RailIconPack::AcrobatModel) {
            return adapt_acrobat_svg_for_mode(PACK_ACROBAT_MODEL_SVGS[self.index()], dark_mode);
        }
        let (vx, vy, vw, vh) = self.normalized_view_box(pack);
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="{vx:.2} {vy:.2} {vw:.2} {vh:.2}" fill="none" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
            self.svg_body(pack)
        )
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI for Light mode (`dark_mode = false`).
    #[must_use]
    pub fn data_uri(self, pack: RailIconPack) -> String {
        self.data_uri_for_mode(pack, false)
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI adapted for Light or Dark mode.
    #[must_use]
    pub fn data_uri_for_mode(self, pack: RailIconPack, dark_mode: bool) -> String {
        const TOTAL: usize = RailIconPack::COUNT * RailIcon::COUNT * 2;
        static CACHE: [OnceLock<String>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let mode_slot = usize::from(dark_mode);
        let slot = (pack.index() * Self::COUNT + self.index()) * 2 + mode_slot;
        CACHE[slot]
            .get_or_init(|| {
                let markup = self.to_svg_for_mode(pack, "currentColor", dark_mode);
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
        self.themed_svg_for_mode(pack, family_idx, false)
    }

    /// Returns standalone SVG markup recolored for built-in theme `family_idx` and Light/Dark mode.
    #[must_use]
    pub fn themed_svg_for_mode(
        self,
        pack: RailIconPack,
        family_idx: usize,
        dark_mode: bool,
    ) -> String {
        let palette = ThemeIconPalette::for_family_index_for_mode(family_idx, dark_mode);
        let base = if matches!(pack, RailIconPack::AcrobatModel) {
            PACK_ACROBAT_MODEL_SVGS[self.index()].to_owned()
        } else {
            self.to_svg(pack, "currentColor")
        };
        let recolored = palette.apply_to_svg(&base, pack);
        if matches!(pack, RailIconPack::AcrobatModel) {
            let moat = if dark_mode { "#161B22" } else { "#FFFFFF" };
            recolored.replace("#FEFEFE", moat)
        } else {
            recolored
        }
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI recolored for built-in theme `family_idx`.
    #[must_use]
    pub fn themed_data_uri(self, pack: RailIconPack, family_idx: usize) -> String {
        self.themed_data_uri_for_mode(pack, family_idx, false)
    }

    /// Cached inline `data:image/svg+xml;base64,...` URI recolored for `family_idx` and Light/Dark mode.
    #[must_use]
    pub fn themed_data_uri_for_mode(
        self,
        pack: RailIconPack,
        family_idx: usize,
        dark_mode: bool,
    ) -> String {
        const FAMILY_COUNT: usize = crate::theme::FAMILIES.len();
        const TOTAL: usize = RailIconPack::COUNT * RailIcon::COUNT * FAMILY_COUNT * 2;
        static THEMED_CACHE: [OnceLock<String>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let fam = family_idx % FAMILY_COUNT;
        let mode_slot = usize::from(dark_mode);
        let slot =
            ((pack.index() * Self::COUNT + self.index()) * FAMILY_COUNT + fam) * 2 + mode_slot;
        THEMED_CACHE[slot]
            .get_or_init(|| {
                let markup = self.themed_svg_for_mode(pack, fam, dark_mode);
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
            rose: "#FF79C6",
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

    /// Luminance-lifted Dark-mode icon palettes paired with each built-in [`crate::theme::FAMILIES`]
    /// entry so every theme-synced icon maintains >= 3.0:1 WCAG 1.4.11 contrast on dark sidebars and
    /// toolbars across all 9 theme families.
    const DARK_ALL: [Self; crate::theme::FAMILIES.len()] = [
        // 0: Ecclesia Cobalt ("ecclesia-neutral")
        Self {
            bright: "#5BA8FF",
            deep: "#4E8CFF",
            soft: "#93B4E8",
            warm: "#FFBC3B",
            warm_deep: "#F59E2D",
            mint: "#34D399",
            mint_deep: "#2CC48D",
            violet: "#A78BFA",
            violet_deep: "#9B7AF5",
            rose: "#FB7185",
            rose_deep: "#F8667E",
        },
        // 1: Dracula ("dracula")
        Self {
            bright: "#BD93F9",
            deep: "#A87BF5",
            soft: "#F58AD0",
            warm: "#FFB86C",
            warm_deep: "#F59E42",
            mint: "#50FA7B",
            mint_deep: "#3EE07A",
            violet: "#FF79C6",
            violet_deep: "#F26AB6",
            rose: "#FF85CB",
            rose_deep: "#F56588",
        },
        // 2: Material ("material")
        Self {
            bright: "#80CBC4",
            deep: "#4DB6AC",
            soft: "#8ED5CF",
            warm: "#FFCB6B",
            warm_deep: "#F5A623",
            mint: "#4DD0E1",
            mint_deep: "#26C6DA",
            violet: "#4DB6AC",
            violet_deep: "#38B2A6",
            rose: "#FF9E64",
            rose_deep: "#F58245",
        },
        // 3: Tokyo Night ("tokyo-night")
        Self {
            bright: "#7AA2F7",
            deep: "#6A91EC",
            soft: "#BB9AF7",
            warm: "#FFA974",
            warm_deep: "#F28B50",
            mint: "#4FD6BE",
            mint_deep: "#2AC3DE",
            violet: "#B495F5",
            violet_deep: "#9D7CD8",
            rose: "#F7768E",
            rose_deep: "#F06782",
        },
        // 4: Catppuccin ("catppuccin")
        Self {
            bright: "#CBA6F7",
            deep: "#B48CF2",
            soft: "#F5C2E7",
            warm: "#FAB387",
            warm_deep: "#F29B5C",
            mint: "#56D0E0",
            mint_deep: "#38BDD0",
            violet: "#E580F5",
            violet_deep: "#D66BE8",
            rose: "#F38BA8",
            rose_deep: "#EC7599",
        },
        // 5: Crimson Slate ("crimson-slate")
        Self {
            bright: "#FB7185",
            deep: "#F46078",
            soft: "#F09CAE",
            warm: "#FF9E64",
            warm_deep: "#F58642",
            mint: "#F472B6",
            mint_deep: "#EC5CA4",
            violet: "#FB6F8C",
            violet_deep: "#F25B78",
            rose: "#FDA4AF",
            rose_deep: "#F46B84",
        },
        // 6: Paper Typst ("paper-typst")
        Self {
            bright: "#38BDF8",
            deep: "#2EA8E6",
            soft: "#8CC8E8",
            warm: "#22D3EE",
            warm_deep: "#1EC2DE",
            mint: "#2DD4BF",
            mint_deep: "#24C2B0",
            violet: "#56B4F5",
            violet_deep: "#429EE8",
            rose: "#6EA8FE",
            rose_deep: "#5A94F5",
        },
        // 7: Forest Pine ("forest-pine")
        Self {
            bright: "#34D399",
            deep: "#2AC089",
            soft: "#82D1AC",
            warm: "#FBBF24",
            warm_deep: "#EEA422",
            mint: "#2DD4BF",
            mint_deep: "#26C0AE",
            violet: "#3ED69E",
            violet_deep: "#2EC28D",
            rose: "#A3E635",
            rose_deep: "#8ED42A",
        },
        // 8: Amethyst Dusk ("amethyst-dusk")
        Self {
            bright: "#C084FC",
            deep: "#AC72F5",
            soft: "#D5B4F5",
            warm: "#F472B6",
            warm_deep: "#EB5DA6",
            mint: "#A78BFA",
            mint_deep: "#9678F2",
            violet: "#D09CFF",
            violet_deep: "#B882FA",
            rose: "#FB7185",
            rose_deep: "#F4627B",
        },
    ];

    const fn for_family_index_for_mode(idx: usize, dark_mode: bool) -> Self {
        let table = if dark_mode {
            &Self::DARK_ALL
        } else {
            &Self::ALL
        };
        table[idx % table.len()]
    }

    #[cfg(test)]
    const fn all_colors(self) -> [(&'static str, &'static str); 11] {
        [
            ("bright", self.bright),
            ("deep", self.deep),
            ("soft", self.soft),
            ("warm", self.warm),
            ("warm_deep", self.warm_deep),
            ("mint", self.mint),
            ("mint_deep", self.mint_deep),
            ("violet", self.violet),
            ("violet_deep", self.violet_deep),
            ("rose", self.rose),
            ("rose_deep", self.rose_deep),
        ]
    }

    fn apply_to_svg(self, base_svg: &str, pack: RailIconPack) -> String {
        // Use simultaneous placeholder tokens so sequential hex swaps never collide.
        let pairs: &[(&str, &str)] = match pack {
            RailIconPack::AcrobatModel => &[
                ("#2584EA", self.bright),
                ("#2E8CEB", self.bright),
                ("#6874E8", self.deep),
                ("#6B77E8", self.deep),
                ("#D46D0B", self.warm),
                ("#E5821A", self.warm),
                ("#E0821B", self.warm),
                ("#E29E10", self.warm),
                ("#E2B319", self.warm),
                ("#C47F05", self.warm_deep),
                ("#B87404", self.warm_deep),
                ("#D9A310", self.warm_deep),
                ("#3FA318", self.mint),
                ("#67C52E", self.mint),
                ("#179A94", self.mint),
                ("#8B57E6", self.violet),
                ("#DE359B", self.rose),
                ("#E04444", self.rose_deep),
            ],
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
            RailIconPack::ClassicTactileAero => &[
                ("#60A5FA", self.bright),
                ("#38BDF8", self.bright),
                ("#3B82F6", self.bright),
                ("#2563EB", self.bright),
                ("#93C5FD", self.soft),
                ("#BAE6FD", self.soft),
                ("#1D4ED8", self.deep),
                ("#1249B5", self.deep),
                ("#0284C7", self.deep),
                ("#0369A1", self.mint_deep),
                ("#1E3A8A", self.deep),
                ("#1E40AF", self.deep),
                ("#0E3484", self.deep),
                ("#F7CB46", self.warm),
                ("#FBBF24", self.warm),
                ("#F59E0B", self.warm),
                ("#EAB308", self.warm),
                ("#F97316", self.warm),
                ("#DE9B18", self.warm_deep),
                ("#D99314", self.warm_deep),
                ("#C2410C", self.warm_deep),
                ("#16A34A", self.mint),
                ("#22C55E", self.mint),
                ("#2DD4BF", self.mint),
                ("#15803D", self.mint_deep),
                ("#0F766E", self.mint_deep),
                ("#EF4444", self.rose),
                ("#DC2626", self.rose_deep),
                ("#991B1B", self.rose_deep),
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

/// Adapts any Adobe Acrobat 2026 v2 (`48x48` pastel duotone) SVG for crisp Light or Dark mode
/// contrast: resolves surface-knockout badge moats (`#FEFEFE` -> `#FFFFFF` / `#161B22`), elevates
/// hues cleanly for dark surfaces, and adapts the search-lens reflection arc (`#B87404` -> `#FDE68A`).
#[must_use]
pub fn adapt_acrobat_svg_for_mode(base_svg: &str, dark_mode: bool) -> String {
    if !dark_mode {
        return base_svg.replace("#FEFEFE", "#FFFFFF");
    }
    const DARK_PAIRS: &[(&str, &str)] = &[
        ("#FEFEFE", "#161B22"),
        ("#B87404", "#FDE68A"),
        ("#C47F05", "#F2B824"),
        ("#E29E10", "#F2B824"),
        ("#D9A310", "#F2B824"),
        ("#E2B319", "#F2B824"),
        ("#D46D0B", "#F0922B"),
        ("#E5821A", "#F0922B"),
        ("#E0821B", "#F0922B"),
        ("#3FA318", "#67C52E"),
        ("#179A94", "#26B8B0"),
        ("#2584EA", "#4EA1FF"),
        ("#2E8CEB", "#4EA1FF"),
        ("#6874E8", "#818CF8"),
        ("#6B77E8", "#818CF8"),
        ("#8B57E6", "#A77BF6"),
        ("#DE359B", "#F058B4"),
        ("#E04444", "#F45B5B"),
    ];
    let mut staged = base_svg.to_owned();
    for (i, &(src, _)) in DARK_PAIRS.iter().enumerate() {
        staged = staged.replace(src, &format!("__DARK_SLOT_{i:02}__"));
    }
    for (i, &(_, dst)) in DARK_PAIRS.iter().enumerate() {
        staged = staged.replace(&format!("__DARK_SLOT_{i:02}__"), dst);
    }
    staged
}

/// Recolors any Adobe Acrobat 2026 v2 (`48x48` pastel duotone) SVG into the palette of built-in
/// theme `family_idx`, adapting surface-knockout badge moats for Light or Dark mode.
#[must_use]
pub(crate) fn apply_acrobat_theme_palette_for_mode(
    base_svg: &str,
    family_idx: usize,
    dark_mode: bool,
) -> String {
    let recolored = ThemeIconPalette::for_family_index_for_mode(family_idx, dark_mode)
        .apply_to_svg(base_svg, RailIconPack::AcrobatModel);
    let moat = if dark_mode { "#161B22" } else { "#FFFFFF" };
    recolored.replace("#FEFEFE", moat)
}

/// Renders `icon` from `pack` at `size_px` preserving its vivid multi-color vector palette (or
/// dynamically recoloring to the active theme family when [`crate::icons::icons_follow_theme`] is enabled).
pub fn rail_icon_view(icon: RailIcon, pack: RailIconPack, size_px: f32) -> impl IntoElement {
    svg(move || {
        let _ = nsh_base::theme();
        let is_dark = nsh_core::prelude::dark();
        if crate::icons::icons_follow_theme() {
            icon.themed_data_uri_for_mode(pack, active_theme_family_index(), is_dark)
        } else {
            icon.data_uri_for_mode(pack, is_dark)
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
        let is_dark = nsh_core::prelude::dark();
        let p = pack();
        if crate::icons::icons_follow_theme() {
            icon.themed_data_uri_for_mode(p, active_theme_family_index(), is_dark)
        } else {
            icon.data_uri_for_mode(p, is_dark)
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
        let _ = nsh_base::theme();
        let is_dark = nsh_core::prelude::dark();
        let p = pack();
        if sync_with_theme() {
            icon.themed_data_uri_for_mode(p, family_idx(), is_dark)
        } else {
            icon.data_uri_for_mode(p, is_dark)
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
    fn all_five_rail_icon_packs_round_trip_and_render_colorful_svgs() {
        assert_eq!(RailIconPack::default(), RailIconPack::AcrobatModel);
        for pack in RailIconPack::ALL {
            assert_eq!(RailIconPack::from_id(pack.id()), Some(pack));
        }
        for alias in [
            "0",
            "5",
            "05",
            "acrobat",
            "acrobat_2026",
            "acrobat-2026",
            "acrobat_v2",
            "acrobat_model",
            "ecclesia_model",
        ] {
            assert_eq!(
                RailIconPack::from_id(alias),
                Some(RailIconPack::AcrobatModel),
                "alias {alias:?} must parse as AcrobatModel"
            );
        }
        for alias in [
            "4",
            "04",
            "classic_tactile",
            "classic-tactile",
            "aero",
            "silk",
        ] {
            assert_eq!(
                RailIconPack::from_id(alias),
                Some(RailIconPack::ClassicTactileAero),
                "alias {alias:?} must parse as ClassicTactileAero"
            );
        }

        for icon in RailIcon::ALL {
            let mut pack_uris = HashSet::new();
            for pack in RailIconPack::ALL {
                let uri = icon.data_uri(pack);
                assert!(uri.starts_with("data:image/svg+xml;base64,"));
                if matches!(
                    pack,
                    RailIconPack::AcrobatModel
                        | RailIconPack::SculptedGlyphs
                        | RailIconPack::ClassicTactileAero
                ) {
                    assert!(!pack_uris.contains(&uri));
                }
                pack_uris.insert(uri);

                let markup = icon.to_svg(pack, "currentColor");
                if matches!(pack, RailIconPack::AcrobatModel) {
                    assert!(
                        markup.contains(r#"viewBox="0 0 48 48""#),
                        "AcrobatModel rail icon {icon:?} must use exact 48x48 viewBox"
                    );
                }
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

    #[test]
    fn acrobat_model_rail_icons_adapt_cleanly_to_light_and_dark_modes_with_transparent_cutouts() {
        for icon in RailIcon::ALL {
            let light_svg = icon.to_svg_for_mode(RailIconPack::AcrobatModel, "currentColor", false);
            let dark_svg = icon.to_svg_for_mode(RailIconPack::AcrobatModel, "currentColor", true);
            assert!(
                !light_svg.contains("#FEFEFE") && !dark_svg.contains("#FEFEFE"),
                "{icon:?} leaked unresolved moat placeholder #FEFEFE"
            );
            assert!(
                !dark_svg.contains("__DARK_SLOT_"),
                "{icon:?} leaked dark-mode placeholder"
            );
            assert_ne!(
                light_svg, dark_svg,
                "AcrobatModel {icon:?} must adapt hues/moats between Light and Dark mode"
            );
            for (mode_name, markup) in [("light", &light_svg), ("dark", &dark_svg)] {
                let raster = nsh_core::svg::rasterize(markup.as_bytes(), 64).unwrap_or_else(|e| {
                    panic!("AcrobatModel {icon:?} ({mode_name}) failed rasterize: {e}")
                });
                let visible = raster
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] > 24)
                    .count();
                assert!(
                    visible > 120,
                    "AcrobatModel {icon:?} ({mode_name}) rendered too few pixels ({visible})"
                );
            }
        }

        // Verify true transparent cutouts (alpha == 0) in Settings gear hole, Home door,
        // Explorer inner card, and Workspaces front pane (never solid white blobs in Dark mode!).
        let check_transparent = |icon: RailIcon, x_48: f32, y_48: f32, part: &str| {
            let dark_svg = icon.to_svg_for_mode(RailIconPack::AcrobatModel, "currentColor", true);
            let raster = nsh_core::svg::rasterize(dark_svg.as_bytes(), 96)
                .unwrap_or_else(|e| panic!("{icon:?} rasterize failed: {e}"));
            let px_x = ((x_48 / 48.0) * raster.width as f32) as usize;
            let px_y = ((y_48 / 48.0) * raster.height as f32) as usize;
            let idx = (px_y * raster.width as usize + px_x) * 4;
            let rgba = &raster.pixels[idx..idx + 4];
            assert_eq!(
                rgba[3], 0,
                "{icon:?} {part} at ({x_48}, {y_48}) must be genuinely transparent in Dark mode, got RGBA {rgba:?}"
            );
        };
        check_transparent(RailIcon::Settings, 24.0, 24.0, "gear center hole");
        check_transparent(RailIcon::Home, 24.0, 34.0, "door cutout");
        check_transparent(RailIcon::Explorer, 31.0, 31.0, "inner folder card");
        check_transparent(RailIcon::Workspaces, 31.0, 26.5, "front window body");
        check_transparent(RailIcon::Sessions, 24.0, 27.5, "archive drawer pull");

        // Verify Search icon has a visible dark-gold lens arc in Light mode (never invisible white)
        // and a warm luminous gold arc in Dark mode.
        let search_light =
            RailIcon::Search.to_svg_for_mode(RailIconPack::AcrobatModel, "currentColor", false);
        let search_dark =
            RailIcon::Search.to_svg_for_mode(RailIconPack::AcrobatModel, "currentColor", true);
        assert!(
            !search_light.contains("#FFFFFF"),
            "Light-mode Search icon must not draw an invisible white arc"
        );
        assert!(
            search_light.contains("#C47F05") && search_light.contains("#B87404"),
            "Light-mode Search icon must use WCAG-crisp amber gold & visible lens arc"
        );
        assert!(
            search_dark.contains("#F2B824") && search_dark.contains("#FDE68A"),
            "Dark-mode Search icon must use luminous gold & warm highlight arc"
        );
    }

    fn hex_luminance(hex: &str) -> f64 {
        let hex = hex.strip_prefix('#').expect("hex color");
        let ch = |range: std::ops::Range<usize>| {
            let v = f64::from(u8::from_str_radix(&hex[range], 16).expect("hex byte")) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(0..2) + 0.7152 * ch(2..4) + 0.0722 * ch(4..6)
    }

    fn hex_contrast(a: &str, b: &str) -> f64 {
        let la = hex_luminance(a);
        let lb = hex_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn dark_mode_theme_icon_palettes_meet_wcag_non_text_contrast_across_all_families() {
        let dark_surfaces = ["#21222C", "#1A1A1A", "#16161E", "#181825", "#282A36"];
        for (fam_idx, family) in crate::theme::FAMILIES.iter().enumerate() {
            let palette = ThemeIconPalette::for_family_index_for_mode(fam_idx, true);
            for (slot, color) in palette.all_colors() {
                for surface in dark_surfaces {
                    let ratio = hex_contrast(color, surface);
                    assert!(
                        ratio >= 3.0,
                        "Dark ThemeIconPalette {} slot `{slot}` ({color}) on {surface} contrast {ratio:.2}:1 < 3.0:1",
                        family.id
                    );
                }
            }
            for icon in [RailIcon::Home, RailIcon::Explorer, RailIcon::Workspaces] {
                let light_svg =
                    icon.themed_svg_for_mode(RailIconPack::AcrobatModel, fam_idx, false);
                let dark_svg = icon.themed_svg_for_mode(RailIconPack::AcrobatModel, fam_idx, true);
                assert_ne!(
                    light_svg, dark_svg,
                    "Dark-mode themed SVG for {icon:?} must lift luminance for {}",
                    family.id
                );
                assert!(
                    !dark_svg.contains("#FEFEFE") && !dark_svg.contains("__THEME_SLOT_"),
                    "Dark-mode themed SVG for {icon:?} leaked placeholders for {}",
                    family.id
                );
                let drawing = nsh_core::svg::drawing(&dark_svg).unwrap_or_else(|e| {
                    panic!(
                        "Dark-mode themed SVG for {icon:?} failed for {}: {e}",
                        family.id
                    )
                });
                assert!(!drawing.ops.is_empty());
            }
        }
    }
}
