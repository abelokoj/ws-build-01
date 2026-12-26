//! Persistent user settings stored locally at `.ecclesia/settings.json`.
//!
//! Includes explicit path overrides for system-installed `typst` and `tinymist` binaries when
//! they are not on the user's `PATH` (or when the user prefers a specific build).

use std::fs;
use std::path::{Path, PathBuf};

use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::icons::ToolbarIconStyle;
use ecclesia_ui::rail_icons::RailIconPack;
pub use ecclesia_ui::ui_scale::{
    DEFAULT_UI_FONT_SIZE_PX, DEFAULT_UI_ZOOM_PCT, MAX_UI_FONT_SIZE_PX, MAX_UI_ZOOM_PCT,
    MIN_UI_FONT_SIZE_PX, MIN_UI_ZOOM_PCT, UI_FONT_SIZE_STEP_PX, UI_ZOOM_STEP_PCT,
    clamp_ui_font_size_px, clamp_ui_zoom_pct,
};
use nsh_base::editor::EditorScrollBeyond;
use serde::{Deserialize, Serialize};

pub use crate::cursor_motion::{
    CURSOR_SPEED_PCT_DEFAULT, CURSOR_SPEED_PCT_MAX, CURSOR_SPEED_PCT_MIN, CURSOR_SPEED_PCT_STEP,
    clamp_cursor_speed_pct,
};
use crate::datetime_insert::{DEFAULT_DATETIME_FORMAT, SavedDateTimePreset};

/// Minimum user-selectable size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_MIN: u16 = 12;
/// Maximum user-selectable size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_MAX: u16 = 36;
/// Default size (in px) for Typst sidebar & math symbol icons.
pub const TYPST_ICON_SIZE_DEFAULT: u16 = 20;
/// Increment/decrement step (in px) for Typst icon size controls.
pub const TYPST_ICON_SIZE_STEP: u16 = 2;

/// Minimum user-selectable size (in px) for filetype icons shown on opened file tabs.
pub const TAB_ICON_SIZE_MIN: u16 = 12;
/// Maximum user-selectable size (in px) for filetype icons shown on opened file tabs.
pub const TAB_ICON_SIZE_MAX: u16 = 32;
/// Default size (in px) for filetype icons shown on opened file tabs (matches the Home icon).
pub const TAB_ICON_SIZE_DEFAULT: u16 = TYPST_ICON_SIZE_DEFAULT;
/// Increment/decrement step (in px) for open-tab filetype icon size controls.
pub const TAB_ICON_SIZE_STEP: u16 = 2;

/// Minimum user-selectable icon size (in px) for Home / Start Page items.
pub const START_PAGE_ICON_SIZE_MIN: u16 = 14;
/// Maximum user-selectable icon size (in px) for Home / Start Page items.
pub const START_PAGE_ICON_SIZE_MAX: u16 = 40;
/// Default icon size (in px) for Home / Start Page items (+30% over previous 18px).
pub const START_PAGE_ICON_SIZE_DEFAULT: u16 = 24;
/// Increment/decrement step (in px) for Home / Start Page icon size controls.
pub const START_PAGE_ICON_SIZE_STEP: u16 = 2;

/// Minimum user-selectable font size (in px) for Home / Start Page items.
pub const START_PAGE_FONT_SIZE_MIN: u16 = 11;
/// Maximum user-selectable font size (in px) for Home / Start Page items.
pub const START_PAGE_FONT_SIZE_MAX: u16 = 26;
/// Default font size (in px) for Home / Start Page items (+30% over previous 12.5px).
pub const START_PAGE_FONT_SIZE_DEFAULT: u16 = 16;
/// Increment/decrement step (in px) for Home / Start Page font size controls.
pub const START_PAGE_FONT_SIZE_STEP: u16 = 1;

/// Minimum user-selectable box size (in px) for left Typst Studio math symbol tiles.
pub const TYPST_SYMBOL_BOX_SIZE_MIN: u16 = 42;
/// Maximum user-selectable box size (in px) for left Typst Studio math symbol tiles.
pub const TYPST_SYMBOL_BOX_SIZE_MAX: u16 = 128;
/// Default box size (in px) for left Typst Studio math symbol tiles.
pub const TYPST_SYMBOL_BOX_SIZE_DEFAULT: u16 = 64;
/// Step size (in px) per keyboard or mouse wheel notch when zooming Typst Studio symbol boxes.
pub const TYPST_SYMBOL_BOX_SIZE_STEP: u16 = 6;

/// Minimum user-selectable glyph fill percentage inside each Typst Studio symbol box.
pub const TYPST_SYMBOL_FILL_PCT_MIN: u16 = 50;
/// Maximum user-selectable glyph fill percentage inside each Typst Studio symbol box.
pub const TYPST_SYMBOL_FILL_PCT_MAX: u16 = 100;
/// Default glyph fill percentage inside each Typst Studio symbol box.
pub const TYPST_SYMBOL_FILL_PCT_DEFAULT: u16 = 92;
/// Step size (in percentage points) for Symbol Box Fill stepper buttons.
pub const TYPST_SYMBOL_FILL_PCT_STEP: u16 = 4;

/// Minimum user-configurable extra lines scrolled past the last line of a document (`0` disables).
pub const SCROLL_BEYOND_LINES_MIN: u32 = 0;
/// Maximum user-configurable extra lines scrolled past the last line of a document.
pub const SCROLL_BEYOND_LINES_MAX: u32 = 100;
/// Default number of extra lines the editor can scroll past the last line.
pub const SCROLL_BEYOND_LINES_DEFAULT: u32 = 15;

/// Resolves the active native NSH [`EditorScrollBeyond`] policy from the user's toggle and line cap.
#[must_use]
pub fn resolve_editor_scroll_beyond(enabled: bool, extra_lines: u32) -> EditorScrollBeyond {
    let clamped = extra_lines.clamp(SCROLL_BEYOND_LINES_MIN, SCROLL_BEYOND_LINES_MAX);
    if !enabled || clamped == 0 {
        EditorScrollBeyond::None
    } else {
        EditorScrollBeyond::Rows(clamped)
    }
}

/// Applies a signed step delta to the scroll-beyond-last-line count and clamps to `0..=100`.
#[must_use]
pub fn step_scroll_beyond_lines(current: u32, delta: i32) -> u32 {
    let next = i64::from(current) + i64::from(delta);
    let clamped = next.clamp(
        i64::from(SCROLL_BEYOND_LINES_MIN),
        i64::from(SCROLL_BEYOND_LINES_MAX),
    );
    u32::try_from(clamped).unwrap_or(SCROLL_BEYOND_LINES_DEFAULT)
}

/// Applies a signed pixel delta to a Typst Studio symbol box size and clamps to `42..=128` px.
#[must_use]
pub fn step_typst_symbol_box_size(current_px: u16, delta_px: i16) -> u16 {
    let next = i32::from(current_px) + i32::from(delta_px);
    let clamped = next.clamp(
        i32::from(TYPST_SYMBOL_BOX_SIZE_MIN),
        i32::from(TYPST_SYMBOL_BOX_SIZE_MAX),
    );
    u16::try_from(clamped).unwrap_or(TYPST_SYMBOL_BOX_SIZE_DEFAULT)
}

/// Maps a vertical wheel delta (`dy < 0` = scroll up / expand, `dy > 0` = scroll down / shrink)
/// into a smooth symbol box size step in pixels.
#[must_use]
pub fn symbol_box_wheel_delta_px(delta: nsh_core::WheelDelta) -> i16 {
    let (_, dy) = delta.xy();
    if !dy.is_finite() || dy.abs() < 0.01 {
        return 0;
    }
    let step = i16::try_from(TYPST_SYMBOL_BOX_SIZE_STEP).unwrap_or(6);
    match delta {
        nsh_core::WheelDelta::Lines(_) => {
            if dy < 0.0 {
                step
            } else {
                -step
            }
        }
        nsh_core::WheelDelta::Points(_) => {
            let mag = (dy.abs() * 0.2).round().clamp(2.0, 12.0) as i16;
            if dy < 0.0 { mag } else { -mag }
        }
    }
}

/// Configurable visual style for the active (current) line highlight and framed active line-number
/// gutter badge inside the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CurrentLineStyle {
    /// Option 1 (Default): Theme-adaptive soft primary accent band + 3px left bar + tinted framed line number.
    #[default]
    AccentBand,
    /// Option 2: Warm amber editorial spotlight + warm framed line number.
    WarmAmber,
    /// Option 3: Crisp neutral slate framed band + tactile gray framed line number badge.
    NeutralFramed,
    /// Disable current-line highlighting completely.
    Off,
}

impl CurrentLineStyle {
    /// Ordered options displayed in Settings > Editor.
    pub const ALL: [Self; 4] = [
        Self::AccentBand,
        Self::WarmAmber,
        Self::NeutralFramed,
        Self::Off,
    ];

    /// Parses a persisted string identifier into a [`CurrentLineStyle`], defaulting to Option 1.
    #[must_use]
    pub fn from_id(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warm-amber" | "warm_amber" | "amber" | "option2" | "2" => Self::WarmAmber,
            "neutral-framed" | "neutral_framed" | "neutral" | "option3" | "3" => {
                Self::NeutralFramed
            }
            "off" | "none" | "disabled" => Self::Off,
            _ => Self::AccentBand,
        }
    }

    /// Stable persisted identifier stored in `settings.json`.
    #[must_use]
    pub const fn as_id(self) -> &'static str {
        match self {
            Self::AccentBand => "accent-band",
            Self::WarmAmber => "warm-amber",
            Self::NeutralFramed => "neutral-framed",
            Self::Off => "off",
        }
    }

    /// Human-readable option label for Settings UI buttons and accessibility labels.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AccentBand => "Option 1: Accent Band",
            Self::WarmAmber => "Option 2: Warm Amber",
            Self::NeutralFramed => "Option 3: Neutral Framed",
            Self::Off => "Off",
        }
    }

    /// Stable `test_id` for this option button inside `Settings > Editor`.
    #[must_use]
    pub const fn test_id(self) -> &'static str {
        match self {
            Self::AccentBand => "setting-current-line-accent-band",
            Self::WarmAmber => "setting-current-line-warm-amber",
            Self::NeutralFramed => "setting-current-line-neutral-framed",
            Self::Off => "setting-current-line-off",
        }
    }

    /// Whether active-line rendering should be enabled on the editor.
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Persisted user configuration for Ecclesia Editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    /// Optional custom path pasted by the user to the `typst` executable.
    /// Empty string means auto-detect from system `PATH` and common install locations.
    pub typst_binary_path: String,
    /// Optional custom path pasted by the user to the `tinymist` executable.
    /// Empty string means auto-detect from system `PATH` and common install locations.
    pub tinymist_binary_path: String,
    /// Preview rasterization resolution in PPI (clamped to `72..=300`, default `144`).
    pub typst_preview_ppi: u32,
    /// Automatically recompile Typst preview when editing `.typ` files.
    pub typst_auto_compile: bool,
    /// Render the Typst output preview document in hue-preserving Dark Mode.
    pub typst_preview_dark_mode: bool,
    /// Selected Typst preview reading-theme background (`"original"`, `"soft_paper"`, `"sepia"`,
    /// `"dark"`, `"charcoal"`, `"espresso"`, `"oled"`, `"contrast"`).
    pub typst_preview_bg_theme: String,
    /// User-configurable size in pixels (`12..=36`, default `20`) for Typst Studio / Preview
    /// toolbar icons and activity rail controls.
    pub typst_icon_size_px: u16,
    /// User-configurable size in pixels (`12..=32`, default `20` matching the Home icon) for
    /// filetype icons displayed to the left of each opened file tab title.
    pub tab_icon_size_px: u16,
    /// User-configurable box size in pixels (`42..=128`, default `64`) for left Typst Studio
    /// Math & Typst symbol tiles (`Ctrl+Wheel` / `Ctrl+=` / `Ctrl+-` / `Ctrl+0`).
    pub typst_symbol_box_size_px: u16,
    /// Show compact Typst command names beneath each math symbol tile in Typst Studio
    /// (`true` = Option A with compact label, `false` = Option B glyph-only square boxes).
    pub typst_symbol_show_names: bool,
    /// Percentage (`50..=100`, default `92`) of each Typst Studio symbol box stage filled by the
    /// rendered Typst SVG math glyph.
    pub typst_symbol_fill_pct: u16,
    /// Automatically open side-by-side NSH Markdown preview when opening `.md` files.
    pub markdown_auto_preview: bool,
    /// Selected built-in theme family ID (e.g. `"ecclesia-neutral"`, `"dracula"`).
    pub theme_family_id: String,
    /// `true` for Dark appearance, `false` for Light appearance.
    pub dark_mode: bool,
    /// Soft-wrap long lines at the editor viewport width (`Alt+Z`).
    pub word_wrap: bool,
    /// Enable offline live spell checking with editor squiggles (`F7`).
    pub spell_check_enabled: bool,
    /// Render visible whitespace glyphs (dots and arrows).
    pub show_whitespaces: bool,
    /// Show gutter line numbers.
    pub show_line_numbers: bool,
    /// Allow scrolling past the last line of the document up to [`Self::scroll_beyond_last_line_count`].
    pub scroll_beyond_last_line: bool,
    /// Maximum number of extra blank lines the editor can scroll past the last line (`0..=100`, default `15`).
    pub scroll_beyond_last_line_count: u32,
    /// Visual style for the active (current) line highlight and framed gutter line-number badge
    /// (`"accent-band"` = Option 1 default, `"warm-amber"` = Option 2, `"neutral-framed"` = Option 3, `"off"`).
    pub current_line_style: String,
    /// Preferred editor code font family (default `"Maple Mono NF"`: bundled with Regular, Bold,
    /// true cursive Italic, and Bold Italic).
    pub editor_font_family: String,
    /// Editor font size in tenths of a point (`90..=280`, default `130` = `13.0pt`).
    pub editor_font_size_x10: u32,
    /// Auto-close matching brackets, parentheses, and quotes.
    pub auto_pairs_enabled: bool,
    /// Display inline Git blame annotations for the active line.
    pub git_blame_enabled: bool,
    /// Dim non-active paragraphs to keep focus on the active block.
    pub focus_dim_enabled: bool,
    /// Keyboard editing profile (`"standard" | "modal" | "hybrid"`).
    pub input_profile: String,
    /// Enable inline Typst math concealing (`typst-math` parity).
    pub typst_math_conceal_enabled: bool,
    /// Inline math concealing tier (`"off" | "basic" | "medium" | "complex"`).
    pub typst_math_conceal_mode: String,
    /// Lines above/below the active caret/selection to reveal raw Typst math source.
    pub typst_math_reveal_offset: u32,
    /// Automatically renumber Typst numeric ordered lists (`1. `, `2. `) after list edits.
    pub typst_auto_renumber_lists: bool,
    /// Preferred Typst ordered list marker style (`"numbered" | "plus"`).
    pub typst_ordered_list_marker: String,
    /// Align nested Typst sublists under their parent item's content column.
    pub typst_list_adaptive_indent: bool,
    /// Opt-in Writer-mode `Ctrl+B`/`Ctrl+I`/`Ctrl+U` prose formatting shortcuts in `.typ`/`.md`.
    pub typst_prose_shortcuts: bool,
    /// Automatically expand Typst math snippets while typing inside `$...$` math blocks.
    pub typst_auto_expand_math_snippets: bool,
    /// Render Tinymist Hover Periscope inline SVG previews inside hover tooltips.
    pub typst_hover_periscope: bool,
    /// Preserve raster images when rendering the Typst preview in Dark Mode.
    pub typst_preserve_images_in_dark: bool,
    /// Enable smooth scrolling in the editor and live preview panes.
    pub typst_smooth_scrolling: bool,
    /// Relative or template directory used when pasting clipboard images (`"$root/assets"`).
    pub typst_on_paste_dir: String,
    /// Automatically remember and resume the last opened workspace folder and active document
    /// (with cursor position) on startup when no explicit CLI paths override them.
    pub remember_last_session: bool,
    /// Enable smooth GPU cursor trail, panel resize, and modal entrance animations.
    pub cursor_motion_enabled: bool,
    /// Visual style of the GPU cursor trail (`"off"`, `"elastic"` default, `"meteor"`, `"ember"`,
    /// `"stardust"`, `"afterglow"`, `"ripple"`, `"ink"`, `"laser"`, `"crosshair"`, `"pulse"`,
    /// `"breeze"`, `"dust"`, `"tornado"`).
    pub cursor_motion_style: String,
    /// Cursor trail animation speed percentage (`40..=200`, default `100` = tuned comfortable pace).
    pub cursor_motion_speed_pct: u16,
    /// Default format string used for Quick Insert Date & Time (`Ctrl+Shift+Alt+D`).
    pub datetime_default_format: String,
    /// When `true`, Insert Date & Time formats UTC instead of host local time.
    pub datetime_use_utc: bool,
    /// User-saved custom Date & Time format presets.
    pub datetime_custom_presets: Vec<SavedDateTimePreset>,
    /// Pin enclosing code scopes and Markdown/Typst headings at the top of the editor (`Alt+Shift+G`).
    pub sticky_scroll_enabled: bool,
    /// Automatically highlight all occurrences of the word or selection under cursor.
    pub auto_highlight_word_enabled: bool,
    /// Color-code nested `()`, `[]`, `{}` bracket pairs by depth and glow the active enclosing pair.
    pub rainbow_brackets_enabled: bool,
    /// Render the GPU bird's-eye minimap & overview ruler beside the editor (`Alt+Shift+N`).
    pub minimap_enabled: bool,
    /// Paint universal inline color swatches (`#hex`, `rgb()`, `hsl()`, `oklch()`, `luma()`) directly in code.
    pub color_swatches_enabled: bool,
    /// Automatically save rolling Local History snapshots on every disk save for the File Timeline.
    pub local_history_enabled: bool,
    /// User-configurable Scratch / Home directory where scratch files and persistent Buffer Notes
    /// are saved (empty string uses `<Documents>/Ecclesia` or `<Home>/Ecclesia`).
    pub scratch_home_dir: String,
    /// Hide compiled executables, installer files, and OS junk (`.exe`, `.dll`, `.dat`, `.pdb`,
    /// `unins000.*`, `Thumbs.db`) in the Explorer sidebar by default.
    pub explorer_hide_binaries: bool,
    /// Selected flagship Main Application Icon edition (`"01"` through `"12"`, default `"01"`).
    pub app_icon_style: String,
    /// Selected Left Activity Rail SVG icon pack (`"ecclesia_model"`, `"studio_duotone"`,
    /// `"precision_blueprint"`, `"sculpted_glyphs"`, or `"classic_tactile"`, default `"ecclesia_model"`).
    pub rail_icon_pack: String,
    /// Selected Toolbar, Panel, Explorer & Typst Studio icon style (`"ecclesia_model"` default or
    /// `"classic_monochrome"` previous option).
    pub toolbar_icon_style: String,
    /// When `true`, dynamically recolors left-sidebar, toolbar, and workspace icons whenever the
    /// active theme preset (`Dracula`, `Material`, `Tokyo Night`, `Catppuccin`, etc.) changes.
    pub sync_icons_with_theme: bool,
    /// Preferred icon size in pixels (`14..=40`, default `24`) for Home / Start Page Quick Actions,
    /// Workspaces, Open Tabs, and Capability cards.
    pub start_page_icon_size_px: u16,
    /// Preferred primary font size in pixels (`11..=26`, default `16`) for Home / Start Page Quick
    /// Actions, Workspaces, Open Tabs, and Capability cards.
    pub start_page_font_size_px: u16,
    /// Overall user interface scale percentage (`50..=300`, default `100`).
    pub ui_zoom_pct: u16,
    /// Base UI font size in logical pixels (`10..=24`, default `14`) for interface labels and menus.
    pub ui_font_size_px: u16,
    /// When `true`, activates OS-level screen-capture protection ("Privacy Shield", desktop
    /// equivalent of mobile `FLAG_SECURE`): blocks screenshots and screen recording across all
    /// open Ecclesia Editor windows (`SetWindowDisplayAffinity` on Windows, `NSWindowSharingNone`
    /// on macOS).
    pub prevent_screen_capture: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            typst_binary_path: String::new(),
            tinymist_binary_path: String::new(),
            typst_preview_ppi: 160,
            typst_auto_compile: true,
            typst_preview_dark_mode: false,
            typst_preview_bg_theme: "original".to_owned(),
            typst_icon_size_px: TYPST_ICON_SIZE_DEFAULT,
            tab_icon_size_px: TAB_ICON_SIZE_DEFAULT,
            typst_symbol_box_size_px: TYPST_SYMBOL_BOX_SIZE_DEFAULT,
            typst_symbol_show_names: true,
            typst_symbol_fill_pct: TYPST_SYMBOL_FILL_PCT_DEFAULT,
            markdown_auto_preview: true,
            theme_family_id: "ecclesia-neutral".to_owned(),
            dark_mode: false,
            word_wrap: true,
            spell_check_enabled: true,
            show_whitespaces: false,
            show_line_numbers: true,
            scroll_beyond_last_line: true,
            scroll_beyond_last_line_count: SCROLL_BEYOND_LINES_DEFAULT,
            current_line_style: CurrentLineStyle::AccentBand.as_id().to_owned(),
            editor_font_family: "Maple Mono NF".to_owned(),
            editor_font_size_x10: 130,
            auto_pairs_enabled: true,
            git_blame_enabled: true,
            focus_dim_enabled: false,
            input_profile: "standard".to_owned(),
            typst_math_conceal_enabled: true,
            typst_math_conceal_mode: "complex".to_owned(),
            typst_math_reveal_offset: 0,
            typst_auto_renumber_lists: true,
            typst_ordered_list_marker: "numbered".to_owned(),
            typst_list_adaptive_indent: false,
            typst_prose_shortcuts: false,
            typst_auto_expand_math_snippets: false,
            typst_hover_periscope: true,
            typst_preserve_images_in_dark: true,
            typst_smooth_scrolling: true,
            typst_on_paste_dir: "$root/assets".to_owned(),
            remember_last_session: true,
            cursor_motion_enabled: true,
            cursor_motion_style: "elastic".to_owned(),
            cursor_motion_speed_pct: CURSOR_SPEED_PCT_DEFAULT,
            datetime_default_format: DEFAULT_DATETIME_FORMAT.to_owned(),
            datetime_use_utc: false,
            datetime_custom_presets: Vec::new(),
            sticky_scroll_enabled: true,
            auto_highlight_word_enabled: true,
            rainbow_brackets_enabled: true,
            minimap_enabled: true,
            color_swatches_enabled: true,
            local_history_enabled: true,
            scratch_home_dir: String::new(),
            explorer_hide_binaries: true,
            app_icon_style: "01".to_owned(),
            rail_icon_pack: "ecclesia_model".to_owned(),
            toolbar_icon_style: "ecclesia_model".to_owned(),
            sync_icons_with_theme: false,
            start_page_icon_size_px: START_PAGE_ICON_SIZE_DEFAULT,
            start_page_font_size_px: START_PAGE_FONT_SIZE_DEFAULT,
            ui_zoom_pct: DEFAULT_UI_ZOOM_PCT,
            ui_font_size_px: DEFAULT_UI_FONT_SIZE_PX,
            prevent_screen_capture: false,
        }
    }
}

impl UserSettings {
    /// Returns the settings file path for `workspace_root`.
    #[must_use]
    pub fn file_path(workspace_root: &Path) -> PathBuf {
        workspace_root.join(".ecclesia").join("settings.json")
    }

    /// Returns the OS-standard global user settings path
    /// (`%APPDATA%\EcclesiaEditor\settings.json` on Windows,
    /// `~/.config/EcclesiaEditor/settings.json` on Linux,
    /// `~/Library/Application Support/EcclesiaEditor/settings.json` on macOS).
    #[must_use]
    pub fn global_file_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("EcclesiaEditor").join("settings.json"))
    }

    /// Loads user settings from an arbitrary JSON file path, returning `None` if missing or invalid.
    #[must_use]
    pub fn load_from_path(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Atomically saves user settings to an arbitrary JSON file path.
    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Loads user settings from `workspace_root/.ecclesia/settings.json`, falling back to
    /// [`UserSettings::default`] if the file does not exist or cannot be parsed.
    #[must_use]
    pub fn load(workspace_root: &Path) -> Self {
        Self::load_from_path(&Self::file_path(workspace_root)).unwrap_or_default()
    }

    /// Loads effective settings: workspace `.ecclesia/settings.json` when present, otherwise
    /// OS-global `settings.json` (when `use_global` is `true`), otherwise [`UserSettings::default`].
    #[must_use]
    pub fn load_effective(workspace_root: &Path, use_global: bool) -> Self {
        if let Some(ws) = Self::load_from_path(&Self::file_path(workspace_root)) {
            return ws;
        }
        if use_global
            && let Some(global_path) = Self::global_file_path()
            && let Some(global) = Self::load_from_path(&global_path)
        {
            return global;
        }
        Self::default()
    }

    /// Loads OS-global user settings, falling back to [`UserSettings::default`].
    #[must_use]
    pub fn load_global() -> Self {
        Self::global_file_path()
            .and_then(|p| Self::load_from_path(&p))
            .unwrap_or_default()
    }

    /// Resolves the user's configured Scratch / Home directory (expanding leading `~/`),
    /// falling back to [`default_scratch_home_dir`] when unset or pointing at an app install dir.
    #[must_use]
    pub fn resolved_scratch_home_dir(&self) -> PathBuf {
        let trimmed = self.scratch_home_dir.trim();
        if !trimmed.is_empty() {
            let expanded = expand_tilde_path(trimmed);
            if !is_app_install_directory(&expanded) {
                return expanded;
            }
        }
        default_scratch_home_dir()
    }

    /// Atomically saves user settings to `workspace_root/.ecclesia/settings.json`.
    pub fn save(&self, workspace_root: &Path) -> std::io::Result<()> {
        self.save_to_path(&Self::file_path(workspace_root))
    }

    /// Atomically saves user settings to the OS-global user settings path when available.
    pub fn save_global(&self) -> std::io::Result<()> {
        if let Some(path) = Self::global_file_path() {
            self.save_to_path(&path)?;
        }
        Ok(())
    }

    /// Returns the persisted editor font size in points, clamped to `9.0..=28.0`.
    #[must_use]
    pub fn clamped_editor_font_size_pt(&self) -> f32 {
        (self.editor_font_size_x10 as f32 / 10.0).clamp(9.0, 28.0)
    }

    /// Returns `Some(&str)` when the user explicitly pasted a non-empty `typst` binary path.
    #[must_use]
    pub fn configured_typst_path(&self) -> Option<&str> {
        let trimmed = self.typst_binary_path.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Returns `Some(&str)` when the user explicitly pasted a non-empty `tinymist` binary path.
    #[must_use]
    pub fn configured_tinymist_path(&self) -> Option<&str> {
        let trimmed = self.tinymist_binary_path.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Returns the user's Typst icon & math symbol size clamped to the supported pixel range.
    #[must_use]
    pub fn clamped_typst_icon_size(&self) -> u16 {
        self.typst_icon_size_px
            .clamp(TYPST_ICON_SIZE_MIN, TYPST_ICON_SIZE_MAX)
    }

    /// Returns the user's Home / Start Page icon size clamped to `14..=40` px (default `24`).
    #[must_use]
    pub fn clamped_start_page_icon_size(&self) -> u16 {
        self.start_page_icon_size_px
            .clamp(START_PAGE_ICON_SIZE_MIN, START_PAGE_ICON_SIZE_MAX)
    }

    /// Returns the user's Home / Start Page font size clamped to `11..=26` px (default `16`).
    #[must_use]
    pub fn clamped_start_page_font_size(&self) -> u16 {
        self.start_page_font_size_px
            .clamp(START_PAGE_FONT_SIZE_MIN, START_PAGE_FONT_SIZE_MAX)
    }

    /// Returns the user's Typst Studio symbol tile box size clamped to `42..=128` px.
    #[must_use]
    pub fn clamped_typst_symbol_box_size(&self) -> u16 {
        self.typst_symbol_box_size_px
            .clamp(TYPST_SYMBOL_BOX_SIZE_MIN, TYPST_SYMBOL_BOX_SIZE_MAX)
    }

    /// Returns the user's cursor trail animation speed percentage clamped to `40..=200` (default `100`).
    #[must_use]
    pub fn clamped_cursor_motion_speed_pct(&self) -> u16 {
        clamp_cursor_speed_pct(self.cursor_motion_speed_pct)
    }

    /// Returns the user's Typst Studio symbol box glyph fill percentage clamped to `50..=100`.
    #[must_use]
    pub fn clamped_typst_symbol_fill_pct(&self) -> u16 {
        self.typst_symbol_fill_pct
            .clamp(TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_MAX)
    }

    /// Parses [`Self::app_icon_style`] into a flagship [`AppIconStyle`], defaulting to `#01`.
    #[must_use]
    pub fn parsed_app_icon_style(&self) -> AppIconStyle {
        AppIconStyle::from_id(&self.app_icon_style).unwrap_or_default()
    }

    /// Parses [`Self::rail_icon_pack`] into a [`RailIconPack`], defaulting to [`RailIconPack::EcclesiaModel`].
    #[must_use]
    pub fn parsed_rail_icon_pack(&self) -> RailIconPack {
        RailIconPack::from_id(&self.rail_icon_pack).unwrap_or_default()
    }

    /// Parses [`Self::toolbar_icon_style`] into a [`ToolbarIconStyle`], defaulting to
    /// [`ToolbarIconStyle::EcclesiaModel`].
    #[must_use]
    pub fn parsed_toolbar_icon_style(&self) -> ToolbarIconStyle {
        ToolbarIconStyle::from_id(&self.toolbar_icon_style).unwrap_or_default()
    }

    /// Parses [`Self::current_line_style`] into a [`CurrentLineStyle`], defaulting to Option 1
    /// ([`CurrentLineStyle::AccentBand`]).
    #[must_use]
    pub fn parsed_current_line_style(&self) -> CurrentLineStyle {
        CurrentLineStyle::from_id(&self.current_line_style)
    }

    /// Returns [`Self::scroll_beyond_last_line_count`] clamped to `0..=100` lines.
    #[must_use]
    pub fn clamped_scroll_beyond_last_line_count(&self) -> u32 {
        self.scroll_beyond_last_line_count
            .clamp(SCROLL_BEYOND_LINES_MIN, SCROLL_BEYOND_LINES_MAX)
    }

    /// Returns [`Self::ui_zoom_pct`] clamped to `50..=300` percent.
    #[must_use]
    pub const fn clamped_ui_zoom_pct(&self) -> u16 {
        clamp_ui_zoom_pct(self.ui_zoom_pct)
    }

    /// Returns [`Self::ui_font_size_px`] clamped to `10..=24` logical pixels.
    #[must_use]
    pub const fn clamped_ui_font_size_px(&self) -> u16 {
        clamp_ui_font_size_px(self.ui_font_size_px)
    }

    /// Returns [`Self::tab_icon_size_px`] clamped to `12..=32` logical pixels.
    #[must_use]
    pub fn clamped_tab_icon_size(&self) -> u16 {
        self.tab_icon_size_px
            .clamp(TAB_ICON_SIZE_MIN, TAB_ICON_SIZE_MAX)
    }

    /// Builds an [`ecclesia_typst::MathConcealConfig`] from the user's persisted Typst math
    /// concealing settings.
    #[must_use]
    pub fn math_conceal_config(&self) -> ecclesia_typst::MathConcealConfig {
        let mode = match self
            .typst_math_conceal_mode
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "off" => ecclesia_typst::MathConcealMode::Off,
            "basic" => ecclesia_typst::MathConcealMode::Basic,
            "medium" => ecclesia_typst::MathConcealMode::Medium,
            _ => ecclesia_typst::MathConcealMode::Complex,
        };
        ecclesia_typst::MathConcealConfig {
            enabled: self.typst_math_conceal_enabled,
            mode,
            reveal_offset: self.typst_math_reveal_offset,
            ..ecclesia_typst::MathConcealConfig::default()
        }
    }

    /// Builds an [`ecclesia_typst::ListEditConfig`] from the user's persisted smart list
    /// editing settings.
    #[must_use]
    pub fn list_edit_config(&self) -> ecclesia_typst::ListEditConfig {
        let ordered_marker = match self
            .typst_ordered_list_marker
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "plus" | "+" => ecclesia_typst::OrderedMarker::Plus,
            _ => ecclesia_typst::OrderedMarker::Numbered,
        };
        ecclesia_typst::ListEditConfig {
            auto_renumber: self.typst_auto_renumber_lists,
            ordered_marker,
            adaptive_indent: self.typst_list_adaptive_indent,
            ..ecclesia_typst::ListEditConfig::default()
        }
    }
}

/// A single document or persistent scratch/buffer-note tab remembered as part of [`LastSessionState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedSessionTab {
    /// On-disk path of the opened document (empty when `note_id` is set).
    pub path: PathBuf,
    /// Persistent Buffer Note UUID (when set, restores a `TabKind::BufferNote` from `NotesStore`).
    pub note_id: Option<String>,
    /// Whether a restored Buffer Note has global scope (vs workspace scope).
    pub note_global: bool,
    /// 0-based cursor line inside this document.
    pub cursor_line: u32,
    /// 0-based cursor column inside this document.
    pub cursor_col: u32,
    /// Whether this document had its live Typst or Markdown preview pane open before close.
    pub preview_open: bool,
}

impl SavedSessionTab {
    /// Returns `true` when this saved entry represents a persistent Buffer Note.
    #[must_use]
    pub fn is_buffer_note(&self) -> bool {
        self.note_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
    }
}

/// Returns the default OS user Scratch / Home directory (`<Documents>/Ecclesia`, falling back to
/// `<Home>/Ecclesia` or `<Temp>/Ecclesia`) where scratch files and persistent Buffer Notes live.
#[must_use]
pub fn default_scratch_home_dir() -> PathBuf {
    if let Some(docs) = dirs::document_dir() {
        return docs.join("Ecclesia");
    }
    if let Some(home) = dirs::home_dir() {
        return home.join("Ecclesia");
    }
    std::env::temp_dir().join("Ecclesia")
}

/// Expands a leading `~` or `~/` / `~\` against [`dirs::home_dir`].
#[must_use]
pub fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Returns `true` when `dir` is Ecclesia Editor's own application installation directory (such as
/// `AppData\Local\Programs\Ecclesia Editor` or `Program Files\Ecclesia Editor`) or a protected OS
/// binary directory (`Windows\System32`), so startup never accidentally opens `ecclesia-editor.exe`
/// and `unins000.exe` as the user's workspace.
#[must_use]
pub fn is_app_install_directory(dir: &Path) -> bool {
    if dir.join("Cargo.toml").is_file() || dir.join(".git").exists() {
        return false;
    }

    if dir.join("unins000.exe").is_file()
        || dir.join("unins000.dat").is_file()
        || dir.join("ecclesia-editor.exe").is_file()
    {
        return true;
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let norm = |p: &Path| {
            let c = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let s = c.to_string_lossy().replace('\\', "/");
            let s = s.strip_prefix("//?/").unwrap_or(&s).trim_end_matches('/');
            if cfg!(windows) {
                s.to_ascii_lowercase()
            } else {
                s.to_owned()
            }
        };
        if norm(dir) == norm(exe_dir) {
            return true;
        }
    }

    let lower = dir
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    lower.ends_with("/windows/system32")
        || lower.ends_with("/windows/syswow64")
        || lower.ends_with("/program files")
        || lower.ends_with("/program files (x86)")
        || lower.ends_with("/programs/ecclesia editor")
}

/// Global last-session state stored in the user's OS configuration directory
/// (`%APPDATA%\EcclesiaEditor\last_session.json` on Windows,
/// `~/.config/EcclesiaEditor/last_session.json` on Linux,
/// `~/Library/Application Support/EcclesiaEditor/last_session.json` on macOS).
///
/// Captures the full workbench state before the app is closed: open workspace folder, all open
/// disk-backed document tabs, active tab, caret positions, sidebar panel, preview open/zoom/dark
/// mode, editor font size, and panel toggles so Ecclesia Editor resumes right where you left off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastSessionState {
    /// When `true`, Ecclesia automatically restores the remembered workbench state on startup
    /// unless explicit CLI paths override launch.
    pub remember_last_session: bool,
    /// Last opened workspace root directory on disk.
    pub last_workspace_root: Option<PathBuf>,
    /// Last active disk-backed document path.
    pub last_document_path: Option<PathBuf>,
    /// Last active persistent Buffer Note UUID (when a scratch/buffer note was focused at close).
    pub last_note_id: Option<String>,
    /// 0-based cursor line in the active document or buffer note.
    pub last_cursor_line: u32,
    /// 0-based cursor column in the active document or buffer note.
    pub last_cursor_col: u32,
    /// All disk-backed files, scratch files, and persistent Buffer Notes open before close, in tab-strip order.
    pub open_tabs: Vec<SavedSessionTab>,
    /// Active sidebar panel key (`"explorer"`, `"typst_studio"`, ..., or `"closed"` when hidden).
    pub sidebar_panel: Option<String>,
    /// Last Typst preview zoom percentage (e.g. `100`, `115`, `150`).
    pub preview_zoom_percent: Option<u32>,
    /// Whether Typst preview Fit-Width auto-scaling was active before close (`None`/`Some(true)` = Fit Width).
    pub preview_fit_width: Option<bool>,
    /// Whether Typst output preview dark mode was active before close.
    pub preview_dark_mode: Option<bool>,
    /// Selected Typst preview reading-theme background ID before close.
    pub preview_bg_theme: Option<String>,
    /// Whether Typst live HTML5 preview mode was active before close.
    pub preview_html_mode: bool,
    /// Editor font size in tenths of a point (e.g. `130` for `13.0pt`).
    pub editor_font_size_x10: Option<u32>,
    /// Active Markdown preview split mode (`"split"`, `"preview"`, `"source"`).
    pub markdown_view_mode: Option<String>,
    /// Whether the integrated terminal drawer was open before close.
    pub terminal_open: bool,
    /// Whether Hex Inspector mode was active before close.
    pub hex_mode: bool,
    /// Whether the Start Page dashboard was open before close.
    pub start_page_open: bool,
}

impl Default for LastSessionState {
    fn default() -> Self {
        Self {
            remember_last_session: true,
            last_workspace_root: None,
            last_document_path: None,
            last_note_id: None,
            last_cursor_line: 0,
            last_cursor_col: 0,
            open_tabs: Vec::new(),
            sidebar_panel: None,
            preview_zoom_percent: None,
            preview_fit_width: None,
            preview_dark_mode: None,
            preview_bg_theme: None,
            preview_html_mode: false,
            editor_font_size_x10: None,
            markdown_view_mode: None,
            terminal_open: false,
            hex_mode: false,
            start_page_open: false,
        }
    }
}

impl LastSessionState {
    /// Returns the OS-standard global persistence path for `last_session.json`.
    #[must_use]
    pub fn default_file_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("EcclesiaEditor").join("last_session.json"))
    }

    /// Loads [`LastSessionState`] from `path`, falling back to [`LastSessionState::default`]
    /// if the file does not exist or cannot be parsed.
    #[must_use]
    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Atomically persists [`LastSessionState`] to `path`.
    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Returns the remembered workspace root when resume is enabled and the directory still exists.
    #[must_use]
    pub fn resolved_workspace_root(&self) -> Option<PathBuf> {
        if !self.remember_last_session {
            return None;
        }
        self.last_workspace_root
            .as_ref()
            .filter(|dir| dir.is_dir() && !is_app_install_directory(dir))
            .cloned()
    }

    /// Returns the remembered active document path when resume is enabled and the file still exists.
    #[must_use]
    pub fn resolved_document_path(&self) -> Option<PathBuf> {
        if !self.remember_last_session {
            return None;
        }
        self.last_document_path
            .as_ref()
            .filter(|file| file.is_file())
            .cloned()
    }

    /// Returns the remembered active Buffer Note ID when resume is enabled.
    #[must_use]
    pub fn resolved_note_id(&self) -> Option<String> {
        if !self.remember_last_session {
            return None;
        }
        self.last_note_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
    }

    /// Returns all remembered open tabs that can be restored: existing disk/scratch files and
    /// persistent Buffer Notes (deduplicated, preserving tab-strip order).
    /// Falls back to [`Self::resolved_document_path`] for older session files without `open_tabs`.
    #[must_use]
    pub fn resolved_open_tabs(&self) -> Vec<SavedSessionTab> {
        if !self.remember_last_session {
            return Vec::new();
        }
        let mut seen_paths = std::collections::HashSet::new();
        let mut seen_notes = std::collections::HashSet::new();
        let mut out = Vec::new();
        for tab in &self.open_tabs {
            if let Some(note_id) = tab
                .note_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                if seen_notes.insert(note_id.to_owned()) {
                    let mut normalized = tab.clone();
                    normalized.note_id = Some(note_id.to_owned());
                    out.push(normalized);
                }
            } else if tab.path.is_file() && seen_paths.insert(tab.path.clone()) {
                out.push(tab.clone());
            }
        }
        if out.is_empty()
            && let Some(doc) = self.resolved_document_path()
        {
            out.push(SavedSessionTab {
                path: doc,
                note_id: None,
                note_global: false,
                cursor_line: self.last_cursor_line,
                cursor_col: self.last_cursor_col,
                preview_open: true,
            });
        }
        out
    }

    /// Concise human-readable status summary shown in the Settings modal.
    #[must_use]
    pub fn summary_label(&self) -> String {
        if !self.remember_last_session {
            return "Disabled: Ecclesia will start fresh on next launch".to_owned();
        }
        let ws_name = self.last_workspace_root.as_ref().map(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map_or_else(|| p.display().to_string(), ToOwned::to_owned)
        });
        let tab_count = self.open_tabs.len();
        let line = self.last_cursor_line.saturating_add(1);
        let doc_name = self
            .last_document_path
            .as_ref()
            .map(|p| {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| p.display().to_string(), ToOwned::to_owned);
                if tab_count > 1 {
                    format!("{name} (Ln {line}, {tab_count} open tabs)")
                } else {
                    format!("{name} (Ln {line})")
                }
            })
            .or_else(|| {
                self.resolved_note_id().map(|_| {
                    if tab_count > 1 {
                        format!("Scratch Note (Ln {line}, {tab_count} open tabs)")
                    } else {
                        format!("Scratch Note (Ln {line})")
                    }
                })
            });
        match (ws_name, doc_name) {
            (Some(ws), Some(doc)) => format!("Saved state: {ws} | {doc}"),
            (Some(ws), None) => format!("Saved workspace: {ws}"),
            (None, Some(doc)) => format!("Saved state: {doc}"),
            (None, None) => {
                "Enabled: your workspace, open tabs, and layout will be restored on next launch"
                    .to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ecclesia_typst::{MathConcealMode, OrderedMarker};

    use super::*;

    #[test]
    fn settings_round_trip_on_disk() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_settings_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let settings = UserSettings {
            typst_binary_path: r"C:\Program Files\typst\typst.exe".to_owned(),
            tinymist_binary_path: r"C:\Program Files\tinymist\tinymist.exe".to_owned(),
            typst_preview_ppi: 192,
            typst_auto_compile: true,
            typst_preview_dark_mode: true,
            typst_preview_bg_theme: "sepia".to_owned(),
            typst_icon_size_px: 24,
            tab_icon_size_px: 22,
            typst_symbol_box_size_px: 82,
            typst_symbol_show_names: false,
            typst_symbol_fill_pct: 88,
            markdown_auto_preview: true,
            theme_family_id: "material".to_owned(),
            dark_mode: true,
            word_wrap: true,
            spell_check_enabled: true,
            show_whitespaces: true,
            show_line_numbers: true,
            scroll_beyond_last_line: true,
            scroll_beyond_last_line_count: 22,
            current_line_style: "warm-amber".to_owned(),
            editor_font_family: "Fira Code".to_owned(),
            editor_font_size_x10: 150,
            auto_pairs_enabled: false,
            git_blame_enabled: false,
            focus_dim_enabled: true,
            input_profile: "modal".to_owned(),
            typst_math_conceal_enabled: false,
            typst_math_conceal_mode: "medium".to_owned(),
            typst_math_reveal_offset: 2,
            typst_auto_renumber_lists: false,
            typst_ordered_list_marker: "plus".to_owned(),
            typst_list_adaptive_indent: true,
            typst_prose_shortcuts: true,
            typst_auto_expand_math_snippets: true,
            typst_hover_periscope: false,
            typst_preserve_images_in_dark: false,
            typst_smooth_scrolling: false,
            typst_on_paste_dir: "$root/images".to_owned(),
            remember_last_session: false,
            cursor_motion_enabled: false,
            cursor_motion_style: "tornado".to_owned(),
            cursor_motion_speed_pct: 70,
            datetime_default_format: "GGGG-[W]WW-E HH:mm".to_owned(),
            datetime_use_utc: true,
            datetime_custom_presets: vec![SavedDateTimePreset {
                label: "Weekly Standup".to_owned(),
                pattern: "[Week] WW | YYYY-MM-DD".to_owned(),
            }],
            sticky_scroll_enabled: false,
            auto_highlight_word_enabled: false,
            rainbow_brackets_enabled: false,
            minimap_enabled: false,
            color_swatches_enabled: false,
            local_history_enabled: false,
            scratch_home_dir: r"C:\Users\demo\Documents\MyScratch".to_owned(),
            explorer_hide_binaries: false,
            app_icon_style: "08".to_owned(),
            rail_icon_pack: "classic_tactile".to_owned(),
            toolbar_icon_style: "classic_monochrome".to_owned(),
            sync_icons_with_theme: true,
            start_page_icon_size_px: 30,
            start_page_font_size_px: 20,
            ui_zoom_pct: 125,
            ui_font_size_px: 16,
            prevent_screen_capture: true,
        };
        settings.save(&dir).expect("save settings");
        let loaded = UserSettings::load(&dir);
        assert_eq!(loaded, settings);
        assert_eq!(loaded.clamped_cursor_motion_speed_pct(), 70);
        assert_eq!(loaded.clamped_ui_zoom_pct(), 125);
        assert_eq!(loaded.clamped_ui_font_size_px(), 16);
        assert_eq!(loaded.parsed_app_icon_style(), AppIconStyle::Icon08);
        assert_eq!(loaded.parsed_rail_icon_pack(), RailIconPack::ClassicTactile);
        assert_eq!(
            loaded.parsed_toolbar_icon_style(),
            ToolbarIconStyle::ClassicMonochrome
        );
        assert_eq!(
            loaded.parsed_current_line_style(),
            CurrentLineStyle::WarmAmber
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn current_line_style_parses_all_variants_with_option1_default() {
        assert_eq!(CurrentLineStyle::default(), CurrentLineStyle::AccentBand);
        assert_eq!(
            UserSettings::default().parsed_current_line_style(),
            CurrentLineStyle::AccentBand
        );
        assert_eq!(
            CurrentLineStyle::from_id("accent-band"),
            CurrentLineStyle::AccentBand
        );
        assert_eq!(
            CurrentLineStyle::from_id("warm-amber"),
            CurrentLineStyle::WarmAmber
        );
        assert_eq!(
            CurrentLineStyle::from_id("neutral-framed"),
            CurrentLineStyle::NeutralFramed
        );
        assert_eq!(CurrentLineStyle::from_id("off"), CurrentLineStyle::Off);
        assert_eq!(
            CurrentLineStyle::from_id("unknown-legacy-value"),
            CurrentLineStyle::AccentBand
        );
        assert!(CurrentLineStyle::AccentBand.is_enabled());
        assert!(!CurrentLineStyle::Off.is_enabled());
    }

    #[test]
    fn legacy_json_deserializes_new_typst_defaults() {
        let legacy = r#"{"dark_mode": false, "typst_preview_ppi": 144}"#;
        let parsed: UserSettings = serde_json::from_str(legacy).expect("parse legacy settings");
        assert!(!parsed.dark_mode);
        assert_eq!(parsed.typst_preview_ppi, 144);
        assert!(parsed.typst_math_conceal_enabled);
        assert_eq!(parsed.typst_math_conceal_mode, "complex");
        assert_eq!(parsed.typst_math_reveal_offset, 0);
        assert!(parsed.typst_auto_renumber_lists);
        assert_eq!(parsed.typst_ordered_list_marker, "numbered");
        assert!(!parsed.typst_list_adaptive_indent);
        assert!(!parsed.typst_prose_shortcuts);
        assert!(!parsed.typst_auto_expand_math_snippets);
        assert!(parsed.typst_hover_periscope);
        assert!(!parsed.prevent_screen_capture);
        assert!(parsed.typst_preserve_images_in_dark);
        assert!(parsed.typst_smooth_scrolling);
        assert_eq!(parsed.typst_on_paste_dir, "$root/assets");
        assert!(parsed.remember_last_session);
        assert_eq!(parsed.app_icon_style, "01");
        assert_eq!(parsed.rail_icon_pack, "ecclesia_model");
        assert_eq!(parsed.toolbar_icon_style, "ecclesia_model");
        assert_eq!(parsed.parsed_app_icon_style(), AppIconStyle::Icon01);
        assert_eq!(parsed.parsed_rail_icon_pack(), RailIconPack::EcclesiaModel);
        assert_eq!(
            parsed.parsed_toolbar_icon_style(),
            ToolbarIconStyle::EcclesiaModel
        );
    }

    #[test]
    fn last_session_state_round_trip_and_resolution_rules() {
        let base =
            std::env::temp_dir().join(format!("ecclesia_last_session_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let ws_dir = base.join("my_project");
        fs::create_dir_all(&ws_dir).expect("create ws");
        let doc_file = ws_dir.join("chapter1.typ");
        fs::write(&doc_file, "= Chapter 1\n\nHello world.\n").expect("create doc");
        let session_file = base.join("config").join("last_session.json");

        let state = LastSessionState {
            remember_last_session: true,
            last_workspace_root: Some(ws_dir.clone()),
            last_document_path: Some(doc_file.clone()),
            last_note_id: None,
            last_cursor_line: 2,
            last_cursor_col: 5,
            open_tabs: vec![SavedSessionTab {
                path: doc_file.clone(),
                note_id: None,
                note_global: false,
                cursor_line: 2,
                cursor_col: 5,
                preview_open: true,
            }],
            sidebar_panel: Some("typst_studio".to_owned()),
            preview_zoom_percent: Some(125),
            preview_fit_width: Some(false),
            preview_dark_mode: Some(true),
            preview_bg_theme: Some("sepia".to_owned()),
            preview_html_mode: false,
            editor_font_size_x10: Some(145),
            markdown_view_mode: Some("split".to_owned()),
            terminal_open: true,
            hex_mode: false,
            start_page_open: false,
        };
        state.save_to_path(&session_file).expect("save session");

        let loaded = LastSessionState::load_from_path(&session_file);
        assert_eq!(loaded, state);
        assert_eq!(loaded.resolved_workspace_root(), Some(ws_dir.clone()));
        assert_eq!(loaded.resolved_document_path(), Some(doc_file.clone()));
        assert_eq!(loaded.resolved_open_tabs().len(), 1);
        assert!(loaded.summary_label().contains("my_project"));
        assert!(loaded.summary_label().contains("chapter1.typ (Ln 3)"));

        // Persistent Buffer Notes survive round-trip and deduplicate cleanly alongside disk files.
        let note_state = LastSessionState {
            remember_last_session: true,
            last_workspace_root: Some(ws_dir.clone()),
            last_document_path: None,
            last_note_id: Some("01900000-0000-7000-8000-000000000001".to_owned()),
            last_cursor_line: 4,
            last_cursor_col: 2,
            open_tabs: vec![
                SavedSessionTab {
                    path: doc_file.clone(),
                    note_id: None,
                    note_global: false,
                    cursor_line: 1,
                    cursor_col: 0,
                    preview_open: false,
                },
                SavedSessionTab {
                    path: PathBuf::new(),
                    note_id: Some("01900000-0000-7000-8000-000000000001".to_owned()),
                    note_global: true,
                    cursor_line: 4,
                    cursor_col: 2,
                    preview_open: true,
                },
                SavedSessionTab {
                    path: PathBuf::new(),
                    note_id: Some("01900000-0000-7000-8000-000000000001".to_owned()),
                    note_global: true,
                    cursor_line: 0,
                    cursor_col: 0,
                    preview_open: false,
                },
            ],
            ..LastSessionState::default()
        };
        let resolved_mixed = note_state.resolved_open_tabs();
        assert_eq!(resolved_mixed.len(), 2);
        assert!(!resolved_mixed[0].is_buffer_note());
        assert!(resolved_mixed[1].is_buffer_note());
        assert_eq!(
            note_state.resolved_note_id().as_deref(),
            Some("01900000-0000-7000-8000-000000000001")
        );
        assert!(note_state.summary_label().contains("Scratch Note"));

        // Toggling remember_last_session OFF disables both workspace and document resume.
        let mut disabled = loaded.clone();
        disabled.remember_last_session = false;
        assert_eq!(disabled.resolved_workspace_root(), None);
        assert_eq!(disabled.resolved_document_path(), None);
        assert!(disabled.resolved_open_tabs().is_empty());
        assert!(disabled.summary_label().contains("Disabled"));

        // Missing/deleted paths gracefully fall back to None instead of failing.
        fs::remove_file(&doc_file).expect("delete doc");
        assert_eq!(loaded.resolved_document_path(), None);
        assert!(loaded.resolved_open_tabs().is_empty());
        assert_eq!(loaded.resolved_workspace_root(), Some(ws_dir));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn math_conceal_and_list_edit_config_helpers_map_fields() {
        let mut settings = UserSettings::default();
        let conceal = settings.math_conceal_config();
        assert!(conceal.enabled);
        assert_eq!(conceal.mode, MathConcealMode::Complex);
        assert_eq!(conceal.reveal_offset, 0);

        let list = settings.list_edit_config();
        assert!(list.auto_renumber);
        assert_eq!(list.ordered_marker, OrderedMarker::Numbered);
        assert!(!list.adaptive_indent);

        settings.typst_math_conceal_enabled = false;
        settings.typst_math_conceal_mode = "BASIC".to_owned();
        settings.typst_math_reveal_offset = 3;
        let conceal_basic = settings.math_conceal_config();
        assert!(!conceal_basic.enabled);
        assert_eq!(conceal_basic.mode, MathConcealMode::Basic);
        assert_eq!(conceal_basic.reveal_offset, 3);

        settings.typst_math_conceal_mode = "off".to_owned();
        assert_eq!(settings.math_conceal_config().mode, MathConcealMode::Off);
        settings.typst_math_conceal_mode = "medium".to_owned();
        assert_eq!(settings.math_conceal_config().mode, MathConcealMode::Medium);

        settings.typst_auto_renumber_lists = false;
        settings.typst_ordered_list_marker = "plus".to_owned();
        settings.typst_list_adaptive_indent = true;
        let list_plus = settings.list_edit_config();
        assert!(!list_plus.auto_renumber);
        assert_eq!(list_plus.ordered_marker, OrderedMarker::Plus);
        assert!(list_plus.adaptive_indent);
    }

    #[test]
    fn default_appearance_is_light_mode_and_editor_defaults_are_sane() {
        let defaults = UserSettings::default();
        assert!(!defaults.dark_mode, "default appearance must be Light Mode");
        assert!(defaults.word_wrap);
        assert!(defaults.show_line_numbers);
        assert!(defaults.auto_pairs_enabled);
        assert!(defaults.git_blame_enabled);
        assert!(!defaults.focus_dim_enabled);
        assert_eq!(defaults.editor_font_size_x10, 130);
        assert!((defaults.clamped_editor_font_size_pt() - 13.0).abs() < 0.01);
        assert_eq!(defaults.input_profile, "standard");
        assert!(defaults.explorer_hide_binaries);
        assert!(defaults.scratch_home_dir.is_empty());
        assert_eq!(defaults.app_icon_style, "01");
        assert_eq!(defaults.rail_icon_pack, "ecclesia_model");
        assert_eq!(defaults.toolbar_icon_style, "ecclesia_model");
        assert_eq!(
            defaults.start_page_icon_size_px,
            START_PAGE_ICON_SIZE_DEFAULT
        );
        assert_eq!(
            defaults.start_page_font_size_px,
            START_PAGE_FONT_SIZE_DEFAULT
        );
        assert_eq!(defaults.clamped_start_page_icon_size(), 24);
        assert_eq!(defaults.clamped_start_page_font_size(), 16);

        let invalid = UserSettings {
            app_icon_style: "unknown".to_owned(),
            rail_icon_pack: "unknown".to_owned(),
            toolbar_icon_style: "unknown".to_owned(),
            ..Default::default()
        };
        assert_eq!(invalid.parsed_app_icon_style(), AppIconStyle::Icon01);
        assert_eq!(invalid.parsed_rail_icon_pack(), RailIconPack::EcclesiaModel);
        assert_eq!(
            invalid.parsed_toolbar_icon_style(),
            ToolbarIconStyle::EcclesiaModel
        );
    }

    #[test]
    fn install_directory_guard_rejects_app_binaries_and_allows_user_workspaces() {
        let base = std::env::temp_dir().join(format!(
            "ecclesia_install_guard_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let fake_install = base.join("Ecclesia Editor");
        fs::create_dir_all(&fake_install).expect("create fake install dir");
        fs::write(fake_install.join("ecclesia-editor.exe"), b"MZ").expect("write exe");
        fs::write(fake_install.join("unins000.exe"), b"MZ").expect("write unins");
        assert!(
            is_app_install_directory(&fake_install),
            "installed app dir with ecclesia-editor.exe & unins000.exe must be detected"
        );

        let user_ws = base.join("MyNotes");
        fs::create_dir_all(&user_ws).expect("create user dir");
        fs::write(user_ws.join("paper.typ"), "= Notes").expect("write note");
        assert!(
            !is_app_install_directory(&user_ws),
            "normal user workspace must never be treated as install dir"
        );

        let mut s = UserSettings {
            scratch_home_dir: fake_install.display().to_string(),
            ..Default::default()
        };
        assert_ne!(s.resolved_scratch_home_dir(), fake_install);
        s.scratch_home_dir = user_ws.display().to_string();
        assert_eq!(s.resolved_scratch_home_dir(), user_ws);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn symbol_box_size_fill_and_show_names_defaults_clamping_and_wheel_stepping() {
        let defaults = UserSettings::default();
        assert_eq!(
            defaults.typst_symbol_box_size_px,
            TYPST_SYMBOL_BOX_SIZE_DEFAULT
        );
        assert_eq!(defaults.clamped_typst_symbol_box_size(), 64);
        assert!(defaults.typst_symbol_show_names);
        assert_eq!(defaults.typst_symbol_fill_pct, 92);
        assert_eq!(defaults.clamped_typst_symbol_fill_pct(), 92);

        // Legacy JSON missing new fields deserializes cleanly to exact defaults.
        let legacy: UserSettings =
            serde_json::from_str(r#"{"typst_icon_size_px": 20}"#).expect("legacy json");
        assert_eq!(legacy.typst_symbol_box_size_px, 64);
        assert!(legacy.typst_symbol_show_names);
        assert_eq!(legacy.typst_symbol_fill_pct, 92);

        // Clamping guards extreme out-of-range values.
        let low = UserSettings {
            typst_symbol_box_size_px: 10,
            typst_symbol_fill_pct: 5,
            ..Default::default()
        };
        assert_eq!(
            low.clamped_typst_symbol_box_size(),
            TYPST_SYMBOL_BOX_SIZE_MIN
        );
        assert_eq!(
            low.clamped_typst_symbol_fill_pct(),
            TYPST_SYMBOL_FILL_PCT_MIN
        );

        let high = UserSettings {
            typst_symbol_box_size_px: 999,
            typst_symbol_fill_pct: 250,
            ..Default::default()
        };
        assert_eq!(
            high.clamped_typst_symbol_box_size(),
            TYPST_SYMBOL_BOX_SIZE_MAX
        );
        assert_eq!(
            high.clamped_typst_symbol_fill_pct(),
            TYPST_SYMBOL_FILL_PCT_MAX
        );

        // Signed stepping clamps cleanly at both ends.
        assert_eq!(step_typst_symbol_box_size(64, 6), 70);
        assert_eq!(step_typst_symbol_box_size(64, -6), 58);
        assert_eq!(
            step_typst_symbol_box_size(TYPST_SYMBOL_BOX_SIZE_MIN, -20),
            TYPST_SYMBOL_BOX_SIZE_MIN
        );
        assert_eq!(
            step_typst_symbol_box_size(TYPST_SYMBOL_BOX_SIZE_MAX, 20),
            TYPST_SYMBOL_BOX_SIZE_MAX
        );

        // Wheel delta mapping: negative dy (wheel up) expands, positive dy (wheel down) shrinks.
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Lines(nsh_core::geometry::point(
                0.0, -3.0
            ))),
            6
        );
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Lines(nsh_core::geometry::point(
                0.0, 3.0
            ))),
            -6
        );
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Points(nsh_core::geometry::point(
                nsh_core::geometry::px(0.0),
                nsh_core::geometry::px(-30.0)
            ))),
            6
        );
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Points(nsh_core::geometry::point(
                nsh_core::geometry::px(0.0),
                nsh_core::geometry::px(30.0)
            ))),
            -6
        );
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Points(nsh_core::geometry::point(
                nsh_core::geometry::px(0.0),
                nsh_core::geometry::px(0.0)
            ))),
            0
        );
        assert_eq!(
            symbol_box_wheel_delta_px(nsh_core::WheelDelta::Points(nsh_core::geometry::point(
                nsh_core::geometry::px(0.0),
                nsh_core::geometry::px(f32::NAN)
            ))),
            0
        );

        // Round-trip workspace persistence.
        let base = std::env::temp_dir().join(format!(
            "ecclesia_symbol_box_settings_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let custom = UserSettings {
            typst_symbol_box_size_px: 96,
            typst_symbol_show_names: false,
            typst_symbol_fill_pct: 80,
            ..Default::default()
        };
        custom.save(&base).expect("save custom symbol settings");
        let loaded = UserSettings::load(&base);
        assert_eq!(loaded.typst_symbol_box_size_px, 96);
        assert!(!loaded.typst_symbol_show_names);
        assert_eq!(loaded.typst_symbol_fill_pct, 80);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scroll_beyond_last_line_defaults_to_15_clamps_and_persists() {
        let def = UserSettings::default();
        assert!(def.scroll_beyond_last_line);
        assert_eq!(def.scroll_beyond_last_line_count, 15);
        assert_eq!(
            resolve_editor_scroll_beyond(
                def.scroll_beyond_last_line,
                def.clamped_scroll_beyond_last_line_count(),
            ),
            EditorScrollBeyond::Rows(15)
        );

        assert_eq!(
            resolve_editor_scroll_beyond(false, 15),
            EditorScrollBeyond::None
        );
        assert_eq!(
            resolve_editor_scroll_beyond(true, 0),
            EditorScrollBeyond::None
        );
        assert_eq!(
            resolve_editor_scroll_beyond(true, 250),
            EditorScrollBeyond::Rows(SCROLL_BEYOND_LINES_MAX)
        );

        assert_eq!(step_scroll_beyond_lines(15, 5), 20);
        assert_eq!(step_scroll_beyond_lines(15, -1), 14);
        assert_eq!(step_scroll_beyond_lines(2, -10), SCROLL_BEYOND_LINES_MIN);
        assert_eq!(step_scroll_beyond_lines(98, 10), SCROLL_BEYOND_LINES_MAX);

        let base = std::env::temp_dir().join(format!(
            "ecclesia_scroll_beyond_settings_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let custom = UserSettings {
            scroll_beyond_last_line: true,
            scroll_beyond_last_line_count: 24,
            ..Default::default()
        };
        custom.save(&base).expect("save scroll beyond settings");
        let loaded = UserSettings::load(&base);
        assert!(loaded.scroll_beyond_last_line);
        assert_eq!(loaded.clamped_scroll_beyond_last_line_count(), 24);
        let _ = fs::remove_dir_all(&base);
    }
}
