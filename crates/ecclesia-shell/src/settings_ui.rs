//! Persistent User Settings modal with categorized sidebar navigation, live search filtering,
//! Light/Dark appearance selector, theme presets, Typst preview background swatches, editor font
//! and writing controls, Typst Experience & Smooth Scrolling toggles, startup/privacy controls,
//! and system `typst`/`tinymist` toolchain paths.

use ecclesia_modal::InputProfile;
use ecclesia_typst::PreviewBackgroundTheme;
use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::controls::{
    ButtonVariant, action_button, close_action_button, left_accent_bar, pill_badge, search_input,
    search_input_with_clear, surface_card, toggle_switch,
};
use ecclesia_ui::icons::{ChromeIconStyle, Icon, icon_view_preview_style, icon_view_tinted};
use ecclesia_ui::rail_icons::{RailIcon, RailIconPack, rail_icon_view_themed};
use ecclesia_ui::theme::{DEFAULT_CODE_FONT_STACK, FAMILIES};
use nsh_base::{button, input, theme};
use nsh_core::element::{BorderCurve, ClaimRequest, TouchClaim, View};
use nsh_core::prelude::*;

use crate::mini_animate::{CursorMotionStyle, MotionMode, modal_enter_motion};
use crate::settings::{
    CurrentLineStyle, SCROLL_BEYOND_LINES_DEFAULT, SCROLL_BEYOND_LINES_MAX,
    SCROLL_BEYOND_LINES_MIN, START_PAGE_FONT_SIZE_DEFAULT, START_PAGE_FONT_SIZE_STEP,
    START_PAGE_ICON_SIZE_DEFAULT, START_PAGE_ICON_SIZE_STEP, TYPST_SYMBOL_FILL_PCT_DEFAULT,
    TYPST_SYMBOL_FILL_PCT_MAX, TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_STEP,
    step_scroll_beyond_lines,
};
use crate::typst_preview::TypstLiveState;

/// Default dimensions `(width, height)` for the resizable in-window Settings fallback modal.
pub(crate) const SETTINGS_FALLBACK_DEFAULT_SIZE: (f32, f32) = (940.0, 660.0);
const SETTINGS_FALLBACK_MIN_WIDTH: f32 = 620.0;
const SETTINGS_FALLBACK_MAX_WIDTH: f32 = 1480.0;
const SETTINGS_FALLBACK_MIN_HEIGHT: f32 = 420.0;
const SETTINGS_FALLBACK_MAX_HEIGHT: f32 = 1040.0;

/// Maximum readable content width inside the right Settings column (`ui-ux-pro-max` readable measure).
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 780.0;
/// Left category navigation rail width inside Settings.
const SETTINGS_NAV_WIDTH: f32 = 216.0;

/// Navigation category inside the Settings modal sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsCategory {
    /// Show all settings sections together in one scrollable view (default).
    #[default]
    All,
    /// Light/Dark appearance, theme family presets, preview background swatches, and icon sizing.
    Appearance,
    /// Font size, keymap profile, word wrap, line numbers, whitespace, spell check, git blame.
    Editor,
    /// Typst auto-compile, smooth scrolling, mini.animate, math conceal, smart lists, snippets.
    TypstPreview,
    /// Session resume, air-gapped offline mode, and workspace trust.
    StartupPrivacy,
    /// System `typst` and `tinymist` binary path overrides & auto-detection.
    Toolchain,
}

impl SettingsCategory {
    /// Ordered sidebar category tabs.
    pub(crate) const ALL: [Self; 6] = [
        Self::All,
        Self::Appearance,
        Self::Editor,
        Self::TypstPreview,
        Self::StartupPrivacy,
        Self::Toolchain,
    ];

    /// Human-readable sidebar label.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::All => "All Settings",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::TypstPreview => "Typst & Preview",
            Self::StartupPrivacy => "Startup & Privacy",
            Self::Toolchain => "Toolchain",
        }
    }

    /// Monochrome icon paired with this category tab.
    #[must_use]
    pub(crate) const fn icon(self) -> Icon {
        match self {
            Self::All => Icon::Settings,
            Self::Appearance => Icon::Sun,
            Self::Editor => Icon::FileText,
            Self::TypstPreview => Icon::BookOpen,
            Self::StartupPrivacy => Icon::Shield,
            Self::Toolchain => Icon::Terminal,
        }
    }

    /// Search keywords matching this category section when the user types in the search box.
    #[must_use]
    const fn search_keywords(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Appearance => {
                "appearance light dark mode theme family dracula material tokyo night catppuccin \
                 preview background paper sepia charcoal espresso oled contrast icon toolbar size \
                 application app icon taskbar system left sidebar rail icon pack acrobat pastel \
                 model duotone blueprint sculpted classic tactile aero silk monochrome toolbar \
                 chrome icons sync icon colors coloring follow theme home start page font size \
                 icon size larger scale"
            }
            Self::Editor => {
                "editor font size pt wrap word line numbers current line active line highlight \
                 amber accent framed gutter whitespace spell check dictionary brackets pairs \
                 auto close git blame focus dim twilight keymap vim lazyvim vscode input profile \
                 markdown preview sticky scroll rainbow bracket highlight selected minimap \
                 overview ruler pigments color swatch local history timeline explorer hide \
                 binaries exe dll scroll beyond past last line overscroll extra lines bottom"
            }
            Self::TypstPreview => {
                "typst preview compile auto smooth scrolling scroll mini animate cursor trail \
                 comet glow math conceal tier list renumber hover periscope svg dark images \
                 shortcuts prose snippets symbol names fill percent box zoom"
            }
            Self::StartupPrivacy => {
                "startup session resume remember last workspace document tabs privacy network \
                 offline air-gapped trust restricted security scratch home directory folder notes \
                 storage screenshot screenshots screen recording capture shield flag_secure block \
                 hide share obs zoom teams meet discord"
            }
            Self::Toolchain => {
                "toolchain binary path typst.exe tinymist.exe lsp background runner detect"
            }
        }
    }

    /// Returns `true` when `section` should be displayed under `active` category and `query`.
    #[must_use]
    pub(crate) fn matches_filter(active: Self, section: Self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        if !q.is_empty() {
            let haystack = section.search_keywords();
            return q.split_whitespace().all(|tok| {
                haystack.contains(tok) || section.label().to_ascii_lowercase().contains(tok)
            });
        }
        active == Self::All || active == section
    }
}

/// Reactive toggle handles for Typst editing, inline math concealing, live preview rendering,
/// and smooth scrolling preferences exposed inside the Settings modal.
#[derive(Clone, Copy)]
pub(crate) struct TypstExperienceSettings {
    /// Enable smooth wheel scrolling across editor and preview panes.
    pub smooth_scrolling: Signal<bool>,
    /// Enable `mini.animate` GPU cursor trail, panel resize, and modal entrance animations.
    pub mini_animate_enabled: Signal<bool>,
    /// Active `mini.animate` cursor rendering style (`Comet`, `Path Line`, `Glow Pulse`).
    pub mini_animate_cursor_style: Signal<CursorMotionStyle>,
    /// Enable inline Typst math concealing (`typst-math` parity).
    pub math_conceal_enabled: Signal<bool>,
    /// Active inline math concealing complexity tier (`"off" | "basic" | "medium" | "complex"`).
    pub math_conceal_mode: Signal<String>,
    /// Enable smart list continuation and automatic ordered list renumbering.
    pub auto_renumber_lists: Signal<bool>,
    /// Enable Tinymist Hover Periscope inline SVG previews.
    pub hover_periscope: Signal<bool>,
    /// Preserve raster images when rendering the Typst preview in Dark Mode.
    pub preserve_images_in_dark: Signal<bool>,
    /// Opt-in Writer-mode `Ctrl+B`/`Ctrl+I`/`Ctrl+U` prose formatting shortcuts in `.typ`/`.md`.
    pub prose_shortcuts: Signal<bool>,
    /// Auto-expand Typst math snippets while typing inside `$...$` math blocks.
    pub auto_expand_math_snippets: Signal<bool>,
    /// Show compact Typst command names beneath each math symbol tile in Typst Studio.
    pub typst_symbol_show_names: Signal<bool>,
    /// Percentage (`50..=100`, default `92`) of each Typst Studio symbol box filled by its SVG glyph.
    pub typst_symbol_fill_pct: Signal<u16>,
    /// Remember and automatically resume the last opened workspace folder and active document.
    pub remember_last_session: Signal<bool>,
    /// Human-readable status summary of the currently remembered workspace/document.
    pub session_summary: Signal<String>,
}

/// Reactive editor, preview, and privacy preference handles rendered inside the Settings modal.
#[derive(Clone, Copy)]
pub(crate) struct EditorPreferencesSettings {
    /// Active editor code font family (default `"Maple Mono NF"`, uses true Italic/Bold faces).
    pub editor_font_family: Signal<String>,
    /// Active editor font size in points (`9.0..=28.0`, default `13.0`).
    pub editor_font_size: Signal<f32>,
    /// Soft-wrap long lines at the editor viewport width (`Alt+Z`).
    pub word_wrap: Signal<bool>,
    /// Show gutter line numbers.
    pub show_line_numbers: Signal<bool>,
    /// Allow scrolling past the last line of the document up to `scroll_beyond_last_line_count`.
    pub scroll_beyond_last_line: Signal<bool>,
    /// Maximum number of extra lines scrolled past the last line (`0..=100`, default `15`).
    pub scroll_beyond_last_line_count: Signal<u32>,
    /// Visual style for the active (current) editor line band & framed gutter line-number badge.
    pub current_line_style: Signal<CurrentLineStyle>,
    /// Render visible whitespace glyphs (dots and arrows).
    pub show_whitespaces: Signal<bool>,
    /// Offline live spell checking with editor squiggles (`F7`).
    pub spell_check_enabled: Signal<bool>,
    /// Auto-close matching brackets, parentheses, and quotes (`mini.pairs`).
    pub auto_pairs_enabled: Signal<bool>,
    /// Inline Git blame annotations on the active line.
    pub git_blame_enabled: Signal<bool>,
    /// Dim inactive paragraphs for distraction-free writing (`twilight.nvim`).
    pub focus_dim_enabled: Signal<bool>,
    /// Active keyboard input mode (`StandardVsCode`, `VimLazyVim`, `Hybrid`).
    pub input_profile: Signal<InputProfile>,
    /// Automatically recompile Typst live preview while typing.
    pub typst_auto_compile: Signal<bool>,
    /// Automatically open side-by-side Markdown preview when opening `.md` files.
    pub markdown_auto_preview: Signal<bool>,
    /// Default Typst preview reading-theme background (`Original`, `Soft Paper`, `Sepia`, ...).
    pub preview_bg_theme: Signal<PreviewBackgroundTheme>,
    /// Air-Gapped Offline Mode toggle (`ecclesia-net`).
    pub offline_mode: Signal<bool>,
    /// OS-level Privacy Shield blocking screenshots and screen recording (`SetWindowDisplayAffinity`).
    pub prevent_screen_capture: Signal<bool>,
    /// Workspace Trust status (`ecclesia-security`).
    pub workspace_trusted: Signal<bool>,
    /// Pin enclosing code scopes and Markdown/Typst headings at the top of the editor.
    pub sticky_scroll_enabled: Signal<bool>,
    /// Automatically highlight matching occurrences of the word/selection under cursor.
    pub auto_highlight_word_enabled: Signal<bool>,
    /// Color-code nested bracket pairs by depth and glow the active enclosing pair.
    pub rainbow_brackets_enabled: Signal<bool>,
    /// Display the GPU bird's-eye minimap & overview ruler beside the editor.
    pub minimap_enabled: Signal<bool>,
    /// Paint universal inline color swatches (`#hex`, `rgb`, `hsl`, `oklch`, `luma`).
    pub pigments_enabled: Signal<bool>,
    /// Automatically capture Local History snapshots on every file save.
    pub local_history_enabled: Signal<bool>,
    /// User-configurable Scratch / Home directory where scratch files & Buffer Notes live.
    pub scratch_home_dir: Signal<String>,
    /// Hide compiled executables & binary artifacts (`.exe`, `.dll`, `.dat`) in Explorer.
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
    pub chrome_icon_style: Signal<ChromeIconStyle>,
    pub sync_icons_with_theme: Signal<bool>,
    pub typst_path_input: Signal<String>,
    pub tinymist_path_input: Signal<String>,
    pub typst_icon_size_px: Signal<u16>,
    pub start_page_icon_size_px: Signal<u16>,
    pub start_page_font_size_px: Signal<u16>,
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
        RailIconPack::AcrobatModel => "rail-icon-pack-acrobat_model",
        RailIconPack::StudioDuotone => "rail-icon-pack-studio_duotone",
        RailIconPack::PrecisionBlueprint => "rail-icon-pack-precision_blueprint",
        RailIconPack::SculptedGlyphs => "rail-icon-pack-sculpted_glyphs",
        RailIconPack::ClassicTactileAero => "rail-icon-pack-classic_tactile",
    }
}

const fn chrome_icon_style_test_id(style: ChromeIconStyle) -> &'static str {
    match style {
        ChromeIconStyle::AcrobatModel => "chrome-icon-style-acrobat_model",
        ChromeIconStyle::ClassicMonochrome => "chrome-icon-style-classic_monochrome",
    }
}

/// Converts an `[r, g, b]` swatch tuple into NSH `Hsla` for reading-theme preview squares.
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
/// preview swatches so users can visually identify palettes at a glance inside Settings.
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

/// Renders a prominent modular section header (`15px Bold`, tinted icon badge, subtitle, and
/// right-aligned live summary slot) matching modern desktop IDE Settings hierarchy.
fn settings_section_header(
    icon: Icon,
    title: &'static str,
    subtitle: &'static str,
    trailing: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .pb(px(4.0))
        .child(
            view()
                .w(px(28.0))
                .h(px(28.0))
                .flex_shrink(0.0)
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().primary.opacity(0.14))
                .items_center()
                .justify_center()
                .child(icon_view_tinted(icon, 14.0, move || theme().primary)),
        )
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .gap(px(1.0))
                .child(
                    text(title)
                        .text_size(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(subtitle)
                        .text_size(px(11.5))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(trailing)
}

/// Renders a subtle sub-header bar inside an elevated [`surface_card`].
fn card_group_header(title: &'static str, trailing: impl IntoElement) -> impl IntoElement {
    view()
        .px(px(14.0))
        .py(px(9.0))
        .bg(move || theme().muted.opacity(0.35))
        .border_b_1()
        .border_color(move || theme().border.opacity(0.75))
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(title)
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(view().flex_1())
        .child(trailing)
}

/// Renders a `1px` subtle internal hairline divider between sibling setting rows inside a card.
fn card_row_divider() -> View {
    view()
        .w_full()
        .h(px(1.0))
        .bg(move || theme().border.opacity(0.6))
}

/// Cycles the persisted math conceal tier (`"off"` -> `"basic"` -> `"medium"` -> `"complex"`).
fn next_math_conceal_mode(current: &str) -> &'static str {
    match current.trim().to_ascii_lowercase().as_str() {
        "off" => "basic",
        "basic" => "medium",
        "medium" => "complex",
        _ => "off",
    }
}

/// Renders a single labeled boolean toggle row inside a Settings card with a spring-animated switch.
fn toggle_setting_row(
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    toggle_setting_row_impl(None, title, subtitle, signal, on_change)
}

/// Renders a labeled boolean toggle row carrying an explicit `test_id` on its switch control.
fn toggle_setting_row_with_id(
    test_id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    toggle_setting_row_impl(Some(test_id), title, subtitle, signal, on_change)
}

fn toggle_setting_row_impl(
    test_id: Option<&'static str>,
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let switch = toggle_switch(test_id, title, signal, move || {
        signal.update(|v| *v = !*v);
        on_change();
    });

    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(10.0))
        .hover(|s| s.bg(move || theme().accent.opacity(0.4)))
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(subtitle)
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(switch)
}

/// Renders a labeled boolean command row with an explicit status pill alongside a spring-animated switch.
fn command_toggle_row(
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_label: &'static str,
    off_label: &'static str,
    on_toggle: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(10.0))
        .hover(|s| s.bg(move || theme().accent.opacity(0.4)))
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(subtitle)
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink(0.0)
                .child(pill_badge(move || {
                    if signal.get() {
                        on_label.to_owned()
                    } else {
                        off_label.to_owned()
                    }
                }))
                .child(toggle_switch(None, title, signal, on_toggle)),
        )
}

/// Renders the Appearance section: segmented Light/Dark selector, 9 theme families, 12 flagship
/// Application Icons, 3 Left Sidebar Toolbar Icon Packs, default Typst preview reading-theme
/// swatches, and toolbar/sidebar/math icon sizing.
#[allow(clippy::too_many_arguments)]
fn appearance_section(
    state: SettingsModalState,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_app_icon: impl Fn(AppIconStyle) + Copy + 'static,
    on_select_rail_pack: impl Fn(RailIconPack) + Copy + 'static,
    on_select_chrome_icon_style: impl Fn(ChromeIconStyle) + Copy + 'static,
    on_toggle_sync_icons_with_theme: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_start_page_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_start_page_font_size: impl Fn(u16) + Copy + 'static,
) -> impl IntoElement {
    let family_idx = state.family_idx;
    let dark_mode = state.dark_mode;
    let app_icon_style = state.app_icon_style;
    let rail_icon_pack = state.rail_icon_pack;
    let chrome_icon_style = state.chrome_icon_style;
    let sync_icons_with_theme = state.sync_icons_with_theme;
    let typst_icon_size_px = state.typst_icon_size_px;
    let start_page_icon_size_px = state.start_page_icon_size_px;
    let start_page_font_size_px = state.start_page_font_size_px;
    let preview_bg_theme = state.editor.preview_bg_theme;
    let preview_rail_icons = [
        RailIcon::Home,
        RailIcon::Explorer,
        RailIcon::Workspaces,
        RailIcon::TypstStudio,
        RailIcon::Outline,
        RailIcon::Terminal,
    ];
    let preview_chrome_icons = [
        Icon::Folder,
        Icon::BookOpen,
        Icon::Sigma,
        Icon::Sparkles,
        Icon::Palette,
        Icon::Settings,
    ];

    view()
        .flex_col()
        .gap(px(14.0))
        // Section Header + Recessed Segmented Light / Dark Switcher
        .child(settings_section_header(
            Icon::Palette,
            "Appearance & Theme Preset",
            "Choose Light or Dark mode, color theme family, desktop app icon, sidebar icon pack, and icon scale",
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(pill_badge(move || {
                    let fam = FAMILIES[family_idx.get() % FAMILIES.len()];
                    let mode = if dark_mode.get() { "Dark" } else { "Light" };
                    format!("{} | {}", fam.label, mode)
                }))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(2.0))
                        .p(px(3.0))
                        .rounded(px(8.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            button()
                                .accessibility_label("Light Mode")
                                .cursor(Cursor::Pointer)
                                .selected(move || !dark_mode.get())
                                .on_press(move || on_set_dark_mode(false))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .bg(move || {
                                    if !dark_mode.get() {
                                        theme().card
                                    } else {
                                        theme().muted
                                    }
                                })
                                .hover(|s| s.opacity(0.9))
                                .child(icon_view_tinted(Icon::Sun, 12.0, move || {
                                    if !dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().muted_foreground
                                    }
                                }))
                                .child(
                                    text("Light Mode")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if !dark_mode.get() {
                                                theme().foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                ),
                        )
                        .child(
                            button()
                                .accessibility_label("Dark Mode")
                                .cursor(Cursor::Pointer)
                                .selected(move || dark_mode.get())
                                .on_press(move || on_set_dark_mode(true))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .bg(move || {
                                    if dark_mode.get() {
                                        theme().card
                                    } else {
                                        theme().muted
                                    }
                                })
                                .hover(|s| s.opacity(0.9))
                                .child(icon_view_tinted(Icon::Moon, 12.0, move || {
                                    if dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().muted_foreground
                                    }
                                }))
                                .child(
                                    text("Dark Mode")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if dark_mode.get() {
                                                theme().foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                ),
                        ),
                ),
        ))
        // Card 1: Theme Family Palette Swatches
        .child(
            surface_card()
                .child(card_group_header(
                    "Color Theme Family",
                    text("9 curated OKLCH & classic IDE palettes")
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(FAMILIES.iter().enumerate().map(|(idx, fam)| {
                                    let is_selected =
                                        move || (family_idx.get() % FAMILIES.len()) == idx;
                                    let (l_bg, l_acc, d_bg, d_acc) =
                                        theme_family_swatch_colors(fam.id);
                                    button()
                                        .cursor(Cursor::Pointer)
                                        .selected(is_selected)
                                        .on_press(move || on_select_family(idx))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .items_center()
                                        .gap(px(7.0))
                                        .border_1()
                                        .border_color(move || {
                                            if is_selected() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_selected() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            // Dual-dot live palette swatch (surface + accent)
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(2.0))
                                                .p(px(2.0))
                                                .rounded(px(5.0))
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .bg(move || {
                                                    let rgb_bg =
                                                        if dark_mode.get() { d_bg } else { l_bg };
                                                    rgb_swatch_to_hsla(rgb_bg)
                                                })
                                                .child(
                                                    view()
                                                        .w(px(9.0))
                                                        .h(px(9.0))
                                                        .rounded_full()
                                                        .bg(move || {
                                                            let rgb_acc = if dark_mode.get() {
                                                                d_acc
                                                            } else {
                                                                l_acc
                                                            };
                                                            rgb_swatch_to_hsla(rgb_acc)
                                                        }),
                                                ),
                                        )
                                        .child(
                                            text(fam.label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_selected() {
                                                        theme().foreground
                                                    } else {
                                                        theme().secondary_foreground
                                                    }
                                                }),
                                        )
                                })),
                        )
                        // Palette Hex Details for Curated Presets
                        .child(when(
                            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "dracula",
                            move || {
                                text(move || {
                                    if dark_mode.get() {
                                        "Dracula Palette: Background #282A36 | Foreground #F8F8F2 | Accent #BD93F9"
                                    } else {
                                        "Dracula Light Palette: Clean Light Surface | Accent #7C3AED"
                                    }
                                })
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "material",
                            move || {
                                text(move || {
                                    if dark_mode.get() {
                                        "Material Palette: Background #212121 | Foreground #EEFFFF | Accent #80CBC4"
                                    } else {
                                        "Material Light Palette: Background #FAFAFA | Foreground #263238 | Accent #00897B"
                                    }
                                })
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || {
                                FAMILIES[family_idx.get() % FAMILIES.len()].id == "tokyo-night"
                            },
                            move || {
                                text(move || {
                                    if dark_mode.get() {
                                        "Tokyo Night Palette: Background #1A1B26 | Foreground #C0CAF5 | Accent #7AA2F7"
                                    } else {
                                        "Tokyo Night Day Palette: Background #E1E2E7 | Foreground #343B58 | Accent #3760BF"
                                    }
                                })
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "catppuccin",
                            move || {
                                text(move || {
                                    if dark_mode.get() {
                                        "Catppuccin Mocha Palette: Background #1E1E2E | Foreground #CDD6F4 | Accent #CBA6F7"
                                    } else {
                                        "Catppuccin Latte Palette: Background #EFF1F5 | Foreground #4C4F69 | Accent #8839EF"
                                    }
                                })
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground)
                            },
                        )),
                ),
        )
        // Card 2: Application Icon (12 Flagship Editions | Instant Taskbar & System Update)
        .child(
            surface_card()
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(move || theme().muted.opacity(0.35))
                        .border_b_1()
                        .border_color(move || theme().border.opacity(0.75))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            image(move || app_icon_style.get().data_uri())
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .object_fit(ResizeMode::Contain),
                        )
                        .child(
                            text("Application Icon (12 Flagship Editions | Instant Taskbar & System Update)")
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            app_icon_style.get().label().to_owned()
                        })),
                )
                .child(
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(14.0))
                        .child(
                            text("Select any edition to hot-swap the live Windows Taskbar, title bars, Start Menu, and Desktop icon immediately:")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut grid = view().flex_row().flex_wrap().gap_2();
                            for style in AppIconStyle::ALL {
                                let is_active = move || app_icon_style.get() == style;
                                let is_default = style == AppIconStyle::Icon01;
                                grid = grid.child(
                                    button()
                                        .test_id(app_icon_option_test_id(style))
                                        .accessibility_label(format!(
                                            "Application Icon {}",
                                            style.label()
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_active)
                                        .on_press(move || on_select_app_icon(style))
                                        .w(px(134.0))
                                        .p_2()
                                        .rounded(px(8.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_col()
                                        .items_center()
                                        .gap_1()
                                        .border_1()
                                        .border_color(move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            image(style.data_uri())
                                                .w(px(40.0))
                                                .h(px(40.0))
                                                .object_fit(ResizeMode::Contain),
                                        )
                                        .child(
                                            text(style.short_label())
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(move || match (is_active(), is_default) {
                                                (true, true) => "Active | Default",
                                                (true, false) => "Active",
                                                (false, true) => "Default",
                                                (false, false) => "Edition",
                                            })
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if is_active() {
                                                    theme().primary
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                        ),
                                );
                            }
                            grid
                        }),
                ),
        )
        // Card 3: Left Sidebar & Toolbar Icons (5 Vector Designs)
        .child(
            surface_card()
                .child(card_group_header(
                    "Left Sidebar & Toolbar Icons (5 Designs)",
                    pill_badge(move || rail_icon_pack.get().label().to_owned()),
                ))
                .child(toggle_setting_row(
                    "Sync Icon Colors with Active Theme",
                    "Automatically recolor sidebar, toolbar, and workspace icons whenever you change the theme preset (Dracula, Material, Tokyo Night, Catppuccin, Forest Pine, etc.)",
                    sync_icons_with_theme,
                    move || on_toggle_sync_icons_with_theme(sync_icons_with_theme.get_untracked()),
                ))
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            text("Switch the entire left activity rail and top-left Home button instantaneously between five vector icon designs (Acrobat 2026 Model pastel duotone is the default across sidebar and toolbar):")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut pack_list = view().flex_col().gap_2();
                            for pack in RailIconPack::ALL {
                                let is_active = move || rail_icon_pack.get() == pack;
                                let is_default = pack == RailIconPack::AcrobatModel;
                                let mut preview_row = view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().sidebar)
                                    .border_1()
                                    .border_color(move || theme().border);
                                for ic in preview_rail_icons {
                                    preview_row = preview_row.child(rail_icon_view_themed(
                                        ic,
                                        move || pack,
                                        move || sync_icons_with_theme.get(),
                                        move || family_idx.get(),
                                        move || 18.0,
                                        move || theme().foreground,
                                    ));
                                }

                                pack_list = pack_list.child(
                                    button()
                                        .test_id(rail_icon_pack_test_id(pack))
                                        .accessibility_label(format!(
                                            "Left Sidebar Toolbar Icons: {}",
                                            pack.label()
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_active)
                                        .on_press(move || on_select_rail_pack(pack))
                                        .w_full()
                                        .px(px(12.0))
                                        .py(px(10.0))
                                        .rounded(px(8.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_3()
                                        .border_1()
                                        .border_color(move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            view()
                                                .flex_col()
                                                .items_start()
                                                .gap(px(2.0))
                                                .flex_1()
                                                .min_w(px(200.0))
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text(pack.label())
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                        )
                                                        .child(
                                                            text(move || {
                                                                match (is_active(), is_default) {
                                                                    (true, true) => {
                                                                        "Active | Default"
                                                                    }
                                                                    (true, false) => "Active",
                                                                    (false, true) => "Default",
                                                                    (false, false) => "",
                                                                }
                                                            })
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                if is_active() {
                                                                    theme().primary
                                                                } else {
                                                                    theme().muted_foreground
                                                                }
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    text(pack.subtitle())
                                                        .text_size(px(11.0))
                                                        .text_left()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                        .child(preview_row),
                                );
                            }
                            pack_list
                        }),
                )
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    text("Toolbar, Panel & Chrome Icons (2 Styles)")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(pill_badge(move || {
                                    chrome_icon_style.get().label().to_owned()
                                })),
                        )
                        .child(
                            text("Switch all 42 toolbar, Explorer, panel header, Start Page, and Typst Studio icons between the default Adobe Acrobat 2026 Model vectors and the previous monochrome icons:")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut style_list = view().flex_col().gap_2();
                            for style in ChromeIconStyle::ALL {
                                let is_active = move || chrome_icon_style.get() == style;
                                let is_default = style == ChromeIconStyle::AcrobatModel;
                                let mut preview_row = view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().sidebar)
                                    .border_1()
                                    .border_color(move || theme().border);
                                for ic in preview_chrome_icons {
                                    preview_row = preview_row.child(icon_view_preview_style(
                                        ic,
                                        17.0,
                                        style,
                                        move || sync_icons_with_theme.get(),
                                        move || family_idx.get(),
                                    ));
                                }

                                style_list = style_list.child(
                                    button()
                                        .test_id(chrome_icon_style_test_id(style))
                                        .accessibility_label(format!(
                                            "Toolbar and Chrome Icons: {}",
                                            style.label()
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_active)
                                        .on_press(move || on_select_chrome_icon_style(style))
                                        .w_full()
                                        .px(px(12.0))
                                        .py(px(10.0))
                                        .rounded(px(8.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_3()
                                        .border_1()
                                        .border_color(move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            view()
                                                .flex_col()
                                                .items_start()
                                                .gap(px(2.0))
                                                .flex_1()
                                                .min_w(px(200.0))
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text(style.label())
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                        )
                                                        .child(
                                                            text(move || {
                                                                match (is_active(), is_default) {
                                                                    (true, true) => {
                                                                        "Active | Default"
                                                                    }
                                                                    (true, false) => "Active",
                                                                    (false, true) => "Default",
                                                                    (false, false) => "",
                                                                }
                                                            })
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                if is_active() {
                                                                    theme().primary
                                                                } else {
                                                                    theme().muted_foreground
                                                                }
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    text(style.subtitle())
                                                        .text_size(px(11.0))
                                                        .text_left()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                        .child(preview_row),
                                );
                            }
                            style_list
                        }),
                ),
        )
        // Card 4: Default Typst Preview Background Reading Theme Swatches
        .child(
            surface_card()
                .child(card_group_header(
                    "Typst Preview Paper & Reading Theme",
                    pill_badge(move || preview_bg_theme.get().label().to_owned()),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            text("Choose the default paper background tint for live Typst document previews:")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut swatches =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for choice in PreviewBackgroundTheme::ALL {
                                let pal = choice.palette();
                                let paper = rgb_swatch_to_hsla(pal.paper);
                                let ink = rgb_swatch_to_hsla(pal.ink);
                                let is_active = move || preview_bg_theme.get() == choice;
                                swatches = swatches.child(
                                    button()
                                        .accessibility_label(format!(
                                            "Settings Preview Background: {}",
                                            choice.label()
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_active)
                                        .on_press(move || on_select_preview_bg(choice))
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            view()
                                                .w(px(15.0))
                                                .h(px(15.0))
                                                .rounded(px(3.5))
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .bg(paper)
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    text("A")
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(ink),
                                                ),
                                        )
                                        .child(
                                            text(choice.label())
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        ),
                                );
                            }
                            swatches
                        }),
                ),
        )
        // Card 5: Toolbar, Sidebar & Math Icons Size
        .child(
            surface_card()
                .child(card_group_header(
                    "Toolbar, Sidebar & Math Icons Size",
                    pill_badge(move || format!("{}px", typst_icon_size_px.get())),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(14.0))
                        .child(
                            text("Resize icons across the app toolbar, left rail, Typst preview bar, and math symbol palette (12px-36px):")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut presets =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for (px_val, label) in [
                                (16_u16, "16px Small"),
                                (20_u16, "20px Default"),
                                (24_u16, "24px Large"),
                                (28_u16, "28px XL"),
                                (32_u16, "32px Huge"),
                            ] {
                                let is_sel = move || typst_icon_size_px.get() == px_val;
                                presets = presets.child(
                                    button()
                                        .accessibility_label(format!(
                                            "Set Toolbar Icon Size to {label}"
                                        ))
                                        .selected(is_sel)
                                        .on_press(move || on_set_icon_size(px_val))
                                        .cursor(Cursor::Pointer)
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            presets
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(action_button(
                                    "Decrease (−)",
                                    ButtonVariant::Secondary,
                                    on_decrease_icon_size,
                                ))
                                .child(action_button(
                                    "Increase (+)",
                                    ButtonVariant::Secondary,
                                    on_increase_icon_size,
                                ))
                                .child(action_button(
                                    "Reset (20px)",
                                    ButtonVariant::Ghost,
                                    on_reset_icon_size,
                                )),
                        ),
                ),
        )
        // Card 6: Home / Start Page Icon & Font Size
        .child(
            surface_card()
                .test_id("settings-start-page-sizing-card")
                .child(card_group_header(
                    "Home / Start Page Icon & Font Size",
                    pill_badge(move || {
                        format!(
                            "Icons {}px | Text {}px",
                            start_page_icon_size_px.get(),
                            start_page_font_size_px.get()
                        )
                    }),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(14.0))
                        .child(
                            text("Home Page Icon Size (14px-40px, default 24px): adjusts Quick Actions, Workspaces, Open Tabs, and Capability icons.")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut presets =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for (px_val, label) in [
                                (18_u16, "18px Compact"),
                                (24_u16, "24px Default"),
                                (28_u16, "28px Large"),
                                (32_u16, "32px XL"),
                                (36_u16, "36px Huge"),
                            ] {
                                let is_sel = move || start_page_icon_size_px.get() == px_val;
                                let tid = format!("start-page-icon-size-preset-{px_val}");
                                presets = presets.child(
                                    button()
                                        .test_id(tid.as_str())
                                        .accessibility_label(format!(
                                            "Set Home Page Icon Size to {label}"
                                        ))
                                        .selected(is_sel)
                                        .on_press(move || on_set_start_page_icon_size(px_val))
                                        .cursor(Cursor::Pointer)
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            presets
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    action_button(
                                        "Icon -",
                                        ButtonVariant::Secondary,
                                        move || {
                                            let cur = start_page_icon_size_px.get_untracked();
                                            on_set_start_page_icon_size(
                                                cur.saturating_sub(START_PAGE_ICON_SIZE_STEP),
                                            );
                                        },
                                    ),
                                )
                                .child(
                                    action_button(
                                        "Icon +",
                                        ButtonVariant::Secondary,
                                        move || {
                                            let cur = start_page_icon_size_px.get_untracked();
                                            on_set_start_page_icon_size(
                                                cur.saturating_add(START_PAGE_ICON_SIZE_STEP),
                                            );
                                        },
                                    ),
                                )
                                .child(action_button(
                                    "Reset Icon (24px)",
                                    ButtonVariant::Ghost,
                                    move || {
                                        on_set_start_page_icon_size(START_PAGE_ICON_SIZE_DEFAULT);
                                    },
                                )),
                        ),
                )
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(14.0))
                        .child(
                            text("Home Page Font Size (11px-26px, default 16px): adjusts Quick Actions, Workspaces, Open Tabs, and Capability text.")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child({
                            let mut presets =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for (px_val, label) in [
                                (13_u16, "13px Compact"),
                                (16_u16, "16px Default"),
                                (18_u16, "18px Large"),
                                (20_u16, "20px XL"),
                                (22_u16, "22px Huge"),
                            ] {
                                let is_sel = move || start_page_font_size_px.get() == px_val;
                                let tid = format!("start-page-font-size-preset-{px_val}");
                                presets = presets.child(
                                    button()
                                        .test_id(tid.as_str())
                                        .accessibility_label(format!(
                                            "Set Home Page Font Size to {label}"
                                        ))
                                        .selected(is_sel)
                                        .on_press(move || on_set_start_page_font_size(px_val))
                                        .cursor(Cursor::Pointer)
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            presets
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    action_button(
                                        "Font -",
                                        ButtonVariant::Secondary,
                                        move || {
                                            let cur = start_page_font_size_px.get_untracked();
                                            on_set_start_page_font_size(
                                                cur.saturating_sub(START_PAGE_FONT_SIZE_STEP),
                                            );
                                        },
                                    ),
                                )
                                .child(
                                    action_button(
                                        "Font +",
                                        ButtonVariant::Secondary,
                                        move || {
                                            let cur = start_page_font_size_px.get_untracked();
                                            on_set_start_page_font_size(
                                                cur.saturating_add(START_PAGE_FONT_SIZE_STEP),
                                            );
                                        },
                                    ),
                                )
                                .child(action_button(
                                    "Reset Font (16px)",
                                    ButtonVariant::Ghost,
                                    move || {
                                        on_set_start_page_font_size(START_PAGE_FONT_SIZE_DEFAULT);
                                    },
                                )),
                        ),
                ),
        )
}

/// Renders the Editor & Writing Preferences section: font size, keymap profile, word wrap,
/// line numbers, whitespace, offline spell check, auto-pairs, inline Git blame, focus dim,
/// and Markdown auto-preview.
fn editor_section(
    ed: EditorPreferencesSettings,
    on_set_font_family: impl Fn(String) + Copy + 'static,
    on_set_font_size: impl Fn(f32) + Copy + 'static,
    on_set_input_profile: impl Fn(InputProfile) + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let font_family_sig = ed.editor_font_family;
    let font_sig = ed.editor_font_size;
    let profile_sig = ed.input_profile;

    view()
        .flex_col()
        .gap(px(14.0))
        // Header + Active Font Family & Size Badge
        .child(settings_section_header(
            Icon::FileText,
            "Editor & Writing",
            "Configure typography, keymap bindings, readability aids, and code intelligence",
            pill_badge(move || {
                font_family_sig.with(|fam| {
                    let name = if fam.trim().is_empty() {
                        "Maple Mono NF"
                    } else {
                        fam.trim()
                    };
                    format!("{name} | {:.1}pt", font_sig.get())
                })
            }),
        ))
        // Card 1: Typography & Keymap
        .child(
            surface_card()
                .child(card_group_header(
                    "Typography & Keymap",
                    text("Uses native Regular, Bold, and Italic faces")
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            text("Editor Font Family")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child({
                            let mut row =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for fam in [
                                "Maple Mono NF",
                                "JetBrains Mono",
                                "Cascadia Code",
                                "Fira Code",
                                "Consolas",
                            ] {
                                let is_sel = move || {
                                    font_family_sig
                                        .with(|cur| cur.trim().eq_ignore_ascii_case(fam))
                                };
                                row = row.child(
                                    button()
                                        .accessibility_label(format!(
                                            "Set Editor Font Family to {fam}"
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_sel)
                                        .on_press(move || on_set_font_family(fam.to_owned()))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(fam)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            row
                        })
                        .child(search_input(
                            "Or type any installed font family (e.g. Victor Mono, Iosevka, Monaspace Neon) and press Enter...",
                            font_family_sig,
                            move |submitted: &str| on_set_font_family(submitted.to_owned()),
                        )),
                )
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .p(px(14.0))
                        .child(
                            view()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    text("Editor Font Size")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("9pt to 28pt, or use Ctrl + Mouse Wheel over the editor pane")
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child({
                            let mut row =
                                view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for (pt, label) in [
                                (11.0_f32, "11pt Compact"),
                                (13.0_f32, "13pt Default"),
                                (15.0_f32, "15pt Comfortable"),
                                (18.0_f32, "18pt Large"),
                            ] {
                                let is_sel = move || (font_sig.get() - pt).abs() < 0.25;
                                row = row.child(
                                    button()
                                        .accessibility_label(format!(
                                            "Set Editor Font Size to {label}"
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_sel)
                                        .on_press(move || on_set_font_size(pt))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            row.child(action_button("A−", ButtonVariant::Secondary, move || {
                                on_set_font_size((font_sig.get_untracked() - 1.0).clamp(9.0, 28.0));
                            }))
                            .child(action_button("A+", ButtonVariant::Secondary, move || {
                                on_set_font_size((font_sig.get_untracked() + 1.0).clamp(9.0, 28.0));
                            }))
                        }),
                )
                .child(card_row_divider())
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .child(
                            view()
                                .flex_col()
                                .min_w(px(180.0))
                                .flex_1()
                                .gap(px(2.0))
                                .child(
                                    text("Keyboard Editing Profile")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Switch between standard VS Code shortcuts, Vim/LazyVim modal editing, or Hybrid mode")
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child({
                            let mut seg = view()
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .p(px(3.0))
                                .rounded(px(8.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().muted)
                                .border_1()
                                .border_color(move || theme().border);
                            for (profile, label) in [
                                (InputProfile::StandardVsCode, "VS Code"),
                                (InputProfile::VimLazyVim, "Vim / LazyVim"),
                                (InputProfile::Hybrid, "Hybrid"),
                            ] {
                                let is_sel = move || profile_sig.get() == profile;
                                seg = seg.child(
                                    button()
                                        .accessibility_label(format!("Input Profile: {label}"))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_sel)
                                        .on_press(move || on_set_input_profile(profile))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(move || {
                                            if is_sel() {
                                                theme().card
                                            } else {
                                                theme().muted
                                            }
                                        })
                                        .hover(|s| s.opacity(0.9))
                                        .child(
                                            text(label)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().foreground
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            seg
                        }),
                ),
        )
        // Card 2: Reading, Writing & Layout
        .child(
            surface_card()
                .child(card_group_header("Reading, Writing & Layout", view()))
                .child(toggle_setting_row(
                    "Word Wrap (Alt+Z)",
                    "Soft-wrap long paragraphs and code lines at the editor viewport width",
                    ed.word_wrap,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Show Line Numbers",
                    "Display line numbers in the left editor gutter",
                    ed.show_line_numbers,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap(px(9.0))
                        .px(px(14.0))
                        .py(px(11.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_col()
                                        .min_w(px(0.0))
                                        .flex_1()
                                        .gap(px(2.0))
                                        .child(
                                            text("Current Line Highlight")
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text("Choose a distinctive active-line band and framed gutter line-number badge (Option 1 default)")
                                                .text_size(px(11.0))
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(pill_badge(move || {
                                    ed.current_line_style.get().label().to_owned()
                                })),
                        )
                        .child({
                            let cur_style = ed.current_line_style;
                            let mut row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
                            for style in CurrentLineStyle::ALL {
                                let is_sel = move || cur_style.get() == style;
                                let (swatch_fill, swatch_border) = match style {
                                    CurrentLineStyle::AccentBand => (
                                        rgb_swatch_to_hsla([214, 228, 255]),
                                        rgb_swatch_to_hsla([37, 99, 235]),
                                    ),
                                    CurrentLineStyle::WarmAmber => (
                                        rgb_swatch_to_hsla([255, 245, 204]),
                                        rgb_swatch_to_hsla([217, 119, 6]),
                                    ),
                                    CurrentLineStyle::NeutralFramed => (
                                        rgb_swatch_to_hsla([209, 207, 217]),
                                        rgb_swatch_to_hsla([156, 155, 163]),
                                    ),
                                    CurrentLineStyle::Off => (
                                        rgb_swatch_to_hsla([241, 245, 249]),
                                        rgb_swatch_to_hsla([148, 163, 184]),
                                    ),
                                };
                                row = row.child(
                                    button()
                                        .test_id(style.test_id())
                                        .accessibility_label(format!(
                                            "Current Line Highlight: {}",
                                            style.label()
                                        ))
                                        .selected(is_sel)
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            cur_style.set(style);
                                            on_editor_change();
                                        })
                                        .h(px(28.0))
                                        .px(px(10.0))
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_sel() {
                                                theme().accent
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .active(|s| s.opacity(0.84))
                                        .child(
                                            view()
                                                .w(px(13.0))
                                                .h(px(11.0))
                                                .rounded(px(3.5))
                                                .border_curve(BorderCurve::Continuous)
                                                .bg(swatch_fill)
                                                .border(px(1.5))
                                                .border_color(swatch_border),
                                        )
                                        .child(
                                            text(style.label())
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_sel() {
                                                        theme().foreground
                                                    } else {
                                                        theme().secondary_foreground
                                                    }
                                                }),
                                        ),
                                );
                            }
                            row
                        }),
                )
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Scroll Past Last Line",
                    "Allow scrolling past the end of the document by up to a chosen number of extra lines (default 15)",
                    ed.scroll_beyond_last_line,
                    on_editor_change,
                ))
                .child(when(
                    move || ed.scroll_beyond_last_line.get(),
                    move || {
                        let beyond_count = ed.scroll_beyond_last_line_count;
                        let count_draft = signal(beyond_count.get_untracked().to_string());
                        let apply_count = move |next: u32| {
                            let clamped =
                                next.clamp(SCROLL_BEYOND_LINES_MIN, SCROLL_BEYOND_LINES_MAX);
                            beyond_count.set(clamped);
                            count_draft.set(clamped.to_string());
                            on_editor_change();
                        };
                        view()
                            .flex_col()
                            .gap(px(8.0))
                            .px(px(14.0))
                            .pb(px(11.0))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        view()
                                            .flex_col()
                                            .min_w(px(180.0))
                                            .flex_1()
                                            .gap(px(2.0))
                                            .child(
                                                text("Maximum Lines Past Last Line")
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                text("Adjust how many extra blank lines you can scroll past the bottom (0 to 100)")
                                                    .text_size(px(11.0))
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(
                                                button()
                                                    .test_id("setting-scroll-beyond-dec5")
                                                    .accessibility_label("Decrease extra lines by 5")
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        apply_count(step_scroll_beyond_lines(
                                                            beyond_count.get_untracked(),
                                                            -5,
                                                        ));
                                                    })
                                                    .h(px(26.0))
                                                    .px(px(7.0))
                                                    .rounded(px(6.0))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text("-5")
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || theme().foreground),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .test_id("setting-scroll-beyond-dec1")
                                                    .accessibility_label("Decrease extra lines by 1")
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        apply_count(step_scroll_beyond_lines(
                                                            beyond_count.get_untracked(),
                                                            -1,
                                                        ));
                                                    })
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .rounded(px(6.0))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text("-")
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    ),
                                            )
                                            .child(
                                                input()
                                                    .test_id("setting-scroll-beyond-input")
                                                    .placeholder("15")
                                                    .value(move || {
                                                        let current = beyond_count.get();
                                                        let draft = count_draft.get();
                                                        if draft.trim().parse::<u32>().ok()
                                                            == Some(current)
                                                        {
                                                            draft
                                                        } else {
                                                            current.to_string()
                                                        }
                                                    })
                                                    .on_change(move |raw: &str| {
                                                        let digits_only: String = raw
                                                            .chars()
                                                            .filter(char::is_ascii_digit)
                                                            .take(3)
                                                            .collect();
                                                        count_draft.set(digits_only.clone());
                                                        if let Ok(parsed) =
                                                            digits_only.parse::<u32>()
                                                        {
                                                            let clamped = parsed.clamp(
                                                                SCROLL_BEYOND_LINES_MIN,
                                                                SCROLL_BEYOND_LINES_MAX,
                                                            );
                                                            beyond_count.set(clamped);
                                                            on_editor_change();
                                                        }
                                                    })
                                                    .on_submit(move |raw: &str| {
                                                        if let Ok(parsed) =
                                                            raw.trim().parse::<u32>()
                                                        {
                                                            apply_count(parsed);
                                                        } else {
                                                            count_draft.set(
                                                                beyond_count
                                                                    .get_untracked()
                                                                    .to_string(),
                                                            );
                                                        }
                                                    })
                                                    .w(px(54.0))
                                                    .h(px(26.0))
                                                    .px(px(6.0))
                                                    .rounded(px(6.0))
                                                    .bg(move || theme().background)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .text_xs()
                                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                                    .text_center()
                                                    .text_color(move || theme().foreground)
                                                    .caret_color(|| color(theme().primary)),
                                            )
                                            .child(
                                                button()
                                                    .test_id("setting-scroll-beyond-inc1")
                                                    .accessibility_label("Increase extra lines by 1")
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        apply_count(step_scroll_beyond_lines(
                                                            beyond_count.get_untracked(),
                                                            1,
                                                        ));
                                                    })
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .rounded(px(6.0))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text("+")
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .test_id("setting-scroll-beyond-inc5")
                                                    .accessibility_label("Increase extra lines by 5")
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        apply_count(step_scroll_beyond_lines(
                                                            beyond_count.get_untracked(),
                                                            5,
                                                        ));
                                                    })
                                                    .h(px(26.0))
                                                    .px(px(7.0))
                                                    .rounded(px(6.0))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text("+5")
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || theme().foreground),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .test_id("setting-scroll-beyond-value")
                                                    .child(pill_badge(move || {
                                                        let n = beyond_count.get();
                                                        if n == 1 {
                                                            "1 line".to_owned()
                                                        } else {
                                                            format!("{n} lines")
                                                        }
                                                    })),
                                            ),
                                    ),
                            )
                            .child({
                                let mut presets =
                                    view().flex_row().flex_wrap().items_center().gap(px(5.0));
                                for (preset, label, tid) in [
                                    (5_u32, "5", "setting-scroll-beyond-preset-5"),
                                    (10_u32, "10", "setting-scroll-beyond-preset-10"),
                                    (
                                        SCROLL_BEYOND_LINES_DEFAULT,
                                        "15 (Default)",
                                        "setting-scroll-beyond-preset-15",
                                    ),
                                    (25_u32, "25", "setting-scroll-beyond-preset-25"),
                                    (40_u32, "40", "setting-scroll-beyond-preset-40"),
                                ] {
                                    let is_sel = move || beyond_count.get() == preset;
                                    presets = presets.child(
                                        button()
                                            .test_id(tid)
                                            .accessibility_label(format!(
                                                "Set extra scroll lines to {preset}"
                                            ))
                                            .selected(is_sel)
                                            .cursor(Cursor::Pointer)
                                            .on_press(move || apply_count(preset))
                                            .h(px(24.0))
                                            .px(px(8.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(move || {
                                                if is_sel() {
                                                    theme().primary
                                                } else {
                                                    theme().border
                                                }
                                            })
                                            .bg(move || {
                                                if is_sel() {
                                                    theme().accent
                                                } else {
                                                    theme().background
                                                }
                                            })
                                            .hover(|s| s.bg(move || theme().accent))
                                            .child(
                                                text(label)
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        if is_sel() {
                                                            theme().foreground
                                                        } else {
                                                            theme().secondary_foreground
                                                        }
                                                    }),
                                            ),
                                    );
                                }
                                presets
                            })
                    },
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Render Whitespace Characters",
                    "Show subtle dot and arrow glyphs for spaces and tabs",
                    ed.show_whitespaces,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Offline Spell Check (F7)",
                    "Highlight spelling suggestions in prose and comments completely offline",
                    ed.spell_check_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Auto-Close Brackets & Quotes",
                    "Automatically insert closing (), [], {}, \"\", and $ pairs while typing",
                    ed.auto_pairs_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Focus Dimming (Twilight Mode)",
                    "Gently dim surrounding paragraphs to keep visual focus on the active block",
                    ed.focus_dim_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Markdown Auto-Preview",
                    "Automatically open side-by-side live Markdown preview when opening .md files",
                    ed.markdown_auto_preview,
                    on_editor_change,
                )),
        )
        // Card 3: Code Intelligence, Visual Aids & Explorer
        .child(
            surface_card()
                .child(card_group_header(
                    "Code Intelligence, Visual Aids & Explorer",
                    view(),
                ))
                .child(toggle_setting_row(
                    "Sticky Scroll (Alt+Shift+G)",
                    "Pin enclosing code scopes and Markdown/Typst headings at the top of the editor while scrolling",
                    ed.sticky_scroll_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Auto-Highlight Matching Word",
                    "Highlight every other occurrence of the word or selection under the cursor with a live count pill",
                    ed.auto_highlight_word_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Rainbow Bracket Pair Colorization",
                    "Color-code nested (), [], {} pairs by depth and glow the active enclosing bracket pair",
                    ed.rainbow_brackets_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "GPU Minimap & Overview Ruler (Alt+Shift+N)",
                    "Show a clickable bird's-eye code overview with Git, diagnostic, TODO, and search markers",
                    ed.minimap_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Universal Inline Color Swatches (Pigments)",
                    "Paint #hex, rgb(), hsl(), oklch(), and luma() color literals directly in their true color",
                    ed.pigments_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Inline Git Blame",
                    "Show commit author and summary hints for the current line in Git repositories",
                    ed.git_blame_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Automatic Local History Snapshots",
                    "Capture rolling local snapshots on every save for the unified Local + Git File Timeline",
                    ed.local_history_enabled,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Hide Binary & Executable Files in Explorer",
                    "Filter .exe, .dll, .dat, .pdb, and OS junk from the Explorer sidebar tree",
                    ed.explorer_hide_binaries,
                    on_editor_change,
                )),
        )
}

/// Renders the Startup, Scratch / Home Storage, Session Resume & Privacy section.
#[allow(clippy::too_many_arguments)]
fn startup_privacy_section(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    on_experience_change: impl Fn() + Copy + 'static,
    on_set_scratch_home: impl Fn(String) + Copy + 'static,
    on_browse_scratch_home: impl Fn() + Copy + 'static,
    on_reset_scratch_home: impl Fn() + Copy + 'static,
    on_open_scratch_home: impl Fn() + Copy + 'static,
    on_toggle_privacy_shield: impl Fn() + Copy + 'static,
    on_toggle_offline: impl Fn() + Copy + 'static,
    on_toggle_trust: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap(px(12.0))
        .child(settings_section_header(
            Icon::Shield,
            "Startup, Session Resume & Privacy",
            "Guard screen confidentiality, control offline network boundaries, and manage session restore & scratch files",
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink(0.0)
                .child(when(
                    move || ed.prevent_screen_capture.get(),
                    move || pill_badge("Privacy Shield: ON"),
                ))
                .child(pill_badge(move || {
                    if exp.remember_last_session.get() {
                        "Resume On".to_owned()
                    } else {
                        "Fresh Start".to_owned()
                    }
                })),
        ))
        // Card 1: Privacy Shield & Security
        .child(
            surface_card()
                .child(card_group_header("Privacy Shield & Security", view()))
                // Privacy Shield hero row (mobile FLAG_SECURE equivalent)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .bg(move || {
                            if ed.prevent_screen_capture.get() {
                                theme().primary.opacity(0.08)
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .hover(|s| s.bg(move || theme().accent.opacity(0.4)))
                        .child(
                            view()
                                .w(px(32.0))
                                .h(px(32.0))
                                .flex_shrink(0.0)
                                .rounded(px(8.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || {
                                    if ed.prevent_screen_capture.get() {
                                        theme().primary.opacity(0.18)
                                    } else {
                                        theme().muted
                                    }
                                })
                                .items_center()
                                .justify_center()
                                .child(icon_view_tinted(Icon::Shield, 16.0, move || {
                                    if ed.prevent_screen_capture.get() {
                                        theme().primary
                                    } else {
                                        theme().muted_foreground
                                    }
                                })),
                        )
                        .child(
                            view()
                                .flex_col()
                                .min_w(px(0.0))
                                .flex_1()
                                .gap(px(3.0))
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            text("Prevent Screenshots & Screen Recording (Privacy Shield)")
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(pill_badge("Ctrl+Shift+Alt+P")),
                                )
                                .child(
                                    text(ecclesia_ui::privacy::platform_privacy_shield_support_note())
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_shrink(0.0)
                                .child(pill_badge(move || {
                                    if ed.prevent_screen_capture.get() {
                                        "Protected".to_owned()
                                    } else {
                                        "Off".to_owned()
                                    }
                                }))
                                .child(toggle_switch(
                                    Some("privacy-shield-toggle"),
                                    "Prevent Screenshots & Screen Recording (Privacy Shield)",
                                    ed.prevent_screen_capture,
                                    on_toggle_privacy_shield,
                                )),
                        ),
                )
                .child(card_row_divider())
                .child(command_toggle_row(
                    "Air-Gapped Offline Mode",
                    "Block all outbound network calls across LSP, packages, and remote tools",
                    ed.offline_mode,
                    "Offline",
                    "Local-First",
                    on_toggle_offline,
                ))
                .child(card_row_divider())
                .child(command_toggle_row(
                    "Workspace Trust",
                    "Allow workspace-scoped tools, formatters, and project snippets in the current folder",
                    ed.workspace_trusted,
                    "Trusted",
                    "Restricted",
                    on_toggle_trust,
                )),
        )
        // Card 2: Session Resume & Scratch Storage
        .child(
            surface_card()
                .child(card_group_header("Session Resume & Scratch Storage", view()))
                .child(toggle_setting_row(
                    "Remember Last Workspace & Document",
                    "Restore your last workspace, open tabs, preview layout, sidebar, and cursor state from before closing",
                    exp.remember_last_session,
                    on_experience_change,
                ))
                .child(
                    view()
                        .px(px(14.0))
                        .pb(px(11.0))
                        .child(
                            view()
                                .w_full()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(move || theme().muted.opacity(0.45))
                                .child(
                                    text(move || exp.session_summary.get())
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(card_row_divider())
                .child(
                    view()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(14.0))
                        .child(
                            view()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    text("Scratch / Home Directory")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Default folder where scratch files, persistent Buffer Notes, and startup fallback live (never the app install directory)")
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(view().flex_1().child(search_input(
                                    "Enter folder path (e.g. ~/Documents/Ecclesia) and press Enter...",
                                    ed.scratch_home_dir,
                                    move |submitted: &str| on_set_scratch_home(submitted.to_owned()),
                                )))
                                .child(action_button(
                                    "Browse...",
                                    ButtonVariant::Secondary,
                                    on_browse_scratch_home,
                                ))
                                .child(action_button("Save", ButtonVariant::Primary, move || {
                                    on_set_scratch_home(ed.scratch_home_dir.get_untracked());
                                })),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(action_button(
                                    "Open in Explorer",
                                    ButtonVariant::Secondary,
                                    on_open_scratch_home,
                                ))
                                .child(action_button(
                                    "Reset to Default",
                                    ButtonVariant::Ghost,
                                    on_reset_scratch_home,
                                )),
                        ),
                ),
        )
}

/// Renders the Typst Experience & Smooth Scrolling live toggles section.
fn typst_experience_section(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    on_change: impl Fn() + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let conceal_tier_btn = button()
        .cursor(Cursor::Pointer)
        .on_press(move || {
            let next = exp
                .math_conceal_mode
                .with_untracked(|m| next_math_conceal_mode(m));
            exp.math_conceal_mode.set(next.to_owned());
            exp.math_conceal_enabled.set(next != "off");
            on_change();
        })
        .h(px(26.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.85))
        .child(
            text(move || {
                exp.math_conceal_mode
                    .with(|m| format!("Conceal Tier: {}", m.to_ascii_uppercase()))
            })
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || theme().secondary_foreground),
        );

    view()
        .flex_col()
        .gap(px(12.0))
        .child(settings_section_header(
            Icon::BookOpen,
            "Typst Experience & Smooth Scrolling",
            "Tune live compilation, motion choreography, inline math concealing, and Typst Studio symbol tiles",
            conceal_tier_btn,
        ))
        // Card 1: Live Compilation & Motion
        .child(
            surface_card()
                .child(card_group_header("Live Compilation & Motion", view()))
                .child(toggle_setting_row(
                    "Auto-Compile Typst on Type",
                    "Continuously update the live Typst preview in-process as you edit",
                    ed.typst_auto_compile,
                    on_editor_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Smooth Scrolling",
                    "Interpolate wheel and sync scrolling across editor and preview panes",
                    exp.smooth_scrolling,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Mini Animate (Smooth Cursor, Panels & Modals)",
                    "GPU-composited cursor trail while typing/jumping plus smooth panel resize & modal open",
                    exp.mini_animate_enabled,
                    on_change,
                ))
                .child(card_row_divider())
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .hover(|s| s.bg(move || theme().accent.opacity(0.4)))
                        .child(
                            view()
                                .flex_col()
                                .min_w(px(0.0))
                                .flex_1()
                                .gap(px(2.0))
                                .child(
                                    text("Cursor Trail Style (mini.animate)")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Cycle between Comet, Path Line, and Glow Pulse caret trail renderers")
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            button()
                                .accessibility_label("Cycle Mini Animate Cursor Trail Style")
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    exp.mini_animate_cursor_style.update(|s| *s = s.next());
                                    on_change();
                                })
                                .h(px(28.0))
                                .px(px(11.0))
                                .items_center()
                                .justify_center()
                                .rounded(px(7.0))
                                .border_curve(BorderCurve::Continuous)
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().secondary)
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.85))
                                .child(
                                    text(move || {
                                        format!(
                                            "Cursor: {}",
                                            exp.mini_animate_cursor_style.get().label()
                                        )
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().secondary_foreground),
                                ),
                        ),
                ),
        )
        // Card 2: Math, Authoring & Preview
        .child(
            surface_card()
                .child(card_group_header("Math, Authoring & Preview", view()))
                .child(toggle_setting_row(
                    "Inline Math Concealing",
                    "Render Typst $...$ symbols, scripts, and accents inline (reveals on caret line)",
                    exp.math_conceal_enabled,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Smart Lists & Auto-Renumbering",
                    "Continue bullets/enums on Enter and keep numeric Typst lists sequentially numbered",
                    exp.auto_renumber_lists,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Hover Periscope SVG",
                    "Show rendered Tinymist Hover Periscope SVG snapshots in hover tooltips",
                    exp.hover_periscope,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Image-Preserving Dark Mode",
                    "Keep raster photos and figures uninverted while darkening Typst preview pages",
                    exp.preserve_images_in_dark,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Opt-in Typst Prose Shortcuts (Ctrl+B / Ctrl+I / Ctrl+U)",
                    "Writer-mode formatting shortcuts in .typ/.md (Alt+Shift+B/I/U always active)",
                    exp.prose_shortcuts,
                    on_change,
                ))
                .child(card_row_divider())
                .child(toggle_setting_row(
                    "Auto-Expand Math Snippets",
                    "Automatically expand Typst math abbreviations while typing inside $...$",
                    exp.auto_expand_math_snippets,
                    on_change,
                )),
        )
        // Card 3: Typst Studio Symbol Picker
        .child(
            surface_card()
                .child(card_group_header("Typst Studio Symbol Picker", view()))
                .child(toggle_setting_row_with_id(
                    "setting-typst-symbol-names",
                    "Show Symbol Names in Typst Studio",
                    "Show compact Typst command names beneath each math symbol tile (turn off for glyph-only boxes)",
                    exp.typst_symbol_show_names,
                    on_change,
                ))
                .child(card_row_divider())
                .child(symbol_box_fill_row(exp.typst_symbol_fill_pct, on_change)),
        )
}

/// Renders the configurable `Symbol Box Fill (%)` stepper + quick presets row (`50%..=100%`, default `92%`).
fn symbol_box_fill_row(
    fill_pct: Signal<u16>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    const PRESETS: [(u16, &str, &str); 4] = [
        (65, "65%", "setting-typst-symbol-fill-65"),
        (80, "80%", "setting-typst-symbol-fill-80"),
        (92, "92%", "setting-typst-symbol-fill-92"),
        (100, "100%", "setting-typst-symbol-fill-100"),
    ];

    let mut presets_row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    for (pct, label, tid) in PRESETS {
        presets_row = presets_row.child(
            button()
                .test_id(tid)
                .accessibility_label(format!("Set Symbol Box Fill to {label}"))
                .selected(move || fill_pct.get() == pct)
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    fill_pct.set(pct);
                    on_change();
                })
                .h(px(26.0))
                .px(px(10.0))
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .border_1()
                .border_color(move || {
                    if fill_pct.get() == pct {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if fill_pct.get() == pct {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.opacity(0.9))
                .active(|s| s.opacity(0.82))
                .child(
                    text(label)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if fill_pct.get() == pct {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        );
    }

    view()
        .flex_col()
        .gap(px(9.0))
        .px(px(14.0))
        .py(px(11.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .child(
                    view()
                        .flex_col()
                        .min_w(px(0.0))
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            text("Symbol Box Fill (%)")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("Fraction of each Typst Studio symbol box filled by the rendered Typst SVG glyph (50% to 100%, default 92%)")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(3.0))
                        .p(px(3.0))
                        .rounded(px(8.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            button()
                                .test_id("setting-typst-symbol-fill-dec")
                                .accessibility_label("Decrease Symbol Box Fill")
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    let next = fill_pct
                                        .get_untracked()
                                        .saturating_sub(TYPST_SYMBOL_FILL_PCT_STEP)
                                        .clamp(TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_MAX);
                                    fill_pct.set(next);
                                    on_change();
                                })
                                .w(px(24.0))
                                .h(px(24.0))
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .bg(move || theme().card)
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text("−")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            button()
                                .test_id("setting-typst-symbol-fill-reset")
                                .accessibility_label("Reset Symbol Box Fill to 92%")
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    fill_pct.set(TYPST_SYMBOL_FILL_PCT_DEFAULT);
                                    on_change();
                                })
                                .h(px(24.0))
                                .px(px(9.0))
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text(move || format!("{}%", fill_pct.get()))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            button()
                                .test_id("setting-typst-symbol-fill-inc")
                                .accessibility_label("Increase Symbol Box Fill")
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    let next = fill_pct
                                        .get_untracked()
                                        .saturating_add(TYPST_SYMBOL_FILL_PCT_STEP)
                                        .clamp(TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_MAX);
                                    fill_pct.set(next);
                                    on_change();
                                })
                                .w(px(24.0))
                                .h(px(24.0))
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .bg(move || theme().card)
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text("+")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                ),
                        ),
                ),
        )
        .child(presets_row)
}

/// Renders the System Typst & Tinymist Toolchain Path Overrides section.
fn toolchain_section(
    typst_path_input: Signal<String>,
    tinymist_path_input: Signal<String>,
    live_state: Signal<TypstLiveState>,
    on_save_and_apply: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap(px(12.0))
        .child(settings_section_header(
            Icon::Terminal,
            "Typst & Tinymist Toolchain",
            "Use Ecclesia's built-in Typst 0.15.1 engine or override system executables for background LSP & exports",
            view(),
        ))
        // Card 1: Typst Path
        .child(
            surface_card()
                .child(card_group_header(
                    "System Typst Binary Path",
                    pill_badge(move || {
                        live_state.with(|s| {
                            s.detected_typst.as_ref().map_or_else(
                                || "Built-in Typst 0.15.1".to_owned(),
                                |t| {
                                    t.version
                                        .clone()
                                        .unwrap_or_else(|| "Detected".to_owned())
                                },
                            )
                        })
                    }),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(14.0))
                        .child(
                            text("Leave blank to use Ecclesia's built-in Typst 0.15.1 engine & auto-detect system PATH, or paste the full path to `typst.exe` / `typst`:")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(search_input(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\typst\typst.exe",
                            typst_path_input,
                            move |_| on_save_and_apply(),
                        ))
                        .child(
                            view()
                                .w_full()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(move || theme().muted.opacity(0.45))
                                .child(
                                    text(move || {
                                        live_state.with(|s| {
                                            s.detected_typst.as_ref().map_or_else(
                                                || "Resolved: built-in in-process Typst 0.15.1".to_owned(),
                                                |t| {
                                                    format!(
                                                        "Resolved ({:?}): {}",
                                                        t.source,
                                                        t.path.display()
                                                    )
                                                },
                                            )
                                        })
                                    })
                                    .text_size(px(11.0))
                                    .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
        // Card 2: Tinymist Path
        .child(
            surface_card()
                .child(card_group_header(
                    "System Tinymist Binary Path (Background Runner)",
                    pill_badge(move || {
                        live_state.with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
                            (Some(_), Some(pid)) => format!("Running (PID {pid})"),
                            (Some(t), None) => t
                                .version
                                .clone()
                                .unwrap_or_else(|| "Detected".to_owned()),
                            (None, _) => "Not Detected".to_owned(),
                        })
                    }),
                ))
                .child(
                    view()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(14.0))
                        .child(
                            text("Leave blank to auto-detect `tinymist` on system PATH, or paste the full path so Ecclesia runs it in the background:")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(search_input(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\tinymist\tinymist.exe",
                            tinymist_path_input,
                            move |_| on_save_and_apply(),
                        ))
                        .child(
                            view()
                                .w_full()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(move || theme().muted.opacity(0.45))
                                .child(
                                    text(move || {
                                        live_state.with(|s| {
                                            s.detected_tinymist.as_ref().map_or_else(
                                                || "Resolved: none".to_owned(),
                                                |t| {
                                                    format!(
                                                        "Resolved ({:?}): {}",
                                                        t.source,
                                                        t.path.display()
                                                    )
                                                },
                                            )
                                        })
                                    })
                                    .text_size(px(11.0))
                                    .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
}

/// Clamps fallback modal `(width, height)` dimensions to the supported resizable bounds.
#[must_use]
pub(crate) fn clamp_settings_modal_size(width: f32, height: f32) -> (f32, f32) {
    (
        width.clamp(SETTINGS_FALLBACK_MIN_WIDTH, SETTINGS_FALLBACK_MAX_WIDTH),
        height.clamp(SETTINGS_FALLBACK_MIN_HEIGHT, SETTINGS_FALLBACK_MAX_HEIGHT),
    )
}

/// Renders the responsive Settings body (`flex_1`, `w_full`, `h_full`) shared by both the
/// standalone movable OS Settings window and the resizable centered fallback modal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_window_body_view(
    state: SettingsModalState,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_app_icon: impl Fn(AppIconStyle) + Copy + 'static,
    on_select_rail_pack: impl Fn(RailIconPack) + Copy + 'static,
    on_select_chrome_icon_style: impl Fn(ChromeIconStyle) + Copy + 'static,
    on_toggle_sync_icons_with_theme: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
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
    on_reset_all_defaults: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let active_cat = state.active_category;
    let search_query = state.search_query;

    let show_section = move |section: SettingsCategory| -> bool {
        let cat = active_cat.get();
        search_query.with(|q| SettingsCategory::matches_filter(cat, section, q))
    };

    view()
        .test_id("settings-modal")
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .bg(move || theme().background)
        .flex_col()
        .overflow_hidden()
        // 1. Flagship VS Code-inspired Settings Header Bar
        .child(
            view()
                .h(px(56.0))
                .flex_shrink(0.0)
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .px(px(16.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .w(px(30.0))
                        .h(px(30.0))
                        .flex_shrink(0.0)
                        .rounded(px(8.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().primary.opacity(0.14))
                        .items_center()
                        .justify_center()
                        .child(icon_view_tinted(Icon::Settings, 15.0, move || {
                            theme().primary
                        })),
                )
                .child(
                    view()
                        .flex_col()
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                        .gap(px(1.0))
                        .child(
                            text("Settings")
                                .text_size(px(14.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || {
                                let q = search_query.get();
                                let trimmed = q.trim();
                                if !trimmed.is_empty() {
                                    format!("Settings > Search: \"{trimmed}\"")
                                } else {
                                    format!("Settings > {}", active_cat.get().label())
                                }
                            })
                            .text_size(px(11.0))
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(view().flex_1())
                .child(
                    view()
                        .w(px(300.0))
                        .flex_shrink(0.0)
                        .child(search_input_with_clear(
                            "Search settings...",
                            search_query,
                            |_| {},
                        )),
                )
                .child(view().flex_shrink(0.0).child(close_action_button(
                    "Close",
                    "Close Settings (Esc)",
                    on_close,
                ))),
        )
        // 2. Main Split Body: Left Category Navigation Sidebar + Right Scrollable Settings Canvas
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                // Left Category Navigation Sidebar (VS Code Settings TOC + NSH gallery left accent bar)
                .child(
                    view()
                        .w(px(SETTINGS_NAV_WIDTH))
                        .flex_shrink(0.0)
                        .flex_col()
                        .bg(move || theme().sidebar)
                        .border_r_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_col()
                                .flex_1()
                                .gap(px(3.0))
                                .p(px(10.0))
                                .child(
                                    text("CATEGORIES")
                                        .px(px(10.0))
                                        .pt(px(2.0))
                                        .pb(px(6.0))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .children(SettingsCategory::ALL.into_iter().map(|cat| {
                                    let is_active = move || {
                                        search_query.with(|q| q.trim().is_empty())
                                            && active_cat.get() == cat
                                    };
                                    button()
                                        .accessibility_label(format!(
                                            "Settings Category: {}",
                                            cat.label()
                                        ))
                                        .cursor(Cursor::Pointer)
                                        .selected(is_active)
                                        .on_press(move || {
                                            active_cat.set(cat);
                                            if !search_query.with_untracked(String::is_empty) {
                                                search_query.set(String::new());
                                            }
                                        })
                                        .w_full()
                                        .h(px(36.0))
                                        .px(px(8.0))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .items_center()
                                        .gap(px(9.0))
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent.opacity(0.65)))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(left_accent_bar(is_active, 18.0))
                                        .child(icon_view_tinted(cat.icon(), 15.0, move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }))
                                        .child(
                                            text(cat.label())
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .style_when(is_active, |s| {
                                                    s.font_weight(FontWeight::SEMIBOLD)
                                                })
                                                .text_color(move || {
                                                    if is_active() {
                                                        theme().foreground
                                                    } else {
                                                        theme().sidebar_foreground
                                                    }
                                                }),
                                        )
                                })),
                        )
                        .child(
                            view()
                                .px(px(14.0))
                                .py(px(10.0))
                                .border_t_1()
                                .border_color(move || theme().border.opacity(0.75))
                                .child(
                                    text("Preferences save automatically")
                                        .text_size(px(10.5))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                // Right Scrollable Settings Canvas (centered readable measure)
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .bg(move || theme().background)
                        .child(
                            view()
                                .w_full()
                                .items_center()
                                .px(px(24.0))
                                .py(px(22.0))
                                .child(
                                    view()
                                        .w_full()
                                        .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
                                        .flex_col()
                                        .gap(px(24.0))
                                        .child(when(
                                            move || show_section(SettingsCategory::Appearance),
                                            move || {
                                                appearance_section(
                                                    state,
                                                    on_select_family,
                                                    on_set_dark_mode,
                                                    on_select_app_icon,
                                                    on_select_rail_pack,
                                                    on_select_chrome_icon_style,
                                                    on_toggle_sync_icons_with_theme,
                                                    on_select_preview_bg,
                                                    on_decrease_icon_size,
                                                    on_reset_icon_size,
                                                    on_increase_icon_size,
                                                    on_set_icon_size,
                                                    on_set_start_page_icon_size,
                                                    on_set_start_page_font_size,
                                                )
                                            },
                                        ))
                                        .child(when(
                                            move || show_section(SettingsCategory::Editor),
                                            move || {
                                                editor_section(
                                                    state.editor,
                                                    on_set_font_family,
                                                    on_set_font_size,
                                                    on_set_input_profile,
                                                    on_editor_change,
                                                )
                                            },
                                        ))
                                        .child(when(
                                            move || show_section(SettingsCategory::TypstPreview),
                                            move || {
                                                typst_experience_section(
                                                    state.experience,
                                                    state.editor,
                                                    on_experience_change,
                                                    on_editor_change,
                                                )
                                            },
                                        ))
                                        .child(when(
                                            move || show_section(SettingsCategory::StartupPrivacy),
                                            move || {
                                                startup_privacy_section(
                                                    state.experience,
                                                    state.editor,
                                                    on_experience_change,
                                                    on_set_scratch_home,
                                                    on_browse_scratch_home,
                                                    on_reset_scratch_home,
                                                    on_open_scratch_home,
                                                    on_toggle_privacy_shield,
                                                    on_toggle_offline,
                                                    on_toggle_trust,
                                                )
                                            },
                                        ))
                                        .child(when(
                                            move || show_section(SettingsCategory::Toolchain),
                                            move || {
                                                toolchain_section(
                                                    state.typst_path_input,
                                                    state.tinymist_path_input,
                                                    state.live_state,
                                                    on_save_and_apply,
                                                )
                                            },
                                        ))
                                        .child(when(
                                            move || {
                                                !show_section(SettingsCategory::Appearance)
                                                    && !show_section(SettingsCategory::Editor)
                                                    && !show_section(SettingsCategory::TypstPreview)
                                                    && !show_section(SettingsCategory::StartupPrivacy)
                                                    && !show_section(SettingsCategory::Toolchain)
                                            },
                                            move || {
                                                surface_card()
                                                    .p(px(28.0))
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(
                                                        view()
                                                            .w(px(40.0))
                                                            .h(px(40.0))
                                                            .rounded(px(10.0))
                                                            .border_curve(BorderCurve::Continuous)
                                                            .bg(move || theme().muted)
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon_view_tinted(
                                                                Icon::Search,
                                                                18.0,
                                                                move || theme().muted_foreground,
                                                            )),
                                                    )
                                                    .child(
                                                        text("No settings match your search query.")
                                                            .text_size(px(13.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    )
                                                    .child(
                                                        text("Try searching by feature name such as theme, font, smooth scroll, privacy, or tinymist.")
                                                            .text_size(px(11.5))
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    )
                                                    .child(action_button(
                                                        "Clear Search",
                                                        ButtonVariant::Secondary,
                                                        move || search_query.set(String::new()),
                                                    ))
                                            },
                                        )),
                                ),
                        ),
                ),
        )
        // 3. Footer Actions Bar
        .child(
            view()
                .h(px(50.0))
                .flex_shrink(0.0)
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(16.0))
                .bg(move || theme().sidebar)
                .border_t_1()
                .border_color(move || theme().border)
                .child(action_button(
                    "Auto-Detect from PATH",
                    ButtonVariant::Secondary,
                    on_auto_detect,
                ))
                .child(action_button(
                    "Reset All Defaults",
                    ButtonVariant::Ghost,
                    on_reset_all_defaults,
                ))
                .child(view().flex_1())
                .child(action_button(
                    "Save & Apply",
                    ButtonVariant::Primary,
                    on_save_and_apply,
                )),
        )
}

/// Renders the centered, interactive drag-resizable Settings fallback modal when multi-window
/// hosting is unavailable (such as headless `nsh-testing` runs).
pub(crate) fn settings_modal_fallback_view(
    modal_size: Signal<(f32, f32)>,
    mini_animate_enabled: bool,
    body: impl IntoElement,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let modal_mode = MotionMode::resolve(mini_animate_enabled, false, reduce_motion());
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
    fn settings_category_filter_matches_categories_and_search_queries() {
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Appearance,
            ""
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Editor,
            ""
        ));
        assert!(!SettingsCategory::matches_filter(
            SettingsCategory::Editor,
            SettingsCategory::Appearance,
            ""
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::Editor,
            SettingsCategory::Appearance,
            "dracula"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Editor,
            "font size"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Toolchain,
            "tinymist"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::Editor,
            SettingsCategory::Appearance,
            "taskbar"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::Editor,
            SettingsCategory::Appearance,
            "duotone"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::StartupPrivacy,
            "screenshot"
        ));
        assert!(SettingsCategory::matches_filter(
            SettingsCategory::Appearance,
            SettingsCategory::StartupPrivacy,
            "privacy shield"
        ));
        assert!(!SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Toolchain,
            "nonexistent-xyz-setting"
        ));
    }

    #[test]
    fn fallback_modal_size_clamps_within_supported_bounds() {
        assert_eq!(
            clamp_settings_modal_size(
                SETTINGS_FALLBACK_DEFAULT_SIZE.0,
                SETTINGS_FALLBACK_DEFAULT_SIZE.1
            ),
            (940.0, 660.0)
        );
        assert_eq!(clamp_settings_modal_size(300.0, 200.0), (620.0, 420.0));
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
