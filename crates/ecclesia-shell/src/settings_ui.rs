//! Persistent User Settings modal with categorized sidebar navigation, live search filtering,
//! Light/Dark appearance selector, theme presets, Typst preview background swatches, editor font
//! and writing controls, Typst Experience & Smooth Scrolling toggles, startup/privacy controls,
//! and system `typst`/`tinymist` toolchain paths.

use ecclesia_modal::InputProfile;
use ecclesia_typst::PreviewBackgroundTheme;
use ecclesia_ui::controls::{
    ButtonVariant, action_button, close_action_button, pill_badge, search_input,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::FAMILIES;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::mini_animate::{CursorMotionStyle, MotionMode, modal_enter_motion};
use crate::typst_preview::TypstLiveState;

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
                 preview background paper sepia charcoal espresso oled contrast icon toolbar size"
            }
            Self::Editor => {
                "editor font size pt wrap word line numbers whitespace spell check dictionary \
                 brackets pairs auto close git blame focus dim twilight keymap vim lazyvim vscode \
                 input profile markdown preview"
            }
            Self::TypstPreview => {
                "typst preview compile auto smooth scrolling scroll mini animate cursor trail \
                 comet glow math conceal tier list renumber hover periscope svg dark images \
                 shortcuts prose snippets"
            }
            Self::StartupPrivacy => {
                "startup session resume remember last workspace document tabs privacy network \
                 offline air-gapped trust restricted security"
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
    /// Render visible whitespace glyphs (`·` and `→`).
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
    /// Workspace Trust status (`ecclesia-security`).
    pub workspace_trusted: Signal<bool>,
}

/// Complete reactive state bundle passed into [`settings_modal_view`].
#[derive(Clone, Copy)]
pub(crate) struct SettingsModalState {
    pub active_category: Signal<SettingsCategory>,
    pub search_query: Signal<String>,
    pub family_idx: Signal<usize>,
    pub dark_mode: Signal<bool>,
    pub typst_path_input: Signal<String>,
    pub tinymist_path_input: Signal<String>,
    pub typst_icon_size_px: Signal<u16>,
    pub live_state: Signal<TypstLiveState>,
    pub experience: TypstExperienceSettings,
    pub editor: EditorPreferencesSettings,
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

/// Cycles the persisted math conceal tier (`"off"` -> `"basic"` -> `"medium"` -> `"complex"`).
fn next_math_conceal_mode(current: &str) -> &'static str {
    match current.trim().to_ascii_lowercase().as_str() {
        "off" => "basic",
        "basic" => "medium",
        "medium" => "complex",
        _ => "off",
    }
}

/// Renders a single labeled boolean toggle row inside a Settings section.
fn toggle_setting_row(
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .py(px(4.0))
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .child(
                    text(title)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(subtitle)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            button()
                .accessibility_label(title)
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    signal.update(|v| *v = !*v);
                    on_change();
                })
                .px(px(11.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || if signal.get() { "On" } else { "Off" })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if signal.get() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        )
}

/// Renders a labeled boolean toggle row whose state flip is delegated to a command callback.
fn command_toggle_row(
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_label: &'static str,
    off_label: &'static str,
    on_toggle: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .py(px(4.0))
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .child(
                    text(title)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(subtitle)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            button()
                .accessibility_label(title)
                .cursor(Cursor::Pointer)
                .on_press(on_toggle)
                .px(px(11.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || if signal.get() { on_label } else { off_label })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if signal.get() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        )
}

/// Renders the Appearance section: segmented Light/Dark selector, 9 theme families, default Typst
/// preview reading-theme swatches, and toolbar/sidebar/math icon sizing.
#[allow(clippy::too_many_arguments)]
fn appearance_section(
    state: SettingsModalState,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
) -> impl IntoElement {
    let family_idx = state.family_idx;
    let dark_mode = state.dark_mode;
    let typst_icon_size_px = state.typst_icon_size_px;
    let preview_bg_theme = state.editor.preview_bg_theme;

    view()
        .flex_col()
        .gap_3()
        .pb_3()
        .border_b_1()
        .border_color(move || theme().border)
        // Header + Segmented Light / Dark Selector
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Appearance & Theme Preset")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let fam = FAMILIES[family_idx.get() % FAMILIES.len()];
                    let mode = if dark_mode.get() { "Dark" } else { "Light" };
                    format!("{} · {}", fam.label, mode)
                }))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            button()
                                .accessibility_label("Light Mode")
                                .cursor(Cursor::Pointer)
                                .selected(move || !dark_mode.get())
                                .on_press(move || on_set_dark_mode(false))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || {
                                    if !dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().border
                                    }
                                })
                                .bg(move || {
                                    if !dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text("Light Mode")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if !dark_mode.get() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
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
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || {
                                    if dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().border
                                    }
                                })
                                .bg(move || {
                                    if dark_mode.get() {
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text("Dark Mode")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if dark_mode.get() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        // Theme Family Selector Chips
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .children(FAMILIES.iter().enumerate().map(|(idx, fam)| {
                    let is_selected = move || (family_idx.get() % FAMILIES.len()) == idx;
                    button()
                        .cursor(Cursor::Pointer)
                        .selected(is_selected)
                        .on_press(move || on_select_family(idx))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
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
                                theme().primary
                            } else {
                                theme().secondary
                            }
                        })
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(fam.label)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || {
                                    if is_selected() {
                                        theme().primary_foreground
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
                        "Dracula Palette: Background #282A36 · Foreground #F8F8F2 · Accent #BD93F9"
                    } else {
                        "Dracula Light Palette: Clean Light Surface · Accent #7C3AED"
                    }
                })
                .text_xs()
                .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "material",
            move || {
                text(move || {
                    if dark_mode.get() {
                        "Material Palette: Background #212121 · Foreground #EEFFFF · Accent #80CBC4"
                    } else {
                        "Material Light Palette: Background #FAFAFA · Foreground #263238 · Accent #00897B"
                    }
                })
                .text_xs()
                .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "tokyo-night",
            move || {
                text(move || {
                    if dark_mode.get() {
                        "Tokyo Night Palette: Background #1A1B26 · Foreground #C0CAF5 · Accent #7AA2F7"
                    } else {
                        "Tokyo Night Day Palette: Background #E1E2E7 · Foreground #343B58 · Accent #3760BF"
                    }
                })
                .text_xs()
                .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "catppuccin",
            move || {
                text(move || {
                    if dark_mode.get() {
                        "Catppuccin Mocha Palette: Background #1E1E2E · Foreground #CDD6F4 · Accent #CBA6F7"
                    } else {
                        "Catppuccin Latte Palette: Background #EFF1F5 · Foreground #4C4F69 · Accent #8839EF"
                    }
                })
                .text_xs()
                .text_color(move || theme().muted_foreground)
            },
        ))
        // Default Typst Preview Background Reading Theme Swatches
        .child(
            view()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text("Typst Preview Paper & Reading Theme")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            preview_bg_theme.get().label().to_owned()
                        })),
                )
                .child(
                    text("Choose the default paper background tint for live Typst document previews:")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child({
                    let mut swatches = view().flex_row().flex_wrap().items_center().gap_1();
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
                                .px(px(7.0))
                                .py(px(4.0))
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .rounded(px(6.0))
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
                                        theme().background
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    view()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .rounded(px(3.0))
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(paper)
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            text("A")
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(ink),
                                        ),
                                )
                                .child(
                                    text(choice.label())
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().popover_foreground),
                                ),
                        );
                    }
                    swatches
                }),
        )
        // Toolbar, Sidebar & Math Icons Size
        .child(
            view()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text("Toolbar, Sidebar & Math Icons Size")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || format!("{}px", typst_icon_size_px.get()))),
                )
                .child(
                    text("Resize icons across the app toolbar, left rail, Typst preview bar, and math symbol palette (12px–36px):")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child({
                    let mut presets = view().flex_row().flex_wrap().items_center().gap_1();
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
                                .px(px(8.0))
                                .py(px(4.0))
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
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text(label)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_sel() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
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
        .gap_2()
        .pb_3()
        .border_b_1()
        .border_color(move || theme().border)
        // Header + Active Font Family & Size Badge
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Editor & Writing")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    font_family_sig.with(|fam| {
                        let name = if fam.trim().is_empty() {
                            "Maple Mono NF"
                        } else {
                            fam.trim()
                        };
                        format!("{name} · {:.1}pt", font_sig.get())
                    })
                })),
        )
        // Editor Font Family Selector (Preserves native Regular / Bold / Italic / BoldItalic)
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(
                    text("Editor Font Family (automatically uses the family's true Italic & Bold faces):")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child({
                    let mut row = view().flex_row().flex_wrap().items_center().gap_1();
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
                                .accessibility_label(format!("Set Editor Font Family to {fam}"))
                                .cursor(Cursor::Pointer)
                                .selected(is_sel)
                                .on_press(move || on_set_font_family(fam.to_owned()))
                                .px(px(8.0))
                                .py(px(4.0))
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
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text(fam)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_sel() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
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
        // Editor Font Size Presets + Step Controls
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(
                    text("Editor Font Size (9pt–28pt, or use Ctrl + Mouse Wheel over the editor):")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child({
                    let mut row = view().flex_row().flex_wrap().items_center().gap_1();
                    for (pt, label) in [
                        (11.0_f32, "11pt Compact"),
                        (13.0_f32, "13pt Default"),
                        (15.0_f32, "15pt Comfortable"),
                        (18.0_f32, "18pt Large"),
                    ] {
                        let is_sel = move || (font_sig.get() - pt).abs() < 0.25;
                        row = row.child(
                            button()
                                .accessibility_label(format!("Set Editor Font Size to {label}"))
                                .cursor(Cursor::Pointer)
                                .selected(is_sel)
                                .on_press(move || on_set_font_size(pt))
                                .px(px(8.0))
                                .py(px(4.0))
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
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text(label)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_sel() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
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
        // Input Profile / Keymap Mode
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .py(px(3.0))
                .child(
                    view()
                        .flex_col()
                        .min_w(px(0.0))
                        .flex_1()
                        .child(
                            text("Keyboard Editing Profile")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text("Switch between standard VS Code shortcuts, Vim/LazyVim modal editing, or Hybrid mode")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child({
                    let mut seg = view().flex_row().items_center().gap_1();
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
                                .px(px(8.0))
                                .py(px(4.0))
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
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text(label)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_sel() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        }),
                                ),
                        );
                    }
                    seg
                }),
        )
        // Core Editor Boolean Toggles
        .child(toggle_setting_row(
            "Word Wrap (Alt+Z)",
            "Soft-wrap long paragraphs and code lines at the editor viewport width",
            ed.word_wrap,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Show Line Numbers",
            "Display line numbers in the left editor gutter",
            ed.show_line_numbers,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Render Whitespace Characters",
            "Show subtle dot and arrow glyphs for spaces and tabs",
            ed.show_whitespaces,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Offline Spell Check (F7)",
            "Highlight spelling suggestions in prose and comments completely offline",
            ed.spell_check_enabled,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Auto-Close Brackets & Quotes",
            "Automatically insert closing (), [], {}, \"\", and $ pairs while typing",
            ed.auto_pairs_enabled,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Inline Git Blame",
            "Show commit author and summary hints for the current line in Git repositories",
            ed.git_blame_enabled,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Focus Dimming (Twilight Mode)",
            "Gently dim surrounding paragraphs to keep visual focus on the active block",
            ed.focus_dim_enabled,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Markdown Auto-Preview",
            "Automatically open side-by-side live Markdown preview when opening .md files",
            ed.markdown_auto_preview,
            on_editor_change,
        ))
}

/// Renders the Startup, Session Resume & Privacy section.
fn startup_privacy_section(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    on_experience_change: impl Fn() + Copy + 'static,
    on_toggle_offline: impl Fn() + Copy + 'static,
    on_toggle_trust: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .pb_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Startup, Session Resume & Privacy")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    if exp.remember_last_session.get() {
                        "Resume On".to_owned()
                    } else {
                        "Fresh Start".to_owned()
                    }
                })),
        )
        .child(toggle_setting_row(
            "Remember Last Workspace & Document",
            "Restore your last workspace, open tabs, preview layout, sidebar, and cursor state from before closing",
            exp.remember_last_session,
            on_experience_change,
        ))
        .child(
            text(move || exp.session_summary.get())
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(command_toggle_row(
            "Air-Gapped Offline Mode",
            "Block all outbound network calls across LSP, packages, and remote tools",
            ed.offline_mode,
            "Offline",
            "Local-First",
            on_toggle_offline,
        ))
        .child(command_toggle_row(
            "Workspace Trust",
            "Allow workspace-scoped tools, formatters, and project snippets in the current folder",
            ed.workspace_trusted,
            "Trusted",
            "Restricted",
            on_toggle_trust,
        ))
}

/// Renders the Typst Experience & Smooth Scrolling live toggles section.
fn typst_experience_section(
    exp: TypstExperienceSettings,
    ed: EditorPreferencesSettings,
    on_change: impl Fn() + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .pb_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Typst Experience & Smooth Scrolling")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            let next = exp
                                .math_conceal_mode
                                .with_untracked(|m| next_math_conceal_mode(m));
                            exp.math_conceal_mode.set(next.to_owned());
                            exp.math_conceal_enabled.set(next != "off");
                            on_change();
                        })
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().secondary)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || {
                                exp.math_conceal_mode
                                    .with(|m| format!("Conceal Tier: {}", m.to_ascii_uppercase()))
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
        .child(toggle_setting_row(
            "Auto-Compile Typst on Type",
            "Continuously update the live Typst preview in-process as you edit",
            ed.typst_auto_compile,
            on_editor_change,
        ))
        .child(toggle_setting_row(
            "Smooth Scrolling",
            "Interpolate wheel and sync scrolling across editor and preview panes",
            exp.smooth_scrolling,
            on_change,
        ))
        .child(toggle_setting_row(
            "Mini Animate (Smooth Cursor, Panels & Modals)",
            "GPU-composited cursor trail while typing/jumping plus smooth panel resize & modal open",
            exp.mini_animate_enabled,
            on_change,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .child(
                    text("Cursor Trail Style (mini.animate)")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .accessibility_label("Cycle Mini Animate Cursor Trail Style")
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            exp.mini_animate_cursor_style.update(|s| *s = s.next());
                            on_change();
                        })
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().secondary)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || {
                                format!("Cursor: {}", exp.mini_animate_cursor_style.get().label())
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
        .child(toggle_setting_row(
            "Inline Math Concealing",
            "Render Typst $...$ symbols, scripts, and accents inline (reveals on caret line)",
            exp.math_conceal_enabled,
            on_change,
        ))
        .child(toggle_setting_row(
            "Smart Lists & Auto-Renumbering",
            "Continue bullets/enums on Enter and keep numeric Typst lists sequentially numbered",
            exp.auto_renumber_lists,
            on_change,
        ))
        .child(toggle_setting_row(
            "Hover Periscope SVG",
            "Show rendered Tinymist Hover Periscope SVG snapshots in hover tooltips",
            exp.hover_periscope,
            on_change,
        ))
        .child(toggle_setting_row(
            "Image-Preserving Dark Mode",
            "Keep raster photos and figures uninverted while darkening Typst preview pages",
            exp.preserve_images_in_dark,
            on_change,
        ))
        .child(toggle_setting_row(
            "Opt-in Typst Prose Shortcuts (Ctrl+B / Ctrl+I / Ctrl+U)",
            "Writer-mode formatting shortcuts in .typ/.md (Alt+Shift+B/I/U always active)",
            exp.prose_shortcuts,
            on_change,
        ))
        .child(toggle_setting_row(
            "Auto-Expand Math Snippets",
            "Automatically expand Typst math abbreviations while typing inside $...$",
            exp.auto_expand_math_snippets,
            on_change,
        ))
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
        .gap_3()
        // Typst Path Section
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text("System Typst Binary Path")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || {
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
                        })),
                )
                .child(
                    text("Leave blank to use Ecclesia's built-in Typst 0.15.1 engine & auto-detect system PATH, or paste the full path to `typst.exe` / `typst`:")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(search_input(
                    r"Auto-detect PATH, or paste e.g. C:\Program Files\typst\typst.exe",
                    typst_path_input,
                    move |_| on_save_and_apply(),
                ))
                .child(
                    text(move || {
                        live_state.with(|s| {
                            s.detected_typst.as_ref().map_or_else(
                                || "Resolved: built-in in-process Typst 0.15.1".to_owned(),
                                |t| format!("Resolved ({:?}): {}", t.source, t.path.display()),
                            )
                        })
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                ),
        )
        // Tinymist Path Section
        .child(
            view()
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text("System Tinymist Binary Path (Background Runner)")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            live_state.with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
                                (Some(_), Some(pid)) => format!("Running (PID {pid})"),
                                (Some(t), None) => t
                                    .version
                                    .clone()
                                    .unwrap_or_else(|| "Detected".to_owned()),
                                (None, _) => "Not Detected".to_owned(),
                            })
                        })),
                )
                .child(
                    text("Leave blank to auto-detect `tinymist` on system PATH, or paste the full path so Ecclesia runs it in the background:")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(search_input(
                    r"Auto-detect PATH, or paste e.g. C:\Program Files\tinymist\tinymist.exe",
                    tinymist_path_input,
                    move |_| on_save_and_apply(),
                ))
                .child(
                    text(move || {
                        live_state.with(|s| {
                            s.detected_tinymist.as_ref().map_or_else(
                                || "Resolved: none".to_owned(),
                                |t| format!("Resolved ({:?}): {}", t.source, t.path.display()),
                            )
                        })
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                ),
        )
}

/// Renders the full categorized & searchable User Settings modal with dimmed click-outside
/// backdrop, left navigation sidebar, live search bar, and global + workspace persistence.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_modal_view(
    state: SettingsModalState,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_set_dark_mode: impl Fn(bool) + Copy + 'static,
    on_select_preview_bg: impl Fn(PreviewBackgroundTheme) + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_set_font_family: impl Fn(String) + Copy + 'static,
    on_set_font_size: impl Fn(f32) + Copy + 'static,
    on_set_input_profile: impl Fn(InputProfile) + Copy + 'static,
    on_editor_change: impl Fn() + Copy + 'static,
    on_experience_change: impl Fn() + Copy + 'static,
    on_toggle_offline: impl Fn() + Copy + 'static,
    on_toggle_trust: impl Fn() + Copy + 'static,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
    on_reset_all_defaults: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let modal_mode = MotionMode::resolve(
        state.experience.mini_animate_enabled.get_untracked(),
        false,
        reduce_motion(),
    );
    let modal_motion = modal_enter_motion(modal_mode);
    let active_cat = state.active_category;
    let search_query = state.search_query;

    let show_section = move |section: SettingsCategory| -> bool {
        let cat = active_cat.get();
        search_query.with(|q| SettingsCategory::matches_filter(cat, section, q))
    };

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .items_center()
        .justify_center()
        // Full-bleed backdrop dismiss target
        .child(
            button()
                .accessibility_label("Dismiss Settings")
                .on_press(on_close)
                .absolute()
                .inset_0(),
        )
        // Centered Settings Card
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("settings-modal")
                .w(px(780.0))
                .h(px(620.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .overflow_hidden()
                // 1. Header Bar
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Settings, 16.0))
                        .child(
                            text("Settings — Appearance, Typst & Tinymist")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground)
                                .min_w(px(0.0))
                                .flex_shrink(1.0),
                        )
                        .child(view().flex_1())
                        .child(view().w(px(230.0)).child(search_input(
                            "Search settings...",
                            search_query,
                            |_| {},
                        )))
                        .child(view().flex_shrink(0.0).child(close_action_button(
                            "Close",
                            "Close Settings (Esc)",
                            on_close,
                        ))),
                )
                // 2. Main Split Body: Left Category Sidebar + Right Scrollable Settings List
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_hidden()
                        // Left Category Navigation Sidebar
                        .child(
                            view()
                                .w(px(176.0))
                                .flex_shrink(0.0)
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .bg(move || theme().sidebar)
                                .border_r_1()
                                .border_color(move || theme().border)
                                .children(SettingsCategory::ALL.into_iter().map(|cat| {
                                    let is_active = move || active_cat.get() == cat;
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
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(6.0))
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .bg(move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().sidebar
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(icon_view(cat.icon(), 14.0))
                                        .child(
                                            text(cat.label())
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_active() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().sidebar_foreground
                                                    }
                                                }),
                                        )
                                })),
                        )
                        // Right Scrollable Settings Body
                        .child(
                            scroll().smooth_wheel(true).flex_1().min_h(px(0.0)).child(
                                view()
                                    .flex_col()
                                    .gap_3()
                                    .p_4()
                                    .pr(px(18.0))
                                    .child(when(
                                        move || show_section(SettingsCategory::Appearance),
                                        move || {
                                            appearance_section(
                                                state,
                                                on_select_family,
                                                on_set_dark_mode,
                                                on_select_preview_bg,
                                                on_decrease_icon_size,
                                                on_reset_icon_size,
                                                on_increase_icon_size,
                                                on_set_icon_size,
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
                                            view().py_4().items_center().child(
                                                text("No settings match your search query.")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                        },
                                    )),
                            ),
                        ),
                )
                // 3. Footer Actions Bar
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(move || theme().sidebar)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(action_button(
                            "Auto-Detect from PATH",
                            ButtonVariant::Ghost,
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
        assert!(!SettingsCategory::matches_filter(
            SettingsCategory::All,
            SettingsCategory::Toolchain,
            "nonexistent-xyz-setting"
        ));
    }
}
