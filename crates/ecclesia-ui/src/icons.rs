//! Unified monochrome Lucide-style SVG icon family (`DESIGN.md` §1) with EcclesiaPDF-grade
//! optical viewBox normalization.
//!
//! Every SVG `viewBox` is optically normalized to a uniform `82%` visual ink span centered on
//! its rendered pixels (mirroring `EcclesiaPDF`'s `normalize_toolbar_icons` pipeline) and cached
//! once per icon so toolbar, rail, and chrome glyphs have identical perceived weight and zero
//! per-frame base64 allocation.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use nsh_core::prelude::*;

/// Process-wide flag controlled by **Settings -> Appearance -> Sync Icon Colors with Active Theme**.
static ICONS_FOLLOW_THEME: AtomicBool = AtomicBool::new(false);

/// Enables or disables dynamic theme-accent coloring across monochrome chrome/toolbar/panel icons.
pub fn set_icons_follow_theme(enabled: bool) {
    ICONS_FOLLOW_THEME.store(enabled, Ordering::Relaxed);
}

/// Returns `true` when monochrome chrome, toolbar, and workspace icons should follow `theme().primary`.
#[must_use]
pub fn icons_follow_theme() -> bool {
    ICONS_FOLLOW_THEME.load(Ordering::Relaxed)
}

/// Reactive color helper subscribing to `nsh_base::theme()` and returning `theme().primary` when
/// [`icons_follow_theme`] is enabled, or `theme().foreground` otherwise.
#[must_use]
pub fn icon_theme_tint() -> nsh_core::element::AdaptiveColor {
    let current = nsh_base::theme();
    if icons_follow_theme() {
        current.primary
    } else {
        current.foreground
    }
}

/// Target optical ink coverage ratio inside each square SVG viewport (matches EcclesiaPDF `82%`).
pub const OPTICAL_INK_FILL_RATIO: f32 = 0.82;

/// Default toolbar icon glyph size in logical points.
pub const DEFAULT_TOOLBAR_ICON_SIZE_PX: f32 = 20.0;
/// Minimum user-configurable toolbar icon glyph size in logical points.
pub const MIN_TOOLBAR_ICON_SIZE_PX: f32 = 14.0;
/// Maximum user-configurable toolbar icon glyph size in logical points.
pub const MAX_TOOLBAR_ICON_SIZE_PX: f32 = 36.0;

/// Default left-rail / sidebar icon glyph size in logical points.
pub const DEFAULT_SIDEBAR_ICON_SIZE_PX: f32 = 20.0;
/// Minimum user-configurable sidebar icon glyph size in logical points.
pub const MIN_SIDEBAR_ICON_SIZE_PX: f32 = 14.0;
/// Maximum user-configurable sidebar icon glyph size in logical points.
pub const MAX_SIDEBAR_ICON_SIZE_PX: f32 = 36.0;

/// Clamps an optional icon size setting into `[min, max]`, falling back to `default`.
#[must_use]
pub fn clamp_icon_size(value: Option<f32>, default: f32, min: f32, max: f32) -> f32 {
    value
        .filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

/// Every chrome icon used across Ecclesia Editor's Vivaldi-inspired shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    /// File Explorer panel.
    Folder,
    /// Workspaces / Window panel.
    Layers,
    /// Persistent Buffer Notes panel.
    FileText,
    /// Search & Replace panel.
    Search,
    /// Git & Multi-Forge Source Control panel.
    GitBranch,
    /// Native Typst Studio panel.
    BookOpen,
    /// Outline & Bookmarks panel.
    Bookmark,
    /// Diagnostics & Tests panel.
    AlertTriangle,
    /// Sessions & Auto-Backups panel.
    Archive,
    /// Integrated Terminal toggle.
    Terminal,
    /// Settings gear.
    Settings,
    /// Break Mode pause icon.
    Pause,
    /// Panel toggle sidebar icon.
    PanelLeft,
    /// Tab Tiling layout icon.
    LayoutGrid,
    /// Plus / New tab or note.
    Plus,
    /// Close tab or panel.
    Close,
    /// Quick Commands lightning bolt.
    Zap,
    /// Sun / Theme toggle.
    Sun,
    /// Moon / Dark mode.
    Moon,
    /// Trash / Recently closed.
    Trash,
    /// Pin tab.
    Pin,
    /// Chevron down.
    ChevronDown,
    /// Home / Start Page dashboard.
    Home,
    /// Security / Workspace Trust shield.
    Shield,
    /// Encrypted note / Portable Vault lock.
    Lock,
    /// Input mode / Keyboard profile.
    Keyboard,
    /// Math symbols (`Σ`).
    Sigma,
    /// Templates gallery.
    Sparkles,
    /// Fonts explorer.
    Type,
    /// Export hub.
    Download,
    /// Recompile / refresh.
    RefreshCw,
    /// Zoom in preview.
    ZoomIn,
    /// Zoom out preview.
    ZoomOut,
    /// Fit width / full view.
    Maximize,
    /// Command docs & completions.
    Code,
    /// Format document via typstyle.
    Wand,
    /// Packages & imports.
    Package,
    /// Metrics & diagnostics.
    FileCheck,
    /// Document outline.
    ListTree,
    /// Slide preview mode.
    Presentation,
    /// Preview reading-theme / background palette switcher.
    Palette,
    /// Insert date, time, and ISO week number clock icon.
    Clock,
}

impl Icon {
    /// Returns the SVG path body (`viewBox="0 0 24 24"`, `stroke-width="1.8"`).
    #[must_use]
    pub const fn svg_paths(self) -> &'static str {
        match self {
            Self::Folder => {
                r#"<path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.93a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z"/>"#
            }
            Self::Layers => {
                r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
            }
            Self::FileText => {
                r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#
            }
            Self::Search => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#,
            Self::GitBranch => {
                r#"<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
            }
            Self::BookOpen => {
                r#"<path d="M12 7v14"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/>"#
            }
            Self::Bookmark => r#"<path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/>"#,
            Self::AlertTriangle => {
                r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
            }
            Self::Archive => {
                r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#
            }
            Self::Terminal => {
                r#"<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>"#
            }
            Self::Settings => {
                r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/>"#
            }
            Self::Pause => {
                r#"<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>"#
            }
            Self::PanelLeft => {
                r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#
            }
            Self::LayoutGrid => {
                r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#
            }
            Self::Plus => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
            Self::Close => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
            Self::Zap => {
                r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#
            }
            Self::Sun => {
                r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#
            }
            Self::Moon => r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#,
            Self::Trash => {
                r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#
            }
            Self::Pin => {
                r#"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#
            }
            Self::ChevronDown => r#"<path d="m6 9 6 6 6-6"/>"#,
            Self::Home => {
                r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#
            }
            Self::Shield => {
                r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#
            }
            Self::Lock => {
                r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
            }
            Self::Keyboard => {
                r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.001"/><path d="M10 8h.001"/><path d="M14 8h.001"/><path d="M18 8h.001"/><path d="M8 12h.001"/><path d="M12 12h.001"/><path d="M16 12h.001"/><path d="M7 16h10"/>"#
            }
            Self::Sigma => {
                r#"<path d="M18 7V5a1 1 0 0 0-1-1H6.5a.5.5 0 0 0-.4.8l4.5 6a2 2 0 0 1 0 2.4l-4.5 6a.5.5 0 0 0 .4.8H17a1 1 0 0 0 1-1v-2"/>"#
            }
            Self::Sparkles => {
                r#"<path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/><path d="M20 3v4"/><path d="M22 5h-4"/><path d="M4 17v2"/><path d="M5 18H3"/>"#
            }
            Self::Type => {
                r#"<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>"#
            }
            Self::Download => {
                r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>"#
            }
            Self::RefreshCw => {
                r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
            }
            Self::ZoomIn => {
                r#"<circle cx="11" cy="11" r="8"/><line x1="21" x2="16.65" y1="21" y2="16.65"/><line x1="11" x2="11" y1="8" y2="14"/><line x1="8" x2="14" y1="11" y2="11"/>"#
            }
            Self::ZoomOut => {
                r#"<circle cx="11" cy="11" r="8"/><line x1="21" x2="16.65" y1="21" y2="16.65"/><line x1="8" x2="14" y1="11" y2="11"/>"#
            }
            Self::Maximize => {
                r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
            }
            Self::Code => {
                r#"<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>"#
            }
            Self::Wand => {
                r#"<path d="m21.64 3.64-1.28-1.28a1.21 1.21 0 0 0-1.72 0L2.36 18.64a1.21 1.21 0 0 0 0 1.72l1.28 1.28a1.2 1.2 0 0 0 1.72 0L21.64 5.36a1.2 1.2 0 0 0 0-1.72"/><path d="m14 7 3 3"/><path d="M5 6v4"/><path d="M19 14v4"/><path d="M10 2v2"/><path d="M7 8H3"/><path d="M21 16h-4"/><path d="M11 3H9"/>"#
            }
            Self::Package => {
                r#"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><path d="m3.3 7 7.703 4.734a2 2 0 0 0 1.994 0L20.7 7"/><path d="m7.5 4.27 9 5.15"/>"#
            }
            Self::FileCheck => {
                r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="m9 15 2 2 4-4"/>"#
            }
            Self::ListTree => {
                r#"<path d="M21 12h-8"/><path d="M21 6H8"/><path d="M21 18h-8"/><path d="M3 6v4c0 1.1.9 2 2 2h3"/><path d="M3 10v6c0 1.1.9 2 2 2h3"/>"#
            }
            Self::Presentation => {
                r#"<path d="M2 3h20"/><path d="M21 3v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V3"/><path d="m7 21 5-5 5 5"/>"#
            }
            Self::Palette => {
                r#"<circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/>"#
            }
            Self::Clock => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>"#,
        }
    }

    /// Stable dense index (`0..Self::COUNT`) for per-icon static caches.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Folder => 0,
            Self::Layers => 1,
            Self::FileText => 2,
            Self::Search => 3,
            Self::GitBranch => 4,
            Self::BookOpen => 5,
            Self::Bookmark => 6,
            Self::AlertTriangle => 7,
            Self::Archive => 8,
            Self::Terminal => 9,
            Self::Settings => 10,
            Self::Pause => 11,
            Self::PanelLeft => 12,
            Self::LayoutGrid => 13,
            Self::Plus => 14,
            Self::Close => 15,
            Self::Zap => 16,
            Self::Sun => 17,
            Self::Moon => 18,
            Self::Trash => 19,
            Self::Pin => 20,
            Self::ChevronDown => 21,
            Self::Home => 22,
            Self::Shield => 23,
            Self::Lock => 24,
            Self::Keyboard => 25,
            Self::Sigma => 26,
            Self::Sparkles => 27,
            Self::Type => 28,
            Self::Download => 29,
            Self::RefreshCw => 30,
            Self::ZoomIn => 31,
            Self::ZoomOut => 32,
            Self::Maximize => 33,
            Self::Code => 34,
            Self::Wand => 35,
            Self::Package => 36,
            Self::FileCheck => 37,
            Self::ListTree => 38,
            Self::Presentation => 39,
            Self::Palette => 40,
            Self::Clock => 41,
        }
    }

    /// Total number of icons in [`Icon`].
    pub const COUNT: usize = 42;

    /// Computes and caches the optically normalized square `viewBox` (`(x, y, side, side)`) so
    /// this icon's rendered ink fills an exact [`OPTICAL_INK_FILL_RATIO`] (`82%`) span centered in
    /// the viewport, matching EcclesiaPDF's toolbar icon normalization.
    #[must_use]
    pub fn normalized_view_box(self) -> (f32, f32, f32, f32) {
        static CACHE: [OnceLock<(f32, f32, f32, f32)>; Icon::COUNT] =
            [const { OnceLock::new() }; Icon::COUNT];
        *CACHE[self.index()].get_or_init(|| {
            let raw_svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
                self.svg_paths()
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
            let side = (ink_w.max(ink_h) / OPTICAL_INK_FILL_RATIO).clamp(8.0, 32.0);
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;
            (cx - side * 0.5, cy - side * 0.5, side, side)
        })
    }

    /// Returns a complete optically normalized standalone SVG markup string for this icon.
    #[must_use]
    pub fn to_svg(self, stroke: &str) -> String {
        let (vx, vy, vw, vh) = self.normalized_view_box();
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="{vx:.2} {vy:.2} {vw:.2} {vh:.2}" fill="none" stroke="{stroke}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
            self.svg_paths()
        )
    }

    /// Encodes the optically normalized icon as an inline `data:image/svg+xml;base64,...` URI.
    ///
    /// Caches `"currentColor"` URIs statically per icon for zero-allocation UI redraws.
    #[must_use]
    pub fn data_uri(self, stroke: &str) -> String {
        if stroke == "currentColor" {
            static CURRENT_COLOR_CACHE: [OnceLock<String>; Icon::COUNT] =
                [const { OnceLock::new() }; Icon::COUNT];
            return CURRENT_COLOR_CACHE[self.index()]
                .get_or_init(|| encode_svg_uri(&self.to_svg("currentColor")))
                .clone();
        }
        encode_svg_uri(&self.to_svg(stroke))
    }
}

fn encode_svg_uri(markup: &str) -> String {
    use base64::Engine as _;
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(markup.as_bytes())
    )
}

/// Renders an [`Icon`] at `size_px` using `currentColor` / theme foreground tint.
///
/// Passes a `data:image/svg+xml;base64,...` URI so NSH's `ImageSource::inline()` decodes the
/// vector paths into a native `Drawing` tinted by `.text_color(...)`.
pub fn icon_view(icon: Icon, size_px: f32) -> impl IntoElement {
    svg(icon.data_uri("currentColor"))
        .w(px(size_px))
        .h(px(size_px))
        .text_color(icon_theme_tint)
}

/// Renders an [`Icon`] whose width and height reactively follow `size_px` (e.g. user-adjustable
/// Typst sidebar & preview toolbar icons).
pub fn icon_view_sized(icon: Icon, size_px: impl Fn() -> f32 + Copy + 'static) -> impl IntoElement {
    svg(icon.data_uri("currentColor"))
        .w(move || px(size_px()))
        .h(move || px(size_px()))
        .text_color(icon_theme_tint)
}

/// Renders an [`Icon`] at `size_px` with a reactive foreground tint color (used e.g. for white
/// glyphs over `#E81123` red close-button hover backgrounds).
pub fn icon_view_tinted(
    icon: Icon,
    size_px: f32,
    tint: impl Fn() -> nsh_core::element::AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    svg(icon.data_uri("currentColor"))
        .w(px(size_px))
        .h(px(size_px))
        .text_color(tint)
}

/// Standalone SVG markup for the bold rounded-cap downward chevron used inside the compact
/// top-right titlebar Tab List dropdown trigger.
#[must_use]
pub fn bold_chevron_down_svg(stroke: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{stroke}" stroke-width="2.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5 8.5L12 15.5L19 8.5"/></svg>"#
    )
}

/// Renders the bold rounded-cap downward chevron vector at `size_px` with reactive `tint` color.
pub fn bold_chevron_down_view(
    size_px: f32,
    tint: impl Fn() -> nsh_core::element::AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    static URI: OnceLock<String> = OnceLock::new();
    let uri = URI.get_or_init(|| encode_svg_uri(&bold_chevron_down_svg("currentColor")));
    svg(uri.as_str())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink(0.0)
        .text_color(tint)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ICONS: &[Icon] = &[
        Icon::Folder,
        Icon::Layers,
        Icon::FileText,
        Icon::Search,
        Icon::GitBranch,
        Icon::BookOpen,
        Icon::Bookmark,
        Icon::AlertTriangle,
        Icon::Archive,
        Icon::Terminal,
        Icon::Settings,
        Icon::Pause,
        Icon::PanelLeft,
        Icon::LayoutGrid,
        Icon::Plus,
        Icon::Close,
        Icon::Zap,
        Icon::Sun,
        Icon::Moon,
        Icon::Trash,
        Icon::Pin,
        Icon::ChevronDown,
        Icon::Home,
        Icon::Shield,
        Icon::Lock,
        Icon::Keyboard,
        Icon::Sigma,
        Icon::Sparkles,
        Icon::Type,
        Icon::Download,
        Icon::RefreshCw,
        Icon::ZoomIn,
        Icon::ZoomOut,
        Icon::Maximize,
        Icon::Code,
        Icon::Wand,
        Icon::Package,
        Icon::FileCheck,
        Icon::ListTree,
        Icon::Presentation,
        Icon::Palette,
        Icon::Clock,
    ];

    #[test]
    fn every_icon_svg_parses_and_renders_visible_pixels() {
        for &icon in ALL_ICONS {
            let uri = icon.data_uri("currentColor");
            let inline_src = nsh_core::ImageSource {
                uri: uri.as_str().into(),
                size: None,
                scales: nsh_core::ImageScales::NONE,
                data: None,
            }
            .inline();
            assert!(
                inline_src.data.is_some(),
                "icon {icon:?} data_uri did not inline into NSH ImageSource bytes"
            );

            let markup = icon.to_svg("currentColor");
            let drawing = nsh_core::svg::drawing(&markup)
                .unwrap_or_else(|e| panic!("icon {icon:?} failed svg::drawing: {e}"));
            assert!(
                drawing.ops.len() > 3,
                "icon {icon:?} produced empty drawing ops: {}",
                drawing.ops.len()
            );
            let raster = nsh_core::svg::rasterize(icon.to_svg("#ffffff").as_bytes(), 32)
                .unwrap_or_else(|e| panic!("icon {icon:?} failed rasterize: {e}"));
            let visible_pixels = raster
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(
                visible_pixels > 10,
                "icon {icon:?} rendered almost blank ({visible_pixels} visible pixels)"
            );
        }
    }

    #[test]
    fn bold_chevron_down_svg_parses_and_renders_bold_visible_pixels() {
        let markup = bold_chevron_down_svg("#ffffff");
        let drawing = nsh_core::svg::drawing(&markup).expect("bold chevron svg::drawing");
        assert!(drawing.ops.len() > 3);
        let raster =
            nsh_core::svg::rasterize(markup.as_bytes(), 32).expect("bold chevron svg::rasterize");
        let visible_pixels = raster
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 128)
            .count();
        assert!(
            visible_pixels > 40,
            "bold chevron should render substantial crisp stroke area, got {visible_pixels}"
        );
    }
}
