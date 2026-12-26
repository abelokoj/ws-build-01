//! Ecclesia Editor Settings Window:
//! - Full-height left navigation sidebar (`248px`) with `"Settings"` title, embedded live search
//!   field across every setting row, grouped **`General`** / hairline / **`Advanced`** sections,
//!   clean `34px` rounded active-fill nav rows, and a footer with automatic-save status,
//!   `"Open settings.json"`, and `"Reset All Defaults"`.
//! - Full-height scrollable right content pane (`px(28) py(24)`) with structural `ContentKey`
//!   memoization (so typing in numeric unit boxes never drops focus), clean `24px` SemiBold
//!   page heading + `13.5px` summary, and grouped `10px`-rounded popover cards of hairline-divided
//!   rows (label + description on the left, compact control on the right).
//! - Structured `[ − | value unit | + ]` editable numeric unit input boxes (`px`, `pt`,
//!   `lines`, `%`) for every sized setting, alongside segmented controls, dropdown popovers, and
//!   compact live icon pack pickers.

use std::sync::OnceLock;

use ecclesia_modal::InputProfile;
use ecclesia_search::{Base64Variant, base64_encode};
use ecclesia_typst::PreviewBackgroundTheme;
use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::controls::{close_x_button, pill_badge, toggle_switch};
use ecclesia_ui::icons::{
    Icon, ToolbarIconStyle, icon_view, icon_view_preview_style, icon_view_tinted,
};
use ecclesia_ui::rail_icons::{RailIcon, RailIconPack, rail_icon_view_themed};
use ecclesia_ui::theme::{DEFAULT_CODE_FONT_STACK, FAMILIES};
use nsh_base::{PopoverEvent, button, input, popover, theme, toggle};
use nsh_core::element::{ClaimRequest, TouchClaim, View};
use nsh_core::prelude::*;

use crate::cursor_motion::{
    CURSOR_SPEED_PCT_MAX, CURSOR_SPEED_PCT_MIN, CURSOR_SPEED_PCT_STEP, CursorMotionStyle,
    MotionMode, clamp_cursor_speed_pct, cursor_trail_gallery_view, modal_enter_motion,
};
use crate::settings::{
    CurrentLineStyle, MAX_UI_FONT_SIZE_PX, MAX_UI_ZOOM_PCT, MIN_UI_FONT_SIZE_PX, MIN_UI_ZOOM_PCT,
    SCROLL_BEYOND_LINES_MAX, SCROLL_BEYOND_LINES_MIN, START_PAGE_FONT_SIZE_MAX,
    START_PAGE_FONT_SIZE_MIN, START_PAGE_FONT_SIZE_STEP, START_PAGE_ICON_SIZE_MAX,
    START_PAGE_ICON_SIZE_MIN, START_PAGE_ICON_SIZE_STEP, TAB_ICON_SIZE_MAX, TAB_ICON_SIZE_MIN,
    TAB_ICON_SIZE_STEP, TYPST_ICON_SIZE_MAX, TYPST_ICON_SIZE_MIN, TYPST_ICON_SIZE_STEP,
    TYPST_SYMBOL_FILL_PCT_MAX, TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_STEP,
    UI_FONT_SIZE_STEP_PX, UI_ZOOM_STEP_PCT,
};
use crate::typst_preview::TypstLiveState;

/// Default dimensions `(width, height)` for the resizable in-window Settings fallback modal.
pub(crate) const SETTINGS_FALLBACK_DEFAULT_SIZE: (f32, f32) = (960.0, 640.0);
const SETTINGS_FALLBACK_MIN_WIDTH: f32 = 640.0;
const SETTINGS_FALLBACK_MAX_WIDTH: f32 = 1480.0;
const SETTINGS_FALLBACK_MIN_HEIGHT: f32 = 440.0;
const SETTINGS_FALLBACK_MAX_HEIGHT: f32 = 1040.0;

/// Left section navigation sidebar width in logical pixels.
const SIDEBAR_WIDTH: f32 = 248.0;
/// Height of each section navigation button in the sidebar.
const SIDEBAR_ROW_HEIGHT: f32 = 34.0;
/// Corner radius of grouped settings cards.
const CARD_RADIUS: f32 = 10.0;
/// Corner radius of standard controls and sidebar inputs.
const CONTROL_RADIUS: f32 = 6.0;

/// Top-level sections listed in the settings sidebar, grouped into `General` and `Advanced`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsCategory {
    /// Theme family, Light/Dark appearance, Application & sidebar/toolbar icons, preview paper, and icon sizing.
    #[default]
    Appearance,
    /// Home / Start Page icon and font scaling with live preview.
    HomePage,
    /// Typography, keymap profile, line highlight, overscroll, writing aids, and code intelligence.
    Editor,
    /// Live Typst compilation, smooth scrolling, smooth cursor motion, math conceal, and Typst Studio symbols.
    TypstPreview,
    /// Privacy Shield, air-gapped offline mode, workspace trust, session resume, and scratch storage.
    StartupPrivacy,
    /// System `typst` and `tinymist` binary path overrides and PATH auto-detection.
    Toolchain,
    /// Application details, version number, release date, core engines, and copyable build diagnostics.
    About,
}

impl SettingsCategory {
    /// Everyday user-facing sections shown in the top `General` group of the sidebar.
    pub(crate) const GENERAL: [Self; 4] = [
        Self::Appearance,
        Self::HomePage,
        Self::Editor,
        Self::TypstPreview,
    ];

    /// Power-user & system sections shown beneath the hairline divider in `Advanced`.
    pub(crate) const ADVANCED: [Self; 3] = [Self::StartupPrivacy, Self::Toolchain, Self::About];

    /// Every section in live-search traversal order.
    pub(crate) const ALL: [Self; 7] = [
        Self::Appearance,
        Self::HomePage,
        Self::Editor,
        Self::TypstPreview,
        Self::StartupPrivacy,
        Self::Toolchain,
        Self::About,
    ];

    /// Human-readable section title shown in the sidebar and page heading.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::HomePage => "Home Page",
            Self::Editor => "Editor",
            Self::TypstPreview => "Typst & Preview",
            Self::StartupPrivacy => "Startup & Privacy",
            Self::Toolchain => "Toolchain",
            Self::About => "About",
        }
    }

    /// One-sentence summary displayed beneath the 24px SemiBold section heading.
    #[must_use]
    const fn summary(self) -> &'static str {
        match self {
            Self::Appearance => {
                "Customize themes, light and dark mode, application and toolbar icons, icon scale, and preview paper."
            }
            Self::HomePage => {
                "Adjust icon and font sizing on the Home / Start Page dashboard with exact pixel values."
            }
            Self::Editor => {
                "Configure typography, keymap bindings, active-line highlights, overscroll, and code intelligence."
            }
            Self::TypstPreview => {
                "Tune live compilation, smooth scrolling, cursor animations, math concealing, and Typst Studio symbols."
            }
            Self::StartupPrivacy => {
                "Protect sensitive windows from screen capture, manage offline and trust rules, session resume, and scratch storage."
            }
            Self::Toolchain => {
                "Use Ecclesia's built-in Typst 0.15.1 engine or override system typst and tinymist executables."
            }
            Self::About => {
                "View Ecclesia Editor version details, release date, platform info, and core native engines."
            }
        }
    }

    /// Stable sidebar row `test_id`.
    #[must_use]
    const fn sidebar_test_id(self) -> &'static str {
        match self {
            Self::Appearance => "settings-nav-appearance",
            Self::HomePage => "settings-nav-home",
            Self::Editor => "settings-nav-editor",
            Self::TypstPreview => "settings-nav-typst",
            Self::StartupPrivacy => "settings-nav-privacy",
            Self::Toolchain => "settings-nav-toolchain",
            Self::About => "settings-nav-about",
        }
    }

    /// Monochrome sidebar icon paired with this section.
    #[must_use]
    pub(crate) const fn icon(self) -> Icon {
        match self {
            Self::Appearance => Icon::Palette,
            Self::HomePage => Icon::Home,
            Self::Editor => Icon::FileText,
            Self::TypstPreview => Icon::BookOpen,
            Self::StartupPrivacy => Icon::Shield,
            Self::Toolchain => Icon::Terminal,
            Self::About => Icon::Sparkles,
        }
    }
}

/// Structural memoization key for the right-hand content pane.
///
/// Rebuilding the right pane only when `section` or trimmed `query` changes ensures that
/// typing inside numeric unit boxes, font inputs, or path inputs NEVER drops keyboard focus.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ContentKey {
    section: SettingsCategory,
    query: String,
}

/// Whether a row is the first inside a card or separated from the previous row by a hairline border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowDivider {
    First,
    Divided,
}

/// A single setting row definition before card assembly and live row-by-row search filtering.
struct SettingRow {
    label: &'static str,
    hint: &'static str,
    keywords: &'static str,
    /// Optional dynamic subtitle (replaces static `hint` visually when present, e.g. live hex palette or session summary).
    dynamic_hint: Option<AnyElement>,
    /// When `true`, renders the control full-width beneath the label+hint instead of side-by-side.
    stacked: bool,
    /// Optional parent boolean flag; when `false`, visually dims this dependent row.
    enabled_by: Option<Signal<bool>>,
    control: AnyElement,
}

impl SettingRow {
    fn new(
        label: &'static str,
        hint: &'static str,
        keywords: &'static str,
        control: impl IntoElement,
    ) -> Self {
        Self {
            label,
            hint,
            keywords,
            dynamic_hint: None,
            stacked: false,
            enabled_by: None,
            control: control.into_element(),
        }
    }

    fn with_dynamic_hint(mut self, hint_el: impl IntoElement) -> Self {
        self.dynamic_hint = Some(hint_el.into_element());
        self
    }

    fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    fn enabled_by(mut self, flag: Signal<bool>) -> Self {
        self.enabled_by = Some(flag);
        self
    }

    fn matches(&self, tokens: &[&str]) -> bool {
        let label_l = self.label.to_ascii_lowercase();
        let hint_l = self.hint.to_ascii_lowercase();
        let kw_l = self.keywords.to_ascii_lowercase();
        tokens
            .iter()
            .all(|tok| label_l.contains(tok) || hint_l.contains(tok) || kw_l.contains(tok))
    }
}

/// Reactive toggle handles for Typst editing, inline math concealing, live preview rendering,
/// and smooth scrolling preferences exposed inside the Settings window.
#[derive(Clone, Copy)]
pub(crate) struct TypstExperienceSettings {
    pub smooth_scrolling: Signal<bool>,
    pub cursor_motion_enabled: Signal<bool>,
    pub cursor_motion_style: Signal<CursorMotionStyle>,
    pub cursor_motion_speed_pct: Signal<u16>,
    pub math_conceal_enabled: Signal<bool>,
    pub math_conceal_mode: Signal<String>,
    pub auto_renumber_lists: Signal<bool>,
    pub hover_periscope: Signal<bool>,
    pub preserve_images_in_dark: Signal<bool>,
    pub prose_shortcuts: Signal<bool>,
    pub auto_expand_math_snippets: Signal<bool>,
    pub typst_symbol_show_names: Signal<bool>,
    pub typst_symbol_fill_pct: Signal<u16>,
    pub remember_last_session: Signal<bool>,
    pub session_summary: Signal<String>,
}

/// Reactive editor, preview, and privacy preference handles rendered inside the Settings window.
#[derive(Clone, Copy)]
pub(crate) struct EditorPreferencesSettings {
    pub editor_font_family: Signal<String>,
    pub editor_font_size: Signal<f32>,
    pub word_wrap: Signal<bool>,
    pub show_line_numbers: Signal<bool>,
    pub scroll_beyond_last_line: Signal<bool>,
    pub scroll_beyond_last_line_count: Signal<u32>,
    pub current_line_style: Signal<CurrentLineStyle>,
    pub show_whitespaces: Signal<bool>,
    pub spell_check_enabled: Signal<bool>,
    pub auto_pairs_enabled: Signal<bool>,
    pub git_blame_enabled: Signal<bool>,
    pub focus_dim_enabled: Signal<bool>,
    pub input_profile: Signal<InputProfile>,
    pub typst_auto_compile: Signal<bool>,
    pub markdown_auto_preview: Signal<bool>,
    pub preview_bg_theme: Signal<PreviewBackgroundTheme>,
    pub offline_mode: Signal<bool>,
    pub prevent_screen_capture: Signal<bool>,
    pub workspace_trusted: Signal<bool>,
    pub sticky_scroll_enabled: Signal<bool>,
    pub auto_highlight_word_enabled: Signal<bool>,
    pub rainbow_brackets_enabled: Signal<bool>,
    pub minimap_enabled: Signal<bool>,
    pub color_swatches_enabled: Signal<bool>,
    pub local_history_enabled: Signal<bool>,
    pub scratch_home_dir: Signal<String>,
    pub explorer_hide_binaries: Signal<bool>,
}

/// Complete reactive state bundle passed into [`settings_window_body_view`] and
/// [`settings_modal_fallback_view`].
#[derive(Clone, Copy)]
pub(crate) struct SettingsModalState {
    pub active_category: Signal<SettingsCategory>,
    pub search_query: Signal<String>,
    pub family_idx: Signal<usize>,
    pub dark_mode: Signal<bool>,
    pub app_icon_style: Signal<AppIconStyle>,
    pub rail_icon_pack: Signal<RailIconPack>,
    pub toolbar_icon_style: Signal<ToolbarIconStyle>,
    pub sync_icons_with_theme: Signal<bool>,
    pub typst_path_input: Signal<String>,
    pub tinymist_path_input: Signal<String>,
    pub typst_icon_size_px: Signal<u16>,
    pub tab_icon_size_px: Signal<u16>,
    pub start_page_icon_size_px: Signal<u16>,
    pub start_page_font_size_px: Signal<u16>,
    pub ui_zoom_pct: Signal<u16>,
    pub ui_font_size_px: Signal<u16>,
    pub live_state: Signal<TypstLiveState>,
    pub experience: TypstExperienceSettings,
    pub editor: EditorPreferencesSettings,
}

const fn app_icon_option_test_id(style: AppIconStyle) -> &'static str {
    match style {
        AppIconStyle::Icon01 => "app-icon-option-01",
        AppIconStyle::Icon02 => "app-icon-option-02",
        AppIconStyle::Icon03 => "app-icon-option-03",
        AppIconStyle::Icon04 => "app-icon-option-04",
        AppIconStyle::Icon05 => "app-icon-option-05",
        AppIconStyle::Icon06 => "app-icon-option-06",
        AppIconStyle::Icon07 => "app-icon-option-07",
        AppIconStyle::Icon08 => "app-icon-option-08",
        AppIconStyle::Icon09 => "app-icon-option-09",
        AppIconStyle::Icon10 => "app-icon-option-10",
        AppIconStyle::Icon11 => "app-icon-option-11",
        AppIconStyle::Icon12 => "app-icon-option-12",
    }
}

const fn rail_icon_pack_test_id(pack: RailIconPack) -> &'static str {
    match pack {
        RailIconPack::EcclesiaModel => "rail-icon-pack-ecclesia_model",
        RailIconPack::StudioDuotone => "rail-icon-pack-studio_duotone",
        RailIconPack::PrecisionBlueprint => "rail-icon-pack-precision_blueprint",
        RailIconPack::SculptedGlyphs => "rail-icon-pack-sculpted_glyphs",
        RailIconPack::ClassicTactile => "rail-icon-pack-classic_tactile",
    }
}

const fn toolbar_icon_style_test_id(style: ToolbarIconStyle) -> &'static str {
    match style {
        ToolbarIconStyle::EcclesiaModel => "toolbar-icon-style-ecclesia_model",
        ToolbarIconStyle::ClassicMonochrome => "toolbar-icon-style-classic_monochrome",
    }
}

/// Crisp `16x16` monochrome checkmark SVG.
fn check_mark_view(size_px: f32) -> impl IntoElement {
    static URI: OnceLock<String> = OnceLock::new();
    let uri = URI.get_or_init(|| {
        const MARKUP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M3.2 8.4l3.1 3.1 6.5-6.7"/></svg>"##;
        let encoded = base64_encode(MARKUP.as_bytes(), Base64Variant::Standard);
        format!("data:image/svg+xml;base64,{encoded}")
    });
    svg(uri.as_str())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink(0.0)
        .text_color(move || theme().primary)
}

/// Converts an `[r, g, b]` swatch tuple into NSH `Hsla`.
fn rgb_swatch_to_hsla(rgb: [u8; 3]) -> Hsla {
    let r = f32::from(rgb[0]) / 255.0;
    let g = f32::from(rgb[1]) / 255.0;
    let b = f32::from(rgb[2]) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let delta = max - min;
    if delta <= 1e-6 {
        return hsla(0.0, 0.0, l, 1.0);
    }
    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / delta + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    h /= 6.0;
    hsla(h, s, l, 1.0)
}

/// Maps each built-in theme family ID to representative `(light_bg, light_accent, dark_bg, dark_accent)`
/// preview swatches.
#[must_use]
fn theme_family_swatch_colors(family_id: &str) -> ([u8; 3], [u8; 3], [u8; 3], [u8; 3]) {
    match family_id {
        "dracula" => (
            [248, 248, 252],
            [124, 58, 237],
            [40, 42, 54],
            [189, 147, 249],
        ),
        "material" => (
            [250, 250, 250],
            [0, 137, 123],
            [33, 33, 33],
            [128, 203, 196],
        ),
        "tokyo-night" => (
            [242, 244, 250],
            [59, 130, 246],
            [26, 27, 38],
            [122, 162, 247],
        ),
        "catppuccin" => (
            [239, 241, 245],
            [136, 57, 239],
            [30, 30, 46],
            [203, 166, 247],
        ),
        "crimson-slate" => (
            [252, 247, 247],
            [220, 38, 38],
            [28, 24, 26],
            [248, 113, 113],
        ),
        "paper-typst" => ([246, 250, 252], [2, 132, 199], [20, 27, 34], [56, 189, 248]),
        "forest-pine" => ([245, 251, 247], [5, 150, 105], [18, 29, 24], [52, 211, 153]),
        "amethyst-dusk" => (
            [250, 246, 253],
            [147, 51, 234],
            [28, 22, 36],
            [192, 132, 252],
        ),
        _ => ([247, 249, 252], [37, 99, 235], [22, 26, 35], [96, 165, 250]),
    }
}

/// Renders a live dual-tone theme swatch (`bg` container + `accent` dot) for theme dropdown rows.
fn theme_swatch_badge(family_id: &'static str, dark_mode: Signal<bool>) -> impl IntoElement {
    let (l_bg, l_acc, d_bg, d_acc) = theme_family_swatch_colors(family_id);
    view()
        .w(px(20.0))
        .h(px(16.0))
        .flex_shrink(0.0)
        .rounded(px(4.5))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || rgb_swatch_to_hsla(if dark_mode.get() { d_bg } else { l_bg }))
        .items_center()
        .justify_center()
        .child(
            view()
                .w(px(8.0))
                .h(px(8.0))
                .rounded_full()
                .bg(move || rgb_swatch_to_hsla(if dark_mode.get() { d_acc } else { l_acc })),
        )
}

/// Human-readable palette summary shown beneath the Color Theme row when a curated preset is active.
fn active_palette_summary(family_id: &str, dark: bool) -> &'static str {
    match (family_id, dark) {
        ("dracula", true) => {
            "Dracula Palette: Background #282A36 | Foreground #F8F8F2 | Accent #BD93F9"
        }
        ("dracula", false) => "Dracula Light Palette: Clean Light Surface | Accent #7C3AED",
        ("material", true) => {
            "Material Palette: Background #212121 | Foreground #EEFFFF | Accent #80CBC4"
        }
        ("material", false) => {
            "Material Light Palette: Background #FAFAFA | Foreground #263238 | Accent #00897B"
        }
        ("tokyo-night", true) => {
            "Tokyo Night Palette: Background #1A1B26 | Foreground #C0CAF5 | Accent #7AA2F7"
        }
        ("tokyo-night", false) => {
            "Tokyo Night Day Palette: Background #E1E2E7 | Foreground #343B58 | Accent #3760BF"
        }
        ("catppuccin", true) => {
            "Catppuccin Mocha Palette: Background #1E1E2E | Foreground #CDD6F4 | Accent #CBA6F7"
        }
        ("catppuccin", false) => {
            "Catppuccin Latte Palette: Background #EFF1F5 | Foreground #4C4F69 | Accent #8839EF"
        }
        _ => "Choose from 9 curated OKLCH and classic IDE color palettes",
    }
}

// ---------------------------------------------------------------------------
// Core Settings Primitives
// ---------------------------------------------------------------------------

/// Formats a numeric setting cleanly: integers without `.0`, decimals trimmed to at most 2 places.
#[must_use]
pub(crate) fn format_setting_number(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let rounded = (v * 100.0).round() / 100.0;
    let normalized = if rounded.abs() < 1e-9 { 0.0 } else { rounded };
    if (normalized - normalized.round()).abs() < 1e-6 {
        format!("{:.0}", normalized.round())
    } else {
        let s = format!("{normalized:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Parses a user-typed numeric setting, rejects non-finite inputs, clamps to `[min, max]`,
/// and rounds to at most 2 decimal places.
#[must_use]
pub(crate) fn parse_and_clamp_setting_number(raw: &str, min: f64, max: f64) -> Option<f64> {
    let cleaned = raw
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%' || c.is_whitespace());
    let parsed = cleaned.parse::<f64>().ok()?;
    if !parsed.is_finite() {
        return None;
    }
    let clamped = parsed.clamp(min, max);
    let rounded = ((clamped * 100.0).round() / 100.0).clamp(min, max);
    let normalized = if rounded.abs() < 1e-9 { 0.0 } else { rounded };
    Some(normalized)
}

/// Editable `[ − | editable value | unit | + ]` typed numeric unit input field.
///
/// Users can type any custom numeric value directly into the box (committing on Enter or focus
/// loss with clamping and invalid-input recovery) OR click `−` / `+` to step cleanly.
#[allow(clippy::too_many_arguments)]
fn number_unit_field(
    label: &'static str,
    input_test_id: &'static str,
    dec_test_id: &'static str,
    inc_test_id: &'static str,
    read_val: impl Fn() -> f64 + Copy + 'static,
    (min, max): (f64, f64),
    step: f64,
    unit: &'static str,
    write_val: impl Fn(f64) + Copy + 'static,
) -> impl IntoElement {
    let draft = signal(format_setting_number(untracked(read_val)));
    let focused = signal(false);
    let input_ref = element_ref();

    effect(move || {
        let v = read_val();
        if !focused.get() {
            let formatted = format_setting_number(v);
            if untracked(|| draft.get()) != formatted {
                draft.set(formatted);
            }
        }
    });

    let commit = move || {
        let raw = untracked(|| draft.get());
        if let Some(v) = parse_and_clamp_setting_number(&raw, min, max) {
            write_val(v);
            draft.set(format_setting_number(v));
        } else {
            draft.set(format_setting_number(untracked(read_val)));
        }
    };

    input_ref.on_focus_in(move || focused.set(true));
    input_ref.on_focus_out(move || {
        focused.set(false);
        commit();
    });

    let step_by = move |delta: f64| {
        let base = parse_and_clamp_setting_number(&untracked(|| draft.get()), min, max)
            .unwrap_or_else(|| untracked(read_val));
        let next = ((base + delta).clamp(min, max) * 100.0).round() / 100.0;
        let next = next.clamp(min, max);
        write_val(next);
        draft.set(format_setting_number(next));
    };

    let dec_a11y = format!("Decrease {label}");
    let inc_a11y = format!("Increase {label}");
    let at_min = move || read_val() <= min + 1e-6;
    let at_max = move || read_val() >= max - 1e-6;

    view()
        .flex_row()
        .items_center()
        .h(px(32.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || {
            if focused.get() {
                theme().ring
            } else {
                theme().input
            }
        })
        .bg(move || theme().background)
        .overflow_hidden()
        .child(
            button()
                .test_id(dec_test_id)
                .accessibility_label(dec_a11y)
                .disabled(at_min)
                .cursor(Cursor::Pointer)
                .on_press(move || step_by(-step))
                .w(px(24.0))
                .h_full()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_r_1()
                .border_r_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.75))
                .disabled_style(|s| s.opacity(0.38))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("−")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            input()
                .test_id(input_test_id)
                .value(move || draft.get())
                .element_ref(&input_ref)
                .on_change(move |s: &str| draft.set(s.to_owned()))
                .on_submit(move |_: &str| commit())
                .label(label)
                .auto_correct(false)
                .text_color(move || theme().foreground)
                .caret_color(|| color(theme().primary))
                .text_size(px(13.0))
                .tabular_nums()
                .w(px(54.0))
                .px_2(),
        )
        .child(
            text(unit)
                .text_size(px(12.0))
                .text_color(move || theme().muted_foreground)
                .pr(px(6.0)),
        )
        .child(
            button()
                .test_id(inc_test_id)
                .accessibility_label(inc_a11y)
                .disabled(at_max)
                .cursor(Cursor::Pointer)
                .on_press(move || step_by(step))
                .w(px(24.0))
                .h_full()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_l_1()
                .border_l_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.75))
                .disabled_style(|s| s.opacity(0.38))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("+")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

/// Recessed segmented control track (`rounded(8px)`, `bg(muted)`).
fn segmented() -> View {
    view()
        .flex_row()
        .flex_wrap()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(8.0))
        .bg(move || theme().muted)
}

/// One segment inside [`segmented`].
fn segment_item(
    label: &'static str,
    test_id: Option<&'static str>,
    chosen: impl Fn() -> bool + Copy + 'static,
    choose: impl Fn() + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    let mut btn = toggle()
        .pressed(chosen)
        .accessibility_label(label)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_change(move |_: &bool| choose())
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px_3()
        .rounded(px(CONTROL_RADIUS))
        .items_center()
        .justify_center()
        .pressed_style(|s| s.bg(move || theme().background).shadow_sm())
        .hover(move |s| {
            s.bg(move || {
                if chosen() {
                    theme().background
                } else {
                    theme().accent
                }
            })
        })
        .active(|s| s.opacity(0.84))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(text(label).text_size(px(13.0)).text_color(move || {
            if chosen() {
                theme().popover_foreground
            } else if hovered.get() {
                theme().accent_foreground
            } else {
                theme().muted_foreground
            }
        }));
    if let Some(tid) = test_id {
        btn = btn.test_id(tid);
    }
    btn
}

/// Compact bordered secondary action button for Settings controls.
fn settings_action_btn(
    label: &'static str,
    test_id: Option<&'static str>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .h(px(32.0))
        .px_3()
        .rounded(px(CONTROL_RADIUS))
        .items_center()
        .justify_center()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        );
    if let Some(tid) = test_id {
        btn = btn.test_id(tid);
    }
    btn
}

/// Compact primary-filled button for explicit Save / Apply actions on path inputs.
fn settings_primary_btn(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .h(px(32.0))
        .px_3()
        .rounded(px(CONTROL_RADIUS))
        .items_center()
        .justify_center()
        .bg(move || theme().primary)
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// Builds a grouped settings card from `items`, filtering row-by-row when `query` is `Some`.
fn card_from_rows(
    title: &'static str,
    card_test_id: Option<&'static str>,
    query: Option<&str>,
    items: Vec<SettingRow>,
) -> Option<View> {
    let tokens: Vec<&str> = query
        .map(|q| q.split_whitespace().collect())
        .unwrap_or_default();
    let card_title_matches = if tokens.is_empty() {
        true
    } else {
        let title_l = title.to_ascii_lowercase();
        tokens.iter().all(|tok| title_l.contains(tok))
    };
    let filtered: Vec<SettingRow> = if tokens.is_empty() || card_title_matches {
        items
    } else {
        items
            .into_iter()
            .filter(|item| item.matches(&tokens))
            .collect()
    };
    if filtered.is_empty() {
        return None;
    }
    let rows = filtered
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let divider = if idx == 0 {
                RowDivider::First
            } else {
                RowDivider::Divided
            };
            render_setting_row(divider, item)
        })
        .collect();
    Some(settings_card(title, card_test_id, rows))
}

/// A titled group of hairline-divided rows inside a rounded popover card.
fn settings_card(title: &'static str, card_test_id: Option<&'static str>, rows: Vec<View>) -> View {
    let mut body = view()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().popover)
        .overflow_hidden();
    for row in rows {
        body = body.child(row);
    }
    let mut wrapper = view()
        .gap(px(8.0))
        .child(
            text(title)
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        .child(body);
    if let Some(tid) = card_test_id {
        wrapper = wrapper.test_id(tid);
    }
    wrapper
}

/// Renders one setting row inside a card: label and description on the left, control on the right
/// (or stacked cleanly when `item.stacked` is set for multi-row path/pack controls).
fn render_setting_row(divider: RowDivider, item: SettingRow) -> View {
    let label_col = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            text(item.label)
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(match item.dynamic_hint {
            Some(el) => el,
            None => text(item.hint)
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground)
                .into_element(),
        });

    let base = if item.stacked {
        view()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(label_col)
            .child(item.control)
    } else {
        view()
            .flex_row()
            .items_center()
            .gap(px(16.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(label_col)
            .child(view().flex_shrink_0().child(item.control))
    };

    let base = if let Some(flag) = item.enabled_by {
        base.opacity(move || if flag.get() { 1.0_f32 } else { 0.48_f32 })
    } else {
        base
    };

    match divider {
        RowDivider::First => base,
        RowDivider::Divided => base.border_t_1().border_t_color(move || theme().border),
    }
}

/// Creates a standard boolean toggle row backed by a reactive `Signal<bool>`.
fn bool_row(
    test_id: Option<&'static str>,
    label: &'static str,
    hint: &'static str,
    keywords: &'static str,
    sig: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> SettingRow {
    let sw = toggle_switch(test_id, label, sig, move || {
        sig.update(|v| *v = !*v);
        on_change();
    });
    SettingRow::new(label, hint, keywords, sw)
}

/// Creates a status-badged command toggle row (Privacy Shield, Offline Mode, Workspace Trust).
#[allow(clippy::too_many_arguments)]
fn command_bool_row(
    test_id: Option<&'static str>,
    label: &'static str,
    hint: &'static str,
    keywords: &'static str,
    sig: Signal<bool>,
    on_label: &'static str,
    off_label: &'static str,
    on_toggle: impl Fn() + Copy + 'static,
) -> SettingRow {
    let ctrl = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(pill_badge(move || {
            if sig.get() {
                on_label.to_owned()
            } else {
                off_label.to_owned()
            }
        }))
        .child(toggle_switch(test_id, label, sig, on_toggle));
    SettingRow::new(label, hint, keywords, ctrl)
}

// ---------------------------------------------------------------------------
// Sidebar & Page Heading
// ---------------------------------------------------------------------------

/// Subtle muted group caption in the settings sidebar (`General`, `Advanced`).
fn sidebar_group_label(label: &'static str) -> View {
    view().px(px(8.0)).pt(px(8.0)).pb(px(4.0)).child(
        text(label)
            .role(AccessibilityRole::Header)
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || theme().muted_foreground),
    )
}

/// Live search field embedded right inside the left sidebar header.
fn sidebar_search_field(search_query: Signal<String>) -> View {
    let has_query = move || search_query.with(|q| !q.is_empty());
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(34.0))
        .px(px(8.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .focus_within(|s| s.border_color(move || theme().ring))
        .bg(move || theme().background)
        .child(icon_view_tinted(Icon::Search, 15.0, move || {
            theme().muted_foreground
        }))
        .child(
            input()
                .test_id("settings-search-input")
                .flex_1()
                .min_w(px(0.0))
                .placeholder("Search settings...")
                .label("Search settings...")
                .auto_correct(false)
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .text_size(px(13.5))
                .text_color(move || theme().foreground)
                .value(move || search_query.get())
                .on_change(move |value: &str| search_query.set(value.to_owned())),
        )
        .child(when(has_query, move || {
            close_x_button("Clear Search", 18.0, 10.0, 9.0, move || {
                search_query.set(String::new());
            })
        }))
}

/// One section row in the left sidebar with clean rounded active fill.
fn sidebar_row(
    section: SettingsCategory,
    active_section: Signal<SettingsCategory>,
    search_query: Signal<String>,
    confirming_reset: Signal<bool>,
) -> impl IntoElement {
    let active =
        move || search_query.with(|q| q.trim().is_empty()) && active_section.get() == section;
    button()
        .test_id(section.sidebar_test_id())
        .accessibility_label(format!("Settings Category: {}", section.label()))
        .selected(active)
        .cursor(Cursor::Pointer)
        .on_press(move || {
            confirming_reset.set(false);
            active_section.set(section);
            search_query.set(String::new());
        })
        .w_full()
        .h(px(SIDEBAR_ROW_HEIGHT))
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .rounded(px(8.0))
        .style_when(active, |s| s.bg(move || theme().accent))
        .hover(move |s| {
            s.bg(move || {
                if active() {
                    theme().accent
                } else {
                    theme().sidebar_accent
                }
            })
        })
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(if section == SettingsCategory::About {
            about_info_icon_view(16.0, move || {
                if active() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            })
            .into_element()
        } else {
            icon_view_tinted(section.icon(), 16.0, move || {
                if active() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            })
            .into_element()
        })
        .child(
            text(section.label())
                .flex_1()
                .text_left()
                .number_of_lines(1u32)
                .text_size(px(13.5))
                .style_when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                .text_color(move || {
                    if active() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

/// Left sidebar with Settings title, embedded live search box, grouped General/Advanced nav list,
/// and footer with auto-save caption + "Open settings.json" + "Reset All Defaults".
fn settings_sidebar(
    active_section: Signal<SettingsCategory>,
    search_query: Signal<String>,
    on_open_settings_file: impl Fn() + Copy + 'static,
    on_reset_all_defaults: impl Fn() + Copy + 'static,
) -> View {
    let confirming_reset = signal(false);
    let mut nav_list = view()
        .gap(px(2.0))
        .px(px(10.0))
        .py(px(4.0))
        .child(sidebar_group_label("General"));
    for section in SettingsCategory::GENERAL {
        nav_list = nav_list.child(sidebar_row(
            section,
            active_section,
            search_query,
            confirming_reset,
        ));
    }
    nav_list = nav_list
        .child(
            view()
                .my(px(8.0))
                .mx(px(8.0))
                .h(px(1.0))
                .bg(move || theme().border),
        )
        .child(sidebar_group_label("Advanced"));
    for section in SettingsCategory::ADVANCED {
        nav_list = nav_list.child(sidebar_row(
            section,
            active_section,
            search_query,
            confirming_reset,
        ));
    }

    let header = view()
        .px(px(16.0))
        .pt(px(18.0))
        .pb(px(12.0))
        .gap(px(10.0))
        .child(
            text("Settings")
                .text_size(px(16.0))
                .font_weight(FontWeight::BOLD)
                .text_color(move || theme().sidebar_foreground),
        )
        .child(sidebar_search_field(search_query));

    let footer = view()
        .p(px(12.0))
        .gap(px(8.0))
        .border_t_1()
        .border_t_color(move || theme().border)
        .child(
            text("Changes save automatically")
                .text_size(px(12.5))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            button()
                .test_id("settings-open-json-btn")
                .accessibility_label("Open settings.json")
                .cursor(Cursor::Pointer)
                .on_press(on_open_settings_file)
                .w_full()
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(CONTROL_RADIUS))
                .items_center()
                .justify_center()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("Open settings.json")
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().sidebar_foreground),
                ),
        )
        .child(when(
            move || !confirming_reset.get(),
            move || {
                button()
                    .test_id("settings-reset-defaults-btn")
                    .accessibility_label("Reset All Defaults")
                    .cursor(Cursor::Pointer)
                    .on_press(move || confirming_reset.set(true))
                    .w_full()
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(CONTROL_RADIUS))
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(move || theme().sidebar_accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text("Reset All Defaults")
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(when(
            move || confirming_reset.get(),
            move || {
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        button()
                            .test_id("settings-reset-defaults-confirm-btn")
                            .accessibility_label("Confirm Reset All Defaults")
                            .cursor(Cursor::Pointer)
                            .on_press(move || {
                                confirming_reset.set(false);
                                on_reset_all_defaults();
                            })
                            .flex_1()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(CONTROL_RADIUS))
                            .items_center()
                            .justify_center()
                            .bg(move || theme().destructive)
                            .hover(|s| s.opacity(0.90))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text("Confirm Reset?")
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        let t = theme();
                                        t.color("destructive-foreground")
                                            .unwrap_or(t.primary_foreground)
                                    }),
                            ),
                    )
                    .child(
                        button()
                            .test_id("settings-reset-defaults-cancel-btn")
                            .accessibility_label("Cancel Reset")
                            .cursor(Cursor::Pointer)
                            .on_press(move || confirming_reset.set(false))
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(CONTROL_RADIUS))
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().background)
                            .hover(|s| s.bg(move || theme().sidebar_accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text("Cancel")
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().sidebar_foreground),
                            ),
                    )
            },
        ));

    view()
        .test_id("settings-sidebar")
        .w(px(SIDEBAR_WIDTH))
        .flex_shrink_0()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_r_color(move || theme().border)
        .child(header)
        .child(
            scroll()
                .smooth_wheel(true)
                .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
                .flex_1()
                .min_h(px(0.0))
                .child(nav_list),
        )
        .child(footer)
}

/// Docs-style page heading: 24px SemiBold section title + 13.5px muted summary + top-right close button.
fn page_heading(
    title: &'static str,
    summary: &'static str,
    on_close: impl Fn() + Copy + 'static,
) -> View {
    view()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(16.0))
        .pb(px(4.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(6.0))
                .child(
                    text(title)
                        .role(AccessibilityRole::Header)
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .letter_spacing(px(-0.4))
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(summary)
                        .text_size(px(13.5))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(close_x_button(
            "Close",
            28.0,
            13.0,
            CONTROL_RADIUS,
            on_close,
        ))
}

// ---------------------------------------------------------------------------
// Section 1: Appearance (Theme Picker, Light/Dark, App Icon, Icon Packs, Icon Size, Preview Paper)
// ---------------------------------------------------------------------------

fn theme_family_picker(
    family_idx: Signal<usize>,
    dark_mode: Signal<bool>,
    on_select_family: impl Fn(usize) + Copy + 'static,
) -> impl IntoElement {
    let open = signal(false);

    let trigger = button()
        .test_id("setting-theme-family-trigger")
        .accessibility_label("Color Theme")
        .cursor(Cursor::Pointer)
        .h(px(34.0))
        .min_w(px(220.0))
        .max_w(px(260.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(dynamic(move || {
            let fam = FAMILIES[family_idx.get() % FAMILIES.len()];
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w(px(0.0))
                .child(theme_swatch_badge(fam.id, dark_mode))
                .child(
                    text(fam.label)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
        }))
        .child(icon_view_tinted(Icon::ChevronDown, 13.0, move || {
            theme().muted_foreground
        }));

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *ev {
                open.set(next);
            }
        })
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(4.0))
        .margin(px(8.0))
        .trigger(trigger)
        .child({
            let list = dynamic(move || {
                let current_idx = family_idx.get() % FAMILIES.len();
                FAMILIES
                    .iter()
                    .enumerate()
                    .fold(view().gap(px(2.0)), |col, (idx, fam)| {
                        let selected = current_idx == idx;
                        col.child(
                            button()
                                .accessibility_label(fam.label)
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    on_select_family(idx);
                                    open.set(false);
                                })
                                .w_full()
                                .h(px(32.0))
                                .px_2p5()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .rounded(px(6.0))
                                .bg(move || {
                                    if selected {
                                        theme().accent
                                    } else {
                                        Hsla::transparent_black().into()
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .child(theme_swatch_badge(fam.id, dark_mode))
                                        .child(
                                            text(fam.label)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(13.0))
                                                .font_weight(if selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    view()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .items_center()
                                        .justify_center()
                                        .child(when(move || selected, || check_mark_view(13.0))),
                                ),
                        )
                    })
            });
            view()
                .w(px(248.0))
                .p(px(6.0))
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
                .child(scroll().smooth_wheel(true).max_h(px(280.0)).child(list))
        })
}

fn preview_bg_dropdown(
    preview_bg_theme: Signal<PreviewBackgroundTheme>,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
) -> impl IntoElement {
    let open = signal(false);

    let trigger = button()
        .test_id("setting-preview-bg-trigger")
        .accessibility_label("Typst Preview Paper & Reading Theme")
        .cursor(Cursor::Pointer)
        .h(px(34.0))
        .min_w(px(220.0))
        .max_w(px(260.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(dynamic(move || {
            let cur = preview_bg_theme.get();
            let pal = cur.palette();
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w(px(0.0))
                .child(
                    view()
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex_shrink(0.0)
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(rgb_swatch_to_hsla(pal.paper))
                        .items_center()
                        .justify_center()
                        .child(
                            text("A")
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb_swatch_to_hsla(pal.ink)),
                        ),
                )
                .child(
                    text(cur.label())
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
        }))
        .child(icon_view_tinted(Icon::ChevronDown, 13.0, move || {
            theme().muted_foreground
        }));

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *ev {
                open.set(next);
            }
        })
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(4.0))
        .margin(px(8.0))
        .trigger(trigger)
        .child({
            let list = dynamic(move || {
                let current = preview_bg_theme.get();
                PreviewBackgroundTheme::ALL
                    .into_iter()
                    .fold(view().gap(px(2.0)), |col, choice| {
                        let selected = current == choice;
                        let pal = choice.palette();
                        col.child(
                            button()
                                .accessibility_label(format!(
                                    "Settings Preview Background: {}",
                                    choice.label()
                                ))
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    on_select_preview_bg(choice);
                                    open.set(false);
                                })
                                .w_full()
                                .h(px(32.0))
                                .px_2p5()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .rounded(px(6.0))
                                .bg(move || {
                                    if selected {
                                        theme().accent
                                    } else {
                                        Hsla::transparent_black().into()
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .child(
                                            view()
                                                .w(px(18.0))
                                                .h(px(18.0))
                                                .flex_shrink(0.0)
                                                .rounded(px(4.0))
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .bg(rgb_swatch_to_hsla(pal.paper))
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    text("A")
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb_swatch_to_hsla(pal.ink)),
                                                ),
                                        )
                                        .child(
                                            text(choice.label())
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(13.0))
                                                .font_weight(if selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    view()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .items_center()
                                        .justify_center()
                                        .child(when(move || selected, || check_mark_view(13.0))),
                                ),
                        )
                    })
            });
            view()
                .w(px(248.0))
                .p(px(6.0))
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
                .child(scroll().smooth_wheel(true).max_h(px(280.0)).child(list))
        })
}

/// Application icon dropdown popover (`280px` wide, live `26x26` icons, checkmark).
fn app_icon_picker(
    app_icon_style: Signal<AppIconStyle>,
    on_select_app_icon: impl Fn(AppIconStyle) + Copy + 'static,
) -> impl IntoElement {
    let open = signal(false);

    let trigger = button()
        .test_id("setting-app-icon-trigger")
        .accessibility_label("Application Icon")
        .cursor(Cursor::Pointer)
        .min_w(px(200.0))
        .max_w(px(280.0))
        .h(px(38.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .flex_1()
                .min_w(px(0.0))
                .child(
                    image(move || app_icon_style.get().data_uri())
                        .w(px(26.0))
                        .h(px(26.0))
                        .flex_shrink(0.0)
                        .rounded(px(5.0))
                        .object_fit(ResizeMode::Contain)
                        .accessibility_elements_hidden(true),
                )
                .child(
                    text(move || app_icon_style.get().label())
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .child(icon_view_tinted(Icon::ChevronDown, 13.0, move || {
            theme().muted_foreground
        }));

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *ev {
                open.set(next);
            }
        })
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(4.0))
        .margin(px(8.0))
        .trigger(trigger)
        .child({
            let list = AppIconStyle::ALL
                .into_iter()
                .fold(view().gap(px(2.0)), |col, style| {
                    let selected = move || app_icon_style.get() == style;
                    let is_default = style == AppIconStyle::Icon01;
                    let item_label = if is_default {
                        format!("{} (Default)", style.label())
                    } else {
                        style.label().to_owned()
                    };
                    col.child(
                        button()
                            .test_id(app_icon_option_test_id(style))
                            .accessibility_label(format!("Application Icon {}", style.label()))
                            .on_press(move || {
                                on_select_app_icon(style);
                                open.set(false);
                            })
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .h(px(36.0))
                            .px_2p5()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .rounded(px(6.0))
                            .bg(move || {
                                if selected() {
                                    theme().accent
                                } else {
                                    Hsla::transparent_black().into()
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.0))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        image(style.data_uri())
                                            .w(px(26.0))
                                            .h(px(26.0))
                                            .flex_shrink(0.0)
                                            .rounded(px(5.0))
                                            .object_fit(ResizeMode::Contain)
                                            .accessibility_elements_hidden(true),
                                    )
                                    .child(
                                        text(item_label)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if selected() {
                                                    theme().foreground
                                                } else {
                                                    theme().popover_foreground
                                                }
                                            }),
                                    ),
                            )
                            .child(
                                view()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .flex_shrink(0.0)
                                    .items_center()
                                    .justify_center()
                                    .child(when(selected, || check_mark_view(13.0))),
                            ),
                    )
                });

            view()
                .w(px(280.0))
                .p(px(4.0))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
                .child(scroll().smooth_wheel(true).max_h(px(280.0)).child(list))
        })
}

/// Compact vertical left-rail icon pack selector
/// (`36px` tall rows with live 5-icon preview strip + pack label + checkmark).
fn rail_icon_pack_picker(
    rail_icon_pack: Signal<RailIconPack>,
    sync_icons_with_theme: Signal<bool>,
    family_idx: Signal<usize>,
    on_select_rail_pack: impl Fn(RailIconPack) + Copy + 'static,
) -> impl IntoElement {
    const PREVIEW_ICONS: [RailIcon; 5] = [
        RailIcon::Home,
        RailIcon::Explorer,
        RailIcon::Workspaces,
        RailIcon::Search,
        RailIcon::TypstStudio,
    ];

    RailIconPack::ALL
        .into_iter()
        .fold(view().w_full().gap(px(6.0)), |col, pack| {
            let selected = move || rail_icon_pack.get() == pack;
            let preview_strip = PREVIEW_ICONS.into_iter().fold(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .flex_shrink(0.0),
                |strip, ic| {
                    strip.child(rail_icon_view_themed(
                        ic,
                        move || pack,
                        move || sync_icons_with_theme.get(),
                        move || family_idx.get(),
                        move || 18.0,
                        move || theme().foreground,
                    ))
                },
            );
            col.child(
                button()
                    .test_id(rail_icon_pack_test_id(pack))
                    .accessibility_label(format!("Left Sidebar Toolbar Icons: {}", pack.label()))
                    .cursor(Cursor::Pointer)
                    .selected(selected)
                    .on_press(move || on_select_rail_pack(pack))
                    .w_full()
                    .h(px(36.0))
                    .px_2p5()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(move || {
                        if selected() {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if selected() {
                            theme().accent
                        } else {
                            theme().background
                        }
                    })
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(preview_strip)
                            .child(
                                text(pack.label())
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if selected() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        view()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink(0.0)
                            .items_center()
                            .justify_center()
                            .child(when(selected, || check_mark_view(13.0))),
                    ),
            )
        })
}

/// Compact vertical picker for Toolbar & Panel Icon styles matching `rail_icon_pack_picker`.
fn toolbar_icon_style_picker(
    toolbar_icon_style: Signal<ToolbarIconStyle>,
    sync_icons_with_theme: Signal<bool>,
    family_idx: Signal<usize>,
    on_select_toolbar_icon_style: impl Fn(ToolbarIconStyle) + Copy + 'static,
) -> impl IntoElement {
    const PREVIEW_ICONS: [Icon; 5] = [
        Icon::Folder,
        Icon::Search,
        Icon::BookOpen,
        Icon::Sparkles,
        Icon::Settings,
    ];

    ToolbarIconStyle::ALL
        .into_iter()
        .fold(view().w_full().gap(px(6.0)), |col, style| {
            let selected = move || toolbar_icon_style.get() == style;
            let preview_strip = PREVIEW_ICONS.into_iter().fold(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .flex_shrink(0.0),
                |strip, ic| {
                    strip.child(icon_view_preview_style(
                        ic,
                        17.0,
                        style,
                        move || sync_icons_with_theme.get(),
                        move || family_idx.get(),
                    ))
                },
            );
            col.child(
                button()
                    .test_id(toolbar_icon_style_test_id(style))
                    .accessibility_label(format!("Toolbar and Panel Icons: {}", style.label()))
                    .cursor(Cursor::Pointer)
                    .selected(selected)
                    .on_press(move || on_select_toolbar_icon_style(style))
                    .w_full()
                    .h(px(36.0))
                    .px_2p5()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(move || {
                        if selected() {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if selected() {
                            theme().accent
                        } else {
                            theme().background
                        }
                    })
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(preview_strip)
                            .child(
                                text(style.label())
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if selected() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        view()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink(0.0)
                            .items_center()
                            .justify_center()
                            .child(when(selected, || check_mark_view(13.0))),
                    ),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn appearance_cards(
    state: SettingsModalState,
    query: Option<&str>,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_app_icon: impl Fn(AppIconStyle) + Copy + 'static,
    on_select_rail_pack: impl Fn(RailIconPack) + Copy + 'static,
    on_select_toolbar_icon_style: impl Fn(ToolbarIconStyle) + Copy + 'static,
    on_toggle_sync_icons_with_theme: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_tab_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_ui_zoom_pct: impl Fn(u16) + Copy + 'static,
    on_set_ui_font_size_px: impl Fn(u16) + Copy + 'static,
) -> Vec<View> {
    let family_idx = state.family_idx;
    let dark_mode = state.dark_mode;
    let typst_icon_size_px = state.typst_icon_size_px;
    let tab_icon_size_px = state.tab_icon_size_px;
    let ui_zoom_pct = state.ui_zoom_pct;
    let ui_font_size_px = state.ui_font_size_px;

    let appearance_bar = segmented()
        .child(segment_item(
            "Light Mode",
            Some("setting-appearance-light"),
            move || !dark_mode.get(),
            move || on_set_dark_mode(false),
        ))
        .child(segment_item(
            "Dark Mode",
            Some("setting-appearance-dark"),
            move || dark_mode.get(),
            move || on_set_dark_mode(true),
        ));

    let theme_hint = text(move || {
        let fam = FAMILIES[family_idx.get() % FAMILIES.len()];
        active_palette_summary(fam.id, dark_mode.get())
    })
    .text_size(px(13.0))
    .text_color(move || theme().muted_foreground);

    let theme_rows = vec![
        SettingRow::new(
            "Color Theme",
            "Choose from 9 curated OKLCH and classic IDE palettes (Dracula, Material, Tokyo Night, Catppuccin)",
            "theme color palette dracula material tokyo night catppuccin crimson forest paper amethyst cobalt",
            theme_family_picker(family_idx, dark_mode, on_select_family),
        )
        .with_dynamic_hint(theme_hint),
        SettingRow::new(
            "Appearance",
            "Switch cleanly between Light Mode and Dark Mode across the interface and icons",
            "appearance light dark night mode scheme",
            appearance_bar,
        ),
        SettingRow::new(
            "Interface Scale",
            "Scale the entire user interface, toolbars, sidebars, and menus (50% to 300%, default 100%)",
            "interface ui scale zoom magnification dpi overall resize percent",
            number_unit_field(
                "Interface Scale",
                "setting-ui-zoom-input",
                "setting-ui-zoom-dec",
                "setting-ui-zoom-inc",
                move || f64::from(ui_zoom_pct.get()),
                (f64::from(MIN_UI_ZOOM_PCT), f64::from(MAX_UI_ZOOM_PCT)),
                f64::from(UI_ZOOM_STEP_PCT),
                "%",
                move |v| on_set_ui_zoom_pct(v.round() as u16),
            ),
        ),
        SettingRow::new(
            "UI Font Size",
            "Base font size for interface labels, menus, and sidebars (10 to 24 px, default 14 px)",
            "ui interface font size text scale pixels",
            number_unit_field(
                "UI Font Size",
                "setting-ui-font-size-input",
                "setting-ui-font-size-dec",
                "setting-ui-font-size-inc",
                move || f64::from(ui_font_size_px.get()),
                (
                    f64::from(MIN_UI_FONT_SIZE_PX),
                    f64::from(MAX_UI_FONT_SIZE_PX),
                ),
                f64::from(UI_FONT_SIZE_STEP_PX),
                "px",
                move |v| on_set_ui_font_size_px(v.round() as u16),
            ),
        ),
        SettingRow::new(
            "Typst Preview Paper & Reading Theme",
            "Default paper background and ink tint for live Typst document previews",
            "typst preview background paper sepia charcoal espresso oled reading theme",
            preview_bg_dropdown(state.editor.preview_bg_theme, on_select_preview_bg),
        ),
    ];

    let sync_sig = state.sync_icons_with_theme;
    let icon_rows = vec![
        SettingRow::new(
            "Application Icon",
            "Choose from 12 flagship editions to hot-swap taskbar, window, Start Menu, and Desktop icons immediately",
            "application app icon taskbar start menu desktop edition swap",
            app_icon_picker(state.app_icon_style, on_select_app_icon),
        ),
        bool_row(
            Some("setting-sync-icon-colors"),
            "Sync Icon Colors with Active Theme",
            "Automatically harmonize sidebar, toolbar, and workspace icon colors with the active theme family",
            "sync icon colors follow theme coloring palette",
            sync_sig,
            move || on_toggle_sync_icons_with_theme(sync_sig.get_untracked()),
        ),
        SettingRow::new(
            "Left Sidebar Icon Pack",
            "Switch the left activity rail and Home button between Ecclesia Model (default) and 4 alternate packs",
            "left sidebar rail icon pack ecclesia pastel duotone blueprint sculpted classic tactile",
            rail_icon_pack_picker(
                state.rail_icon_pack,
                sync_sig,
                family_idx,
                on_select_rail_pack,
            ),
        )
        .stacked(),
        SettingRow::new(
            "Toolbar & Panel Icons",
            "Switch all 49 toolbar, Explorer, panel, and Typst Studio icons between Ecclesia Model and Monochrome",
            "toolbar panel icons ecclesia model monochrome",
            toolbar_icon_style_picker(
                state.toolbar_icon_style,
                sync_sig,
                family_idx,
                on_select_toolbar_icon_style,
            ),
        )
        .stacked(),
        SettingRow::new(
            "Toolbar, Sidebar & Math Icons Size",
            "Enter an exact pixel size (12 to 36 px, default 20 px) for toolbar, left rail, and preview bar icons",
            "toolbar sidebar math icon size px resize scale unit",
            number_unit_field(
                "Toolbar, Sidebar & Math Icons Size",
                "setting-toolbar-icon-size-input",
                "setting-toolbar-icon-size-dec",
                "setting-toolbar-icon-size-inc",
                move || f64::from(typst_icon_size_px.get()),
                (
                    f64::from(TYPST_ICON_SIZE_MIN),
                    f64::from(TYPST_ICON_SIZE_MAX),
                ),
                f64::from(TYPST_ICON_SIZE_STEP),
                "px",
                move |v| on_set_icon_size(v.round() as u16),
            ),
        ),
        SettingRow::new(
            "Open Tab Filetype Icon Size",
            "Enter an exact pixel size (12 to 32 px, default 20 px matching the Home icon) for filetype icons on opened file tabs",
            "open tab filetype icon size px titlebar file badge scale unit",
            number_unit_field(
                "Open Tab Filetype Icon Size",
                "setting-tab-icon-size-input",
                "setting-tab-icon-size-dec",
                "setting-tab-icon-size-inc",
                move || f64::from(tab_icon_size_px.get()),
                (f64::from(TAB_ICON_SIZE_MIN), f64::from(TAB_ICON_SIZE_MAX)),
                f64::from(TAB_ICON_SIZE_STEP),
                "px",
                move |v| on_set_tab_icon_size(v.round() as u16),
            ),
        ),
    ];

    let mut cards = Vec::new();
    if let Some(c) = card_from_rows("Theme & Appearance", None, query, theme_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows("Icons & Sizing", None, query, icon_rows) {
        cards.push(c);
    }
    cards
}

// ---------------------------------------------------------------------------
// Section 2: Home Page (Exact Pixel Unit Inputs + Live Scale Preview)
// ---------------------------------------------------------------------------

fn home_page_cards(
    state: SettingsModalState,
    query: Option<&str>,
    on_set_start_page_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_start_page_font_size: impl Fn(u16) + Copy + 'static,
) -> Vec<View> {
    let icon_sig = state.start_page_icon_size_px;
    let font_sig = state.start_page_font_size_px;

    let live_preview = view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .child(dynamic(move || {
            let sz = f32::from(icon_sig.get());
            icon_view(Icon::FileText, sz).into_element()
        }))
        .child(
            text("Open File from Disk...")
                .text_size(move || px(f32::from(font_sig.get())))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(pill_badge(move || {
            format!("Icons {}px | Text {}px", icon_sig.get(), font_sig.get())
        }));

    let rows = vec![
        SettingRow::new(
            "Home Page Icon Size",
            "Icon size across Quick Actions, Workspaces, Open Tabs, and Capabilities (14 to 40 px, default 24 px)",
            "home start page icon size px scale quick actions workspaces",
            number_unit_field(
                "Home Page Icon Size",
                "setting-start-page-icon-size-input",
                "setting-start-page-icon-size-dec",
                "setting-start-page-icon-size-inc",
                move || f64::from(icon_sig.get()),
                (
                    f64::from(START_PAGE_ICON_SIZE_MIN),
                    f64::from(START_PAGE_ICON_SIZE_MAX),
                ),
                f64::from(START_PAGE_ICON_SIZE_STEP),
                "px",
                move |v| on_set_start_page_icon_size(v.round() as u16),
            ),
        ),
        SettingRow::new(
            "Home Page Font Size",
            "Text size across Quick Actions, Workspaces, Open Tabs, and Capability cards (11 to 26 px, default 16 px)",
            "home start page font text size px scale typography",
            number_unit_field(
                "Home Page Font Size",
                "setting-start-page-font-size-input",
                "setting-start-page-font-size-dec",
                "setting-start-page-font-size-inc",
                move || f64::from(font_sig.get()),
                (
                    f64::from(START_PAGE_FONT_SIZE_MIN),
                    f64::from(START_PAGE_FONT_SIZE_MAX),
                ),
                f64::from(START_PAGE_FONT_SIZE_STEP),
                "px",
                move |v| on_set_start_page_font_size(v.round() as u16),
            ),
        ),
        SettingRow::new(
            "Live Scale Preview",
            "Reflects your Home Page icon and font sizes immediately before returning to the Start Page",
            "home start page preview scale live",
            live_preview,
        )
        .stacked(),
    ];

    card_from_rows(
        "Home / Start Page Sizing",
        Some("settings-start-page-sizing-card"),
        query,
        rows,
    )
    .into_iter()
    .collect()
}

// ---------------------------------------------------------------------------
// Section 3: Editor (Typography, Keymap, Reading & Layout, Code Intelligence)
// ---------------------------------------------------------------------------

fn editor_font_family_picker(
    font_family_sig: Signal<String>,
    on_set_font_family: impl Fn(String) + Copy + 'static,
) -> impl IntoElement {
    const CURATED_FONTS: [&str; 6] = [
        "Maple Mono NF",
        "IBM Plex Mono",
        "Cascadia Code",
        "Fira Code",
        "Consolas",
        "Iosevka",
    ];

    let open = signal(false);
    let custom_draft = signal(String::new());

    let trigger = button()
        .test_id("setting-editor-font-family-trigger")
        .accessibility_label("Editor Font Family")
        .cursor(Cursor::Pointer)
        .h(px(34.0))
        .min_w(px(220.0))
        .max_w(px(260.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(move || {
                font_family_sig.with(|f| {
                    let t = f.trim();
                    if t.is_empty() {
                        "Maple Mono NF".to_owned()
                    } else {
                        t.to_owned()
                    }
                })
            })
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || theme().popover_foreground),
        )
        .child(icon_view_tinted(Icon::ChevronDown, 13.0, move || {
            theme().muted_foreground
        }));

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *ev {
                if next {
                    custom_draft.set(font_family_sig.get_untracked());
                }
                open.set(next);
            }
        })
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(4.0))
        .margin(px(8.0))
        .trigger(trigger)
        .child({
            let list = dynamic(move || {
                let active = font_family_sig.get();
                CURATED_FONTS
                    .into_iter()
                    .fold(view().gap(px(2.0)), |col, fam| {
                        let selected = active.trim().eq_ignore_ascii_case(fam);
                        col.child(
                            button()
                                .accessibility_label(format!("Set Editor Font Family to {fam}"))
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    on_set_font_family(fam.to_owned());
                                    open.set(false);
                                })
                                .w_full()
                                .h(px(32.0))
                                .px_2p5()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .rounded(px(6.0))
                                .bg(move || {
                                    if selected {
                                        theme().accent
                                    } else {
                                        Hsla::transparent_black().into()
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text(fam)
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    view()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .items_center()
                                        .justify_center()
                                        .child(when(move || selected, || check_mark_view(13.0))),
                                ),
                        )
                    })
            });

            view()
                .w(px(260.0))
                .p(px(6.0))
                .gap(px(6.0))
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
                .child(list)
                .child(
                    view()
                        .pt(px(6.0))
                        .border_t_1()
                        .border_t_color(move || theme().border)
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            input()
                                .test_id("setting-editor-font-custom-input")
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(30.0))
                                .px_2()
                                .rounded(px(CONTROL_RADIUS))
                                .border_1()
                                .border_color(move || theme().input)
                                .focus(|s| s.border_color(move || theme().ring))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .bg(move || theme().background)
                                .placeholder("Custom font + Enter...")
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .label("Custom Editor Font Family")
                                .auto_correct(false)
                                .text_size(px(12.5))
                                .text_color(move || theme().foreground)
                                .value(move || custom_draft.get())
                                .on_change(move |s: &str| custom_draft.set(s.to_owned()))
                                .on_submit(move |s: &str| {
                                    on_set_font_family(s.to_owned());
                                    open.set(false);
                                }),
                        ),
                )
        })
}

fn editor_cards(
    ed: EditorPreferencesSettings,
    dark_mode: Signal<bool>,
    query: Option<&str>,
    on_set_font_family: impl Fn(String) + Copy + 'static,
    on_set_font_size: impl Fn(f32) + Copy + 'static,
    on_set_input_profile: impl Fn(InputProfile) + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
) -> Vec<View> {
    let font_sig = ed.editor_font_size;
    let profile_sig = ed.input_profile;
    let cur_style = ed.current_line_style;
    let beyond_count = ed.scroll_beyond_last_line_count;

    let profile_seg = segmented()
        .child(segment_item(
            "Standard",
            Some("setting-profile-standard"),
            move || profile_sig.get() == InputProfile::Standard,
            move || on_set_input_profile(InputProfile::Standard),
        ))
        .child(segment_item(
            "Modal",
            Some("setting-profile-modal"),
            move || profile_sig.get() == InputProfile::Modal,
            move || on_set_input_profile(InputProfile::Modal),
        ))
        .child(segment_item(
            "Hybrid",
            Some("setting-profile-hybrid"),
            move || profile_sig.get() == InputProfile::Hybrid,
            move || on_set_input_profile(InputProfile::Hybrid),
        ));

    let current_line_seg = CurrentLineStyle::ALL
        .into_iter()
        .fold(segmented(), |bar, style| {
            let (light_fill, light_border, dark_fill, dark_border) = match style {
                CurrentLineStyle::AccentBand => (
                    [214, 228, 255],
                    [37, 99, 235],
                    [30, 58, 110],
                    [96, 165, 250],
                ),
                CurrentLineStyle::WarmAmber => {
                    ([255, 245, 204], [217, 119, 6], [78, 52, 16], [251, 191, 36])
                }
                CurrentLineStyle::NeutralFramed => (
                    [209, 207, 217],
                    [156, 155, 163],
                    [55, 58, 68],
                    [148, 163, 184],
                ),
                CurrentLineStyle::Off => (
                    [241, 245, 249],
                    [148, 163, 184],
                    [30, 34, 42],
                    [100, 116, 139],
                ),
            };
            let chosen = move || cur_style.get() == style;
            let hovered = signal(false);
            bar.child(
                toggle()
                    .test_id(style.test_id())
                    .pressed(chosen)
                    .accessibility_label(format!("Current Line Highlight: {}", style.label()))
                    .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                    .on_change(move |_: &bool| {
                        cur_style.set(style);
                        on_editor_change();
                    })
                    .cursor(Cursor::Pointer)
                    .h(px(28.0))
                    .px_2p5()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(CONTROL_RADIUS))
                    .pressed_style(|s| s.bg(move || theme().background).shadow_sm())
                    .hover(move |s| {
                        s.bg(move || {
                            if chosen() {
                                theme().background
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .w(px(11.0))
                            .h(px(11.0))
                            .rounded(px(3.0))
                            .bg(move || {
                                rgb_swatch_to_hsla(if dark_mode.get() {
                                    dark_fill
                                } else {
                                    light_fill
                                })
                            })
                            .border(px(1.5))
                            .border_color(move || {
                                rgb_swatch_to_hsla(if dark_mode.get() {
                                    dark_border
                                } else {
                                    light_border
                                })
                            }),
                    )
                    .child(text(style.label()).text_size(px(12.5)).text_color(move || {
                        if chosen() {
                            theme().popover_foreground
                        } else if hovered.get() {
                            theme().accent_foreground
                        } else {
                            theme().muted_foreground
                        }
                    })),
            )
        });

    let typography_rows = vec![
        SettingRow::new(
            "Editor Font Family",
            "Uses native Regular, Bold, and Italic faces (Maple Mono NF bundled by default)",
            "editor font family monospace typeface maple ibm plex cascadia fira consolas",
            editor_font_family_picker(ed.editor_font_family, on_set_font_family),
        ),
        SettingRow::new(
            "Editor Font Size",
            "Enter an exact size in points (9 to 28 pt, default 13 pt), or use Ctrl + Mouse Wheel",
            "editor font size pt points zoom typography",
            number_unit_field(
                "Editor Font Size",
                "setting-editor-font-size-input",
                "setting-editor-font-size-dec",
                "setting-editor-font-size-inc",
                move || f64::from(font_sig.get()),
                (9.0, 28.0),
                1.0,
                "pt",
                move |v| on_set_font_size(v as f32),
            ),
        ),
        SettingRow::new(
            "Keyboard Editing Profile",
            "Switch between Standard shortcuts, Modal editing, or Hybrid mode",
            "keyboard keymap profile standard modal hybrid bindings",
            profile_seg,
        ),
    ];

    let reading_layout_rows = vec![
        bool_row(
            None,
            "Word Wrap (Alt+Z)",
            "Soft-wrap long paragraphs and code lines at the editor viewport width",
            "word wrap soft lines alt+z",
            ed.word_wrap,
            on_editor_change,
        ),
        bool_row(
            None,
            "Show Line Numbers",
            "Display line numbers in the left editor gutter",
            "line numbers gutter margin",
            ed.show_line_numbers,
            on_editor_change,
        ),
        SettingRow::new(
            "Current Line Highlight",
            "Active-line band and framed gutter line-number badge (Accent Band default)",
            "current line highlight active band amber neutral framed gutter",
            current_line_seg,
        )
        .stacked(),
        bool_row(
            None,
            "Scroll Past Last Line",
            "Allow scrolling past the end of the document by up to a chosen number of extra lines",
            "scroll past last line beyond bottom overscroll",
            ed.scroll_beyond_last_line,
            on_editor_change,
        ),
        SettingRow::new(
            "Maximum Lines Past Last Line",
            "Extra blank lines you can scroll past the bottom (0 to 100 lines, default 15 lines)",
            "maximum lines past last line scroll beyond overscroll count",
            number_unit_field(
                "Maximum Lines Past Last Line",
                "setting-scroll-beyond-input",
                "setting-scroll-beyond-dec1",
                "setting-scroll-beyond-inc1",
                move || f64::from(beyond_count.get()),
                (
                    f64::from(SCROLL_BEYOND_LINES_MIN),
                    f64::from(SCROLL_BEYOND_LINES_MAX),
                ),
                1.0,
                "lines",
                move |v| {
                    let clamped =
                        (v.round() as u32).clamp(SCROLL_BEYOND_LINES_MIN, SCROLL_BEYOND_LINES_MAX);
                    beyond_count.set(clamped);
                    on_editor_change();
                },
            ),
        )
        .enabled_by(ed.scroll_beyond_last_line),
        bool_row(
            None,
            "Render Whitespace Characters",
            "Show subtle dot and arrow glyphs for spaces and tabs",
            "whitespace spaces tabs glyphs render",
            ed.show_whitespaces,
            on_editor_change,
        ),
        bool_row(
            None,
            "Offline Spell Check (F7)",
            "Highlight spelling suggestions in prose and comments completely offline",
            "spell check spelling dictionary squiggles f7",
            ed.spell_check_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Auto-Close Brackets & Quotes",
            "Automatically insert closing (), [], {}, \"\", and $ pairs while typing",
            "auto close brackets pairs quotes",
            ed.auto_pairs_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Inline Git Blame",
            "Show subtle author and commit age annotations beside the active line",
            "git blame inline author commit",
            ed.git_blame_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Focus Dim Mode (Alt+Shift+Z)",
            "Dim inactive paragraphs for distraction-free writing",
            "focus dim distraction free writing",
            ed.focus_dim_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Markdown Auto-Preview",
            "Automatically open live side-by-side preview when opening .md documents",
            "markdown preview auto side by side",
            ed.markdown_auto_preview,
            on_editor_change,
        ),
    ];

    let intelligence_rows = vec![
        bool_row(
            None,
            "Sticky Scroll (Alt+Shift+G)",
            "Pin enclosing functions, classes, and Markdown/Typst headings at the top of the editor",
            "sticky scroll pin headings scopes",
            ed.sticky_scroll_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Highlight Selected Word Occurrences",
            "Subtly highlight every matching occurrence of the word or selection under the cursor",
            "highlight selected word occurrences matching",
            ed.auto_highlight_word_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Rainbow Bracket Pair Colorization",
            "Color-code nested (), [], and {} pairs by depth and glow the enclosing pair",
            "rainbow bracket pair colorization depth",
            ed.rainbow_brackets_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Code Map / Minimap & Overview Ruler (Alt+Shift+N)",
            "Display the GPU bird's-eye minimap and diagnostic overview strip beside the editor",
            "code map minimap overview ruler",
            ed.minimap_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Inline Color Swatches",
            "Paint live inline swatches next to #hex, rgb(), hsl(), oklch(), and luma() tokens",
            "inline color swatches hex rgb hsl oklch",
            ed.color_swatches_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Local History & Auto-Timeline on Save (Alt+Shift+Y)",
            "Capture automatic timestamped snapshots on every Ctrl+S for instant diff and restore",
            "local history timeline snapshots save diff restore",
            ed.local_history_enabled,
            on_editor_change,
        ),
        bool_row(
            None,
            "Hide Binary & Build Artifacts in Explorer",
            "Filter out compiled executables and libraries (.exe, .dll, .pdb, .dat) in the file tree",
            "hide binary binaries exe dll explorer artifacts",
            ed.explorer_hide_binaries,
            on_editor_change,
        ),
    ];

    let mut cards = Vec::new();
    if let Some(c) = card_from_rows("Typography & Keymap", None, query, typography_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows(
        "Reading, Writing & Layout",
        None,
        query,
        reading_layout_rows,
    ) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows(
        "Code Intelligence & Visuals",
        None,
        query,
        intelligence_rows,
    ) {
        cards.push(c);
    }
    cards
}

// ---------------------------------------------------------------------------
// Section 4: Typst & Preview
// ---------------------------------------------------------------------------

fn typst_experience_cards(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    query: Option<&str>,
    on_change: impl Fn() + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
) -> Vec<View> {
    let preview_trigger: Signal<u64> = signal(0);
    let cursor_style_seg = CursorMotionStyle::ALL.into_iter().fold(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .p(px(3.0))
            .rounded(px(9.0))
            .border_curve(BorderCurve::Continuous)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().secondary.opacity(0.65)),
        |bar, style| {
            bar.child(segment_item(
                style.label(),
                Some(style.settings_test_id()),
                move || exp.cursor_motion_style.get() == style,
                move || {
                    exp.cursor_motion_style.set(style);
                    preview_trigger.update(|n| *n = n.wrapping_add(1));
                    on_change();
                },
            ))
        },
    );

    let cursor_speed_control = number_unit_field(
        "Cursor Animation Speed",
        "setting-cursor-speed-input",
        "setting-cursor-speed-dec",
        "setting-cursor-speed-inc",
        move || f64::from(exp.cursor_motion_speed_pct.get()),
        (
            f64::from(CURSOR_SPEED_PCT_MIN),
            f64::from(CURSOR_SPEED_PCT_MAX),
        ),
        f64::from(CURSOR_SPEED_PCT_STEP),
        "%",
        move |v| {
            let clamped = clamp_cursor_speed_pct(v.round() as u16);
            exp.cursor_motion_speed_pct.set(clamped);
            preview_trigger.update(|n| *n = n.wrapping_add(1));
            on_change();
        },
    );

    let cursor_trail_control = view()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .child(cursor_style_seg)
        .child(cursor_trail_gallery_view(
            exp.cursor_motion_style,
            exp.cursor_motion_speed_pct,
            exp.cursor_motion_enabled,
            preview_trigger,
            move |style| {
                exp.cursor_motion_style.set(style);
                on_change();
            },
        ));

    let initial_active_conceal_mode = {
        let cur = exp.math_conceal_mode.get_untracked();
        if cur.trim().is_empty() || cur.trim().eq_ignore_ascii_case("off") {
            "medium".to_owned()
        } else {
            cur
        }
    };
    let last_active_conceal_mode = signal(initial_active_conceal_mode);

    let conceal_tier_seg = [
        ("off", "Off"),
        ("basic", "Basic"),
        ("medium", "Medium"),
        ("complex", "Complex"),
    ]
    .into_iter()
    .fold(segmented(), |bar, (mode, label)| {
        bar.child(segment_item(
            label,
            None,
            move || {
                if !exp.math_conceal_enabled.get() {
                    mode == "off"
                } else {
                    exp.math_conceal_mode
                        .with(|m| m.trim().eq_ignore_ascii_case(mode))
                }
            },
            move || {
                if mode != "off" {
                    last_active_conceal_mode.set(mode.to_owned());
                }
                exp.math_conceal_mode.set(mode.to_owned());
                exp.math_conceal_enabled.set(mode != "off");
                on_change();
            },
        ))
    });

    let conceal_switch = toggle_switch(
        None,
        "Inline Math Concealing",
        exp.math_conceal_enabled,
        move || {
            let next_enabled = !exp.math_conceal_enabled.get_untracked();
            exp.math_conceal_enabled.set(next_enabled);
            if next_enabled {
                let cur = exp.math_conceal_mode.get_untracked();
                if cur.trim().is_empty() || cur.trim().eq_ignore_ascii_case("off") {
                    let restored = last_active_conceal_mode.get_untracked();
                    let restored = if restored.trim().is_empty()
                        || restored.trim().eq_ignore_ascii_case("off")
                    {
                        "medium".to_owned()
                    } else {
                        restored
                    };
                    exp.math_conceal_mode.set(restored);
                }
            } else {
                let cur = exp.math_conceal_mode.get_untracked();
                if !cur.trim().is_empty() && !cur.trim().eq_ignore_ascii_case("off") {
                    last_active_conceal_mode.set(cur);
                }
                exp.math_conceal_mode.set("off".to_owned());
            }
            on_change();
        },
    );

    let motion_rows = vec![
        bool_row(
            None,
            "Auto-Compile Typst on Type",
            "Continuously update the live Typst preview in-process as you edit",
            "auto compile typst preview live type",
            ed.typst_auto_compile,
            on_editor_change,
        ),
        bool_row(
            None,
            "Smooth Scrolling",
            "Interpolate wheel and sync scrolling across editor and preview panes",
            "smooth scrolling wheel animation",
            exp.smooth_scrolling,
            on_change,
        ),
        bool_row(
            None,
            "Smooth Cursor & UI Motion",
            "GPU-composited cursor trail while typing or jumping plus smooth panel resize and modal open",
            "smooth cursor panels modals motion animation",
            exp.cursor_motion_enabled,
            on_change,
        ),
        SettingRow::new(
            "Cursor Animation Speed",
            "Adjust cursor trail speed across all 13 styles (40% slower to 200% faster, default 100%)",
            "cursor animation speed trail duration slow fast percent pace timing",
            cursor_speed_control,
        )
        .enabled_by(exp.cursor_motion_enabled),
        SettingRow::new(
            "Cursor Trail Style",
            "Choose from Off or 13 live GPU cursor trails: Elastic, Meteor, Ember, Stardust, Afterglow, Ripple, Ink, Laser, Crosshair, Pulse, Breeze, Dust, and Tornado",
            "cursor trail style smooth motion off elastic warp meteor comet ember blaze stardust sparks afterglow echo ripple ink laser crosshair pulse breeze wind dust tornado vortex",
            cursor_trail_control,
        )
        .stacked()
        .enabled_by(exp.cursor_motion_enabled),
    ];

    let authoring_rows = vec![
        SettingRow::new(
            "Inline Math Concealing",
            "Render Typst $...$ symbols, scripts, and accents inline (reveals on caret line)",
            "inline math conceal symbols scripts",
            conceal_switch,
        ),
        SettingRow::new(
            "Math Conceal Complexity Tier",
            "Control how aggressively Typst math expressions conceal inline",
            "math conceal tier off basic medium complex",
            conceal_tier_seg,
        ),
        bool_row(
            None,
            "Smart Lists & Auto-Renumbering",
            "Continue bullets and enums on Enter and keep numeric Typst lists sequentially numbered",
            "smart lists auto renumber bullets enums",
            exp.auto_renumber_lists,
            on_change,
        ),
        bool_row(
            None,
            "Hover Periscope SVG",
            "Show rendered Tinymist Hover Periscope SVG snapshots inside hover popups",
            "hover periscope svg tooltip tinymist",
            exp.hover_periscope,
            on_change,
        ),
        bool_row(
            None,
            "Image-Preserving Dark Mode",
            "Keep raster photos and figures uninverted while darkening Typst preview pages",
            "image preserving dark mode preview photos",
            exp.preserve_images_in_dark,
            on_change,
        ),
        bool_row(
            None,
            "Opt-in Typst Prose Shortcuts (Ctrl+B / Ctrl+I / Ctrl+U)",
            "Writer-mode formatting shortcuts in .typ and .md files (Alt+Shift+B/I/U always active)",
            "prose shortcuts bold italic underline ctrl+b ctrl+i",
            exp.prose_shortcuts,
            on_change,
        ),
        bool_row(
            None,
            "Auto-Expand Math Snippets",
            "Automatically expand Typst math abbreviations while typing inside $...$",
            "auto expand math snippets abbreviations",
            exp.auto_expand_math_snippets,
            on_change,
        ),
    ];

    let fill_pct = exp.typst_symbol_fill_pct;
    let studio_rows = vec![
        bool_row(
            Some("setting-typst-symbol-names"),
            "Show Symbol Names in Typst Studio",
            "Display compact Typst command names beneath each math symbol tile (turn off for glyph-only boxes)",
            "show symbol names typst studio option a option b labels",
            exp.typst_symbol_show_names,
            on_change,
        ),
        SettingRow::new(
            "Symbol Box Fill (%)",
            "Percentage of each Typst Studio symbol box filled by its rendered Typst SVG glyph (50% to 100%, default 92%)",
            "symbol box fill percent size zoom typst studio",
            number_unit_field(
                "Symbol Box Fill (%)",
                "setting-typst-symbol-fill-input",
                "setting-typst-symbol-fill-dec",
                "setting-typst-symbol-fill-inc",
                move || f64::from(fill_pct.get()),
                (
                    f64::from(TYPST_SYMBOL_FILL_PCT_MIN),
                    f64::from(TYPST_SYMBOL_FILL_PCT_MAX),
                ),
                f64::from(TYPST_SYMBOL_FILL_PCT_STEP),
                "%",
                move |v| {
                    let clamped = (v.round() as u16)
                        .clamp(TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_MAX);
                    fill_pct.set(clamped);
                    on_change();
                },
            ),
        ),
    ];

    let mut cards = Vec::new();
    if let Some(c) = card_from_rows("Live Compilation & Motion", None, query, motion_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows("Math, Authoring & Preview", None, query, authoring_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows("Typst Studio Symbol Picker", None, query, studio_rows) {
        cards.push(c);
    }
    cards
}

// ---------------------------------------------------------------------------
// Section 5: Startup & Privacy
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn startup_privacy_cards(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    query: Option<&str>,
    on_experience_change: impl Fn() + Copy + 'static,
    on_set_scratch_home: impl Fn(String) + Copy + 'static,
    on_browse_scratch_home: impl Fn() + Copy + 'static,
    on_reset_scratch_home: impl Fn() + Copy + 'static,
    on_open_scratch_home: impl Fn() + Copy + 'static,
    on_toggle_privacy_shield: impl Fn() + Copy + 'static,
    on_toggle_offline: impl Fn() + Copy + 'static,
    on_toggle_trust: impl Fn() + Copy + 'static,
) -> Vec<View> {
    let privacy_rows = vec![
        command_bool_row(
            Some("privacy-shield-toggle"),
            "Prevent Screenshots & Screen Recording (Privacy Shield)",
            ecclesia_ui::privacy::platform_privacy_shield_support_note(),
            "privacy shield screenshot screen recording capture flag_secure obs zoom teams ctrl+shift+alt+p",
            ed.prevent_screen_capture,
            "Protected",
            "Off",
            on_toggle_privacy_shield,
        ),
        command_bool_row(
            Some("setting-offline-mode-toggle"),
            "Air-Gapped Offline Mode",
            "Block all outbound network calls across LSP, packages, and remote tools",
            "air gapped offline mode network privacy",
            ed.offline_mode,
            "Offline",
            "Local-First",
            on_toggle_offline,
        ),
        command_bool_row(
            Some("setting-workspace-trust-toggle"),
            "Workspace Trust",
            "Allow workspace-scoped tools, formatters, and project snippets in the current folder",
            "workspace trust security restricted",
            ed.workspace_trusted,
            "Trusted",
            "Restricted",
            on_toggle_trust,
        ),
    ];

    let session_hint = view()
        .flex_col()
        .gap(px(4.0))
        .child(
            text("Restore your last workspace, open tabs, preview layout, sidebar, and cursor state on launch")
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(move || exp.session_summary.get())
                .text_size(px(12.0))
                .font_family(DEFAULT_CODE_FONT_STACK)
                .text_color(move || theme().muted_foreground),
        );

    let scratch_control = view()
        .w_full()
        .flex_col()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    input()
                        .test_id("setting-scratch-home-input")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|s| s.border_color(move || theme().ring))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .bg(move || theme().background)
                        .placeholder(
                            "Enter folder path (e.g. ~/Documents/Ecclesia) and press Enter...",
                        )
                        .placeholder_color(|| color(theme().muted_foreground))
                        .label("Scratch / Home Directory")
                        .auto_correct(false)
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground)
                        .caret_color(|| color(theme().primary))
                        .value(move || ed.scratch_home_dir.get())
                        .on_change(move |next: &str| ed.scratch_home_dir.set(next.to_owned()))
                        .on_submit(move |submitted: &str| {
                            on_set_scratch_home(submitted.to_owned())
                        }),
                )
                .child(settings_action_btn(
                    "Browse...",
                    None,
                    on_browse_scratch_home,
                ))
                .child(settings_primary_btn("Save", move || {
                    on_set_scratch_home(ed.scratch_home_dir.get_untracked());
                })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(settings_action_btn(
                    "Open in Explorer",
                    None,
                    on_open_scratch_home,
                ))
                .child(settings_action_btn(
                    "Reset to Default",
                    None,
                    on_reset_scratch_home,
                )),
        );

    let storage_rows = vec![
        bool_row(
            None,
            "Remember Last Workspace & Document",
            "Restore your last workspace, open tabs, preview layout, sidebar, and cursor state on launch",
            "remember last workspace document session resume startup",
            exp.remember_last_session,
            on_experience_change,
        )
        .with_dynamic_hint(session_hint),
        SettingRow::new(
            "Scratch / Home Directory",
            "Default folder where scratch files, persistent Buffer Notes, and startup fallback live (never the app install directory)",
            "scratch home directory folder notes storage path",
            scratch_control,
        )
        .stacked(),
    ];

    let mut cards = Vec::new();
    if let Some(c) = card_from_rows("Privacy & Security", None, query, privacy_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows(
        "Session Resume & Scratch Storage",
        None,
        query,
        storage_rows,
    ) {
        cards.push(c);
    }
    cards
}

// ---------------------------------------------------------------------------
// Section 6: Toolchain
// ---------------------------------------------------------------------------

fn toolchain_cards(
    typst_path_input: Signal<String>,
    tinymist_path_input: Signal<String>,
    live_state: Signal<TypstLiveState>,
    query: Option<&str>,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
) -> Vec<View> {
    let typst_resolved = text(move || {
        live_state.with(|s| {
            s.detected_typst.as_ref().map_or_else(
                || "Resolved: built-in in-process Typst 0.15.1".to_owned(),
                |t| {
                    format!(
                        "Resolved ({:?}, {}): {}",
                        t.source,
                        t.version.as_deref().unwrap_or("detected"),
                        t.path.display()
                    )
                },
            )
        })
    })
    .text_size(px(12.0))
    .font_family(DEFAULT_CODE_FONT_STACK)
    .text_color(move || theme().muted_foreground);

    let typst_control = view()
        .w_full()
        .flex_col()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    input()
                        .test_id("setting-typst-path-input")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|s| s.border_color(move || theme().ring))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .bg(move || theme().background)
                        .placeholder(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\typst\typst.exe",
                        )
                        .placeholder_color(|| color(theme().muted_foreground))
                        .label("System Typst Binary Path")
                        .auto_correct(false)
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground)
                        .caret_color(|| color(theme().primary))
                        .value(move || typst_path_input.get())
                        .on_change(move |next: &str| typst_path_input.set(next.to_owned()))
                        .on_submit(move |_: &str| on_save_and_apply()),
                )
                .child(settings_primary_btn("Apply", on_save_and_apply)),
        )
        .child(typst_resolved);

    let tinymist_resolved = text(move || {
        live_state.with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
            (Some(t), Some(pid)) => {
                format!("Running (PID {pid}): {}", t.path.display())
            }
            (Some(t), None) => format!(
                "Resolved ({:?}, {}): {}",
                t.source,
                t.version.as_deref().unwrap_or("detected"),
                t.path.display()
            ),
            (None, _) => "Resolved: none (using built-in Typst completions & docs)".to_owned(),
        })
    })
    .text_size(px(12.0))
    .font_family(DEFAULT_CODE_FONT_STACK)
    .text_color(move || theme().muted_foreground);

    let tinymist_control = view()
        .w_full()
        .flex_col()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    input()
                        .test_id("setting-tinymist-path-input")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|s| s.border_color(move || theme().ring))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .bg(move || theme().background)
                        .placeholder(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\tinymist\tinymist.exe",
                        )
                        .placeholder_color(|| color(theme().muted_foreground))
                        .label("System Tinymist Binary Path")
                        .auto_correct(false)
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground)
                        .caret_color(|| color(theme().primary))
                        .value(move || tinymist_path_input.get())
                        .on_change(move |next: &str| tinymist_path_input.set(next.to_owned()))
                        .on_submit(move |_: &str| on_save_and_apply()),
                )
                .child(settings_primary_btn("Apply", on_save_and_apply)),
        )
        .child(tinymist_resolved);

    let rows = vec![
        SettingRow::new(
            "System Typst Binary Path",
            "Leave blank to use Ecclesia's built-in Typst 0.15.1 engine or paste a custom typst executable path",
            "system typst binary path executable cli",
            typst_control,
        )
        .stacked(),
        SettingRow::new(
            "System Tinymist Binary Path (Background Runner)",
            "Leave blank to auto-detect tinymist on PATH or paste a custom binary path for background LSP",
            "system tinymist binary path lsp background runner",
            tinymist_control,
        )
        .stacked(),
        SettingRow::new(
            "Auto-Detect Toolchain from PATH",
            "Rescan system PATH for installed typst and tinymist binaries immediately",
            "auto detect toolchain path rescan",
            settings_action_btn("Auto-Detect from PATH", None, on_auto_detect),
        ),
    ];

    card_from_rows("Typst & Tinymist Executables", None, query, rows)
        .into_iter()
        .collect()
}

// ---------------------------------------------------------------------------
// Section 7: About
// ---------------------------------------------------------------------------

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_RELEASE_DATE_ISO: &str = env!("ECCLESIA_RELEASE_DATE_ISO");
const APP_RELEASE_DATE_DISPLAY: &str = env!("ECCLESIA_RELEASE_DATE_DISPLAY");
const APP_GIT_SHA: &str = env!("ECCLESIA_GIT_SHA");
const APP_NSH_VERSION: &str = env!("ECCLESIA_NSH_VERSION");
const APP_TYPST_VERSION: &str = env!("ECCLESIA_TYPST_VERSION");
const APP_BUILD_PROFILE: &str = env!("ECCLESIA_BUILD_PROFILE");
const APP_BUNDLE_ID: &str = "dev.ecclesia.editor";

/// Monochrome info-circle SVG icon used for the Settings > About sidebar navigation row.
fn about_info_icon_view(size: f32, tint: impl Fn() -> AdaptiveColor + 'static) -> impl IntoElement {
    static INFO_URI: OnceLock<String> = OnceLock::new();
    let uri = INFO_URI
        .get_or_init(|| {
            const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9.5"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>"##;
            format!(
                "data:image/svg+xml;base64,{}",
                base64_encode(SVG.as_bytes(), Base64Variant::Standard)
            )
        })
        .clone();
    image(uri)
        .w(px(size))
        .h(px(size))
        .flex_shrink(0.0)
        .object_fit(ResizeMode::Contain)
        .tint_color(tint)
        .accessibility_elements_hidden(true)
}

#[must_use]
fn platform_display_label() -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("{os} ({})", std::env::consts::ARCH)
}

/// Formats copyable plain-text build and runtime details for the Settings > About card.
#[must_use]
pub(crate) fn format_about_diagnostics() -> String {
    format!(
        "Ecclesia Editor v{APP_VERSION}\nRelease Date: {APP_RELEASE_DATE_DISPLAY} ({APP_RELEASE_DATE_ISO})\nBuild: {APP_BUILD_PROFILE} (commit {APP_GIT_SHA})\nPlatform: {}\nApplication ID: {APP_BUNDLE_ID}\nUI Framework: Native Shell (NSH) v{APP_NSH_VERSION}\nTypst Engine: Embedded Typst {APP_TYPST_VERSION}\nSyntax Highlighting: pygments-rs (597+ languages)",
        platform_display_label(),
    )
}

fn about_value_badge(value: impl Into<SharedString>) -> impl IntoElement {
    text(value.into())
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .font_family(DEFAULT_CODE_FONT_STACK)
        .text_color(move || theme().foreground)
}

fn about_cards(state: SettingsModalState, query: Option<&str>) -> Vec<View> {
    let copied = signal(false);
    let copy_seq = signal(0_u64);
    let live_state = state.live_state;
    let platform_label = platform_display_label();

    let hero_matches = match query {
        None => true,
        Some(q) => {
            let tokens: Vec<&str> = q.split_whitespace().collect();
            let hay = format!(
                "about ecclesia editor version v{APP_VERSION} release date {APP_RELEASE_DATE_DISPLAY} {APP_RELEASE_DATE_ISO} build info diagnostics"
            )
            .to_ascii_lowercase();
            tokens.iter().all(|tok| hay.contains(tok))
        }
    };

    let mut cards = Vec::new();

    if hero_matches {
        let hero_card = view()
            .test_id("settings-about-hero")
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().popover)
            .px(px(20.0))
            .py(px(18.0))
            .flex_row()
            .items_center()
            .gap(px(16.0))
            .child(
                view()
                    .w(px(64.0))
                    .h(px(64.0))
                    .flex_shrink(0.0)
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .items_center()
                    .justify_center()
                    .child(
                        image(move || state.app_icon_style.get().data_uri())
                            .w(px(48.0))
                            .h(px(48.0))
                            .object_fit(ResizeMode::Contain)
                            .accessibility_elements_hidden(true),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                text("Ecclesia Editor")
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(pill_badge(format!("v{APP_VERSION}")))
                            .child(pill_badge(APP_RELEASE_DATE_DISPLAY)),
                    )
                    .child(
                        text(
                            "Native pure-Rust, GPU-accelerated code, Markdown, and Typst editor built with Native Shell (NSH).",
                        )
                        .text_size(px(12.5))
                        .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(format!(
                            "{APP_BUILD_PROFILE} build ({APP_GIT_SHA}) | {platform_label}"
                        ))
                        .text_size(px(11.5))
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                button()
                    .test_id("settings-about-copy-btn")
                    .accessibility_label("Copy Version Info")
                    .cursor(Cursor::Pointer)
                    .on_press(move || {
                        drop(set_clipboard_text(format_about_diagnostics()));
                        copied.set(true);
                        let seq = copy_seq.get_untracked().wrapping_add(1);
                        copy_seq.set(seq);
                        spawn(async move {
                            timer(std::time::Duration::from_millis(1800)).await;
                            if copy_seq.get_untracked() == seq {
                                copied.set(false);
                            }
                        });
                    })
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex_shrink(0.0)
                    .rounded(px(CONTROL_RADIUS))
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(move || {
                            if copied.get() {
                                "Copied"
                            } else {
                                "Copy Version Info"
                            }
                        })
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                    ),
            );
        cards.push(hero_card);
    }

    let release_rows = vec![
        SettingRow::new(
            "Version",
            "Current installed Ecclesia Editor application version",
            "about version number release semver",
            about_value_badge(format!("v{APP_VERSION}")),
        ),
        SettingRow::new(
            "Release Date",
            "Build and release date of this Ecclesia Editor binary",
            "about release date build timestamp calendar",
            about_value_badge(format!(
                "{APP_RELEASE_DATE_DISPLAY} ({APP_RELEASE_DATE_ISO})"
            )),
        ),
        SettingRow::new(
            "Build Revision",
            "Compiler profile and source commit identifier",
            "about build revision commit sha git release debug",
            about_value_badge(format!("{APP_BUILD_PROFILE} ({APP_GIT_SHA})")),
        ),
        SettingRow::new(
            "Platform",
            "Operating system and CPU architecture",
            "about platform os architecture windows macos linux x86_64 aarch64",
            about_value_badge(platform_label),
        ),
    ];

    let typst_engine_val = text(move || {
        live_state.with(|s| match &s.detected_typst {
            Some(t) => format!(
                "Built-in {APP_TYPST_VERSION} + System {}",
                t.version.as_deref().unwrap_or("CLI")
            ),
            None => format!("Built-in Typst {APP_TYPST_VERSION}"),
        })
    })
    .text_size(px(12.5))
    .font_weight(FontWeight::MEDIUM)
    .font_family(DEFAULT_CODE_FONT_STACK)
    .text_color(move || theme().foreground);

    let engine_rows = vec![
        SettingRow::new(
            "UI Framework",
            "Cross-platform native GPU rendering engine powering Ecclesia Editor",
            "about ui framework nsh native shell gpu version",
            about_value_badge(format!("Native Shell (NSH) v{APP_NSH_VERSION}")),
        ),
        SettingRow::new(
            "Typst Compiler",
            "In-process native Typst typesetting and live preview engine",
            "about typst compiler engine version preview",
            typst_engine_val,
        ),
        SettingRow::new(
            "Syntax Highlighting",
            "Pure-Rust compiled lexer engine for code and Markdown fences",
            "about syntax highlighting pygments lexers languages",
            about_value_badge("pygments-rs (597+ languages)"),
        ),
        SettingRow::new(
            "Notes & Crash Recovery",
            "Zero-nag persistent scratch notes, full-text search, and authenticated encryption",
            "about notes sqlite wal fts5 zstd encryption recovery",
            about_value_badge("SQLite WAL + FTS5 + AES-256-GCM"),
        ),
    ];

    let identity_rows = vec![
        SettingRow::new(
            "Application ID",
            "Canonical desktop bundle and taskbar grouping identifier",
            "about application id bundle identifier appid",
            about_value_badge(APP_BUNDLE_ID),
        ),
        SettingRow::new(
            "Architecture & Memory Safety",
            "Native Rust 2024 codebase with OS FFI strictly isolated outside the editor shell",
            "about architecture rust edition safety memory",
            about_value_badge("Pure Rust 2024"),
        ),
    ];

    if let Some(c) = card_from_rows("Release & Build Details", None, query, release_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows("Core Engines & Runtime", None, query, engine_rows) {
        cards.push(c);
    }
    if let Some(c) = card_from_rows("Application Identity", None, query, identity_rows) {
        cards.push(c);
    }
    cards
}

// ---------------------------------------------------------------------------
// Public Entry Points: Settings Body & Resizable Fallback Modal
// ---------------------------------------------------------------------------

/// Clamps fallback modal `(width, height)` dimensions to the supported resizable bounds.
#[must_use]
pub(crate) fn clamp_settings_modal_size(width: f32, height: f32) -> (f32, f32) {
    (
        width.clamp(SETTINGS_FALLBACK_MIN_WIDTH, SETTINGS_FALLBACK_MAX_WIDTH),
        height.clamp(SETTINGS_FALLBACK_MIN_HEIGHT, SETTINGS_FALLBACK_MAX_HEIGHT),
    )
}

/// Renders the responsive two-pane Settings body (`flex_1`, `w_full`, `h_full`)
/// shared by both the standalone movable OS Settings window and the resizable centered fallback modal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_window_body_view(
    state: SettingsModalState,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_app_icon: impl Fn(AppIconStyle) + Copy + 'static,
    on_select_rail_pack: impl Fn(RailIconPack) + Copy + 'static,
    on_select_toolbar_icon_style: impl Fn(ToolbarIconStyle) + Copy + 'static,
    on_toggle_sync_icons_with_theme: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_tab_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_ui_zoom_pct: impl Fn(u16) + Copy + 'static,
    on_set_ui_font_size_px: impl Fn(u16) + Copy + 'static,
    on_set_start_page_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_start_page_font_size: impl Fn(u16) + Copy + 'static,
    on_set_font_family: impl Fn(String) + Copy + 'static,
    on_set_font_size: impl Fn(f32) + Copy + 'static,
    on_set_input_profile: impl Fn(InputProfile) + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
    on_experience_change: impl Fn() + Copy + 'static,
    on_set_scratch_home: impl Fn(String) + Copy + 'static,
    on_browse_scratch_home: impl Fn() + Copy + 'static,
    on_reset_scratch_home: impl Fn() + Copy + 'static,
    on_open_scratch_home: impl Fn() + Copy + 'static,
    on_toggle_privacy_shield: impl Fn() + Copy + 'static,
    on_toggle_offline: impl Fn() + Copy + 'static,
    on_toggle_trust: impl Fn() + Copy + 'static,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
    on_open_settings_file: impl Fn() + Copy + 'static,
    on_reset_all_defaults: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let active_section = state.active_category;
    let search_query = state.search_query;

    let content_key = signal(ContentKey {
        section: active_section.get_untracked(),
        query: search_query.with_untracked(|q| q.trim().to_owned()),
    });

    effect(move || {
        let next = ContentKey {
            section: active_section.get(),
            query: search_query.with(|q| q.trim().to_owned()),
        };
        if content_key.with_untracked(|cur| *cur != next) {
            content_key.set(next);
        }
    });

    let build_section_cards = move |section: SettingsCategory, query: Option<&str>| -> Vec<View> {
        match section {
            SettingsCategory::Appearance => appearance_cards(
                state,
                query,
                on_select_family,
                on_set_dark_mode,
                on_select_app_icon,
                on_select_rail_pack,
                on_select_toolbar_icon_style,
                on_toggle_sync_icons_with_theme,
                on_select_preview_bg,
                on_set_icon_size,
                on_set_tab_icon_size,
                on_set_ui_zoom_pct,
                on_set_ui_font_size_px,
            ),
            SettingsCategory::HomePage => home_page_cards(
                state,
                query,
                on_set_start_page_icon_size,
                on_set_start_page_font_size,
            ),
            SettingsCategory::Editor => editor_cards(
                state.editor,
                state.dark_mode,
                query,
                on_set_font_family,
                on_set_font_size,
                on_set_input_profile,
                on_editor_change,
            ),
            SettingsCategory::TypstPreview => typst_experience_cards(
                state.experience,
                state.editor,
                query,
                on_experience_change,
                on_editor_change,
            ),
            SettingsCategory::StartupPrivacy => startup_privacy_cards(
                state.experience,
                state.editor,
                query,
                on_experience_change,
                on_set_scratch_home,
                on_browse_scratch_home,
                on_reset_scratch_home,
                on_open_scratch_home,
                on_toggle_privacy_shield,
                on_toggle_offline,
                on_toggle_trust,
            ),
            SettingsCategory::Toolchain => toolchain_cards(
                state.typst_path_input,
                state.tinymist_path_input,
                state.live_state,
                query,
                on_save_and_apply,
                on_auto_detect,
            ),
            SettingsCategory::About => about_cards(state, query),
        }
    };

    let right_scroll_ref = element_ref();
    let right_scroll_reset = right_scroll_ref;
    effect(move || {
        let _ = content_key.get();
        right_scroll_reset.scroll_to(nsh_core::geometry::point(px(0.0), px(0.0)), false);
    });

    let right_pane = view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .bg(move || theme().background)
        .child(
            scroll()
                .element_ref(&right_scroll_ref)
                .smooth_wheel(true)
                .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
                .flex_1()
                .child(
                    view()
                        .w_full()
                        .px(px(28.0))
                        .py(px(24.0))
                        .child(dynamic(move || {
                            let key = content_key.get();
                            untracked(move || {
                                let mut page = view().w_full().gap(px(22.0));
                                if key.query.is_empty() {
                                    page = page.child(page_heading(
                                        key.section.label(),
                                        key.section.summary(),
                                        on_close,
                                    ));
                                    for card_view in build_section_cards(key.section, None) {
                                        page = page.child(card_view);
                                    }
                                    return page.into_element();
                                }

                                let needle = key.query.to_ascii_lowercase();
                                page = page.child(page_heading(
                                    "Search Results",
                                    "Showing matching settings across every section.",
                                    on_close,
                                ));
                                let mut matched = 0usize;
                                for section in SettingsCategory::ALL {
                                    let title_matches =
                                        section.label().to_ascii_lowercase().contains(&needle);
                                    let filter = if title_matches {
                                        None
                                    } else {
                                        Some(needle.as_str())
                                    };
                                    for card_view in build_section_cards(section, filter) {
                                        matched += 1;
                                        page = page.child(card_view);
                                    }
                                }
                                if matched == 0 {
                                    let display_q = key.query.clone();
                                    page = page.child(
                                        view()
                                            .rounded(px(CARD_RADIUS))
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .bg(move || theme().popover)
                                            .px(px(20.0))
                                            .py(px(24.0))
                                            .gap(px(10.0))
                                            .child(
                                                text(format!("No settings match \"{display_q}\"."))
                                                    .text_size(px(13.5))
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                            .child(view().flex_row().child(settings_action_btn(
                                                "Clear Search",
                                                None,
                                                move || search_query.set(String::new()),
                                            ))),
                                    );
                                }
                                page.into_element()
                            })
                        })),
                ),
        );

    view()
        .test_id("settings-modal")
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_row()
        .overflow_hidden()
        .bg(move || theme().background)
        .child(settings_sidebar(
            active_section,
            search_query,
            on_open_settings_file,
            on_reset_all_defaults,
        ))
        .child(right_pane)
}

/// Renders the centered, interactive drag-resizable Settings fallback modal when multi-window
/// hosting is unavailable (such as headless `nsh-testing` runs).
pub(crate) fn settings_modal_fallback_view(
    modal_size: Signal<(f32, f32)>,
    cursor_motion_enabled: bool,
    body: impl IntoElement,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let modal_mode = MotionMode::resolve(cursor_motion_enabled, false, reduce_motion());
    let modal_motion = modal_enter_motion(modal_mode);
    let drag_origin = signal(SETTINGS_FALLBACK_DEFAULT_SIZE);

    let edge_resize_handle =
        move |test_id: &'static str, cursor: Cursor, x_sign: f32, y_sign: f32| {
            let dragging = signal(false);
            view()
                .test_id(test_id)
                .cursor(cursor)
                .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
                .keep_touches(true)
                .on_responder_grant(move |_: &ResponderEvent| {
                    dragging.set(true);
                    drag_origin.set(modal_size.get_untracked());
                })
                .on_responder_move(move |e: &ResponderEvent| {
                    if !dragging.get_untracked() {
                        return;
                    }
                    let (w0, h0) = drag_origin.get_untracked();
                    let next_w = w0 + x_sign * e.gesture.delta.x.0 * 2.0;
                    let next_h = h0 + y_sign * e.gesture.delta.y.0 * 2.0;
                    modal_size.set(clamp_settings_modal_size(next_w, next_h));
                })
                .on_responder_release(move |_: &ResponderEvent| dragging.set(false))
                .on_responder_terminate(move |_: &ResponderEvent| dragging.set(false))
        };

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .items_center()
        .justify_center()
        .child(
            button()
                .accessibility_label("Dismiss Settings")
                .on_press(on_close)
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .relative()
                .w(move || px(modal_size.get().0))
                .h(move || px(modal_size.get().1))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                .child(body)
                .child(
                    edge_resize_handle("settings-resize-left", Cursor::EwResize, -1.0, 0.0)
                        .absolute()
                        .left_0()
                        .top(px(12.0))
                        .bottom(px(12.0))
                        .w(px(6.0)),
                )
                .child(
                    edge_resize_handle("settings-resize-right", Cursor::EwResize, 1.0, 0.0)
                        .absolute()
                        .right_0()
                        .top(px(12.0))
                        .bottom(px(12.0))
                        .w(px(6.0)),
                )
                .child(
                    edge_resize_handle("settings-resize-top", Cursor::NsResize, 0.0, -1.0)
                        .absolute()
                        .top_0()
                        .left(px(12.0))
                        .right(px(12.0))
                        .h(px(6.0)),
                )
                .child(
                    edge_resize_handle("settings-resize-bottom", Cursor::NsResize, 0.0, 1.0)
                        .absolute()
                        .bottom_0()
                        .left(px(12.0))
                        .right(px(12.0))
                        .h(px(6.0)),
                )
                .child(
                    edge_resize_handle(
                        "settings-resize-bottom-left",
                        Cursor::NeswResize,
                        -1.0,
                        1.0,
                    )
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w(px(14.0))
                    .h(px(14.0)),
                )
                .child(
                    edge_resize_handle(
                        "settings-resize-bottom-right",
                        Cursor::NwseResize,
                        1.0,
                        1.0,
                    )
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .w(px(14.0))
                    .h(px(14.0)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_category_defaults_to_appearance_and_row_search_matches_tokens() {
        assert_eq!(SettingsCategory::default(), SettingsCategory::Appearance);
        assert_eq!(
            SettingsCategory::GENERAL.len() + SettingsCategory::ADVANCED.len(),
            SettingsCategory::ALL.len()
        );
        let row = SettingRow::new(
            "Interface Scale",
            "Scale the entire user interface, toolbars, sidebars, and menus (50% to 300%)",
            "interface ui scale zoom magnification dpi percent",
            view(),
        );
        assert!(row.matches(&["scale"]));
        assert!(row.matches(&["ui", "zoom"]));
        assert!(row.matches(&["interface", "50%"]));
        assert!(!row.matches(&["tinymist"]));
    }

    #[test]
    fn numeric_unit_field_formats_parses_strips_units_and_clamps_cleanly() {
        assert_eq!(format_setting_number(24.0), "24");
        assert_eq!(format_setting_number(13.5), "13.5");
        assert_eq!(format_setting_number(13.25), "13.25");
        assert_eq!(format_setting_number(-0.0), "0");

        assert_eq!(parse_and_clamp_setting_number("24", 12.0, 36.0), Some(24.0));
        assert_eq!(
            parse_and_clamp_setting_number("28px", 12.0, 36.0),
            Some(28.0)
        );
        assert_eq!(
            parse_and_clamp_setting_number("85%", 50.0, 100.0),
            Some(85.0)
        );
        assert_eq!(
            parse_and_clamp_setting_number("999", 12.0, 36.0),
            Some(36.0)
        );
        assert_eq!(parse_and_clamp_setting_number("2", 12.0, 36.0), Some(12.0));
        assert_eq!(parse_and_clamp_setting_number("abc", 12.0, 36.0), None);
        assert_eq!(parse_and_clamp_setting_number("", 12.0, 36.0), None);
    }

    #[test]
    fn about_section_metadata_and_diagnostics_include_version_and_release_date() {
        assert!(SettingsCategory::ADVANCED.contains(&SettingsCategory::About));
        assert!(SettingsCategory::ALL.contains(&SettingsCategory::About));
        assert_eq!(SettingsCategory::About.label(), "About");
        assert_eq!(
            SettingsCategory::About.sidebar_test_id(),
            "settings-nav-about"
        );
        let info = format_about_diagnostics();
        assert!(info.contains("Ecclesia Editor v"));
        assert!(info.contains(APP_VERSION));
        assert!(info.contains("Release Date:"));
        assert!(info.contains(APP_RELEASE_DATE_ISO));
        assert!(info.contains("Native Shell (NSH) v"));
        assert!(info.contains("pygments-rs"));
    }

    #[test]
    fn fallback_modal_size_clamps_within_supported_bounds() {
        assert_eq!(
            clamp_settings_modal_size(
                SETTINGS_FALLBACK_DEFAULT_SIZE.0,
                SETTINGS_FALLBACK_DEFAULT_SIZE.1
            ),
            (960.0, 640.0)
        );
        assert_eq!(clamp_settings_modal_size(300.0, 200.0), (640.0, 440.0));
        assert_eq!(clamp_settings_modal_size(2200.0, 1600.0), (1480.0, 1040.0));
    }

    #[test]
    fn theme_family_swatch_colors_cover_all_families_with_distinct_light_and_dark_surfaces() {
        for family in FAMILIES {
            let (light_bg_rgb, light_accent_rgb, dark_bg_rgb, dark_accent_rgb) =
                theme_family_swatch_colors(family.id);
            let light_bg = rgb_swatch_to_hsla(light_bg_rgb);
            let dark_bg = rgb_swatch_to_hsla(dark_bg_rgb);
            assert!(
                light_bg.l > dark_bg.l,
                "family {} should have lighter surface in light mode ({}) than dark mode ({})",
                family.label,
                light_bg.l,
                dark_bg.l
            );
            assert_ne!(light_bg_rgb, light_accent_rgb);
            assert_ne!(dark_bg_rgb, dark_accent_rgb);
        }
    }
}
