#![forbid(unsafe_code)]
//! Flagship Unified Start Page / Home Dashboard.
//!
//! Renders a responsive, zero-clipping desktop IDE Home experience with:
//! - Modern Hero Header card with crisp app icon, live workspace/tab telemetry pills, and primary CTAs
//! - Balanced 2-column workbench grid: `START & QUICK ACTIONS` on the left, `ECCLESIA WORKSPACES`
//!   and `JUMP BACK IN` open-tab quick resume on the right
//! - Bottom 3-column bento row highlighting core built-in Rust engines (`BATTERIES INCLUDED IN CORE`)

use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::controls::{
    ButtonVariant, action_button, action_button_with_tooltip, bar_tooltip, keycap, pill_badge,
    surface_card,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_sized, icon_view_tinted};
use nsh_base::{button, theme};
use nsh_core::EllipsizeMode;
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::workbench::{TabId, WorkbenchState, WorkspaceId};
use crate::workspace_dropdown::workspace_icon_view;

/// Maximum readable width of the centered Start Page content column in logical points.
const START_PAGE_MAX_WIDTH: f32 = 1160.0;

/// Maximum number of open tabs displayed in the `JUMP BACK IN` quick-resume list.
const MAX_RESUME_TABS: usize = 6;

/// Snapshot of an open tab formatted for the `JUMP BACK IN` quick-resume list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResumeTabEntry {
    id: TabId,
    workspace_id: WorkspaceId,
    workspace_name: String,
    title: String,
    language: String,
    dirty: bool,
    is_active: bool,
}

/// Collects up to `limit` open tabs ordered with active-workspace tabs first (prioritizing the
/// active tab itself so it is never hidden by the cap), followed by tabs from other workspaces.
#[must_use]
fn collect_resume_tabs(state: &WorkbenchState, limit: usize) -> Vec<ResumeTabEntry> {
    if limit == 0 || state.tabs.is_empty() {
        return Vec::new();
    }

    let active_ws = state.active_workspace;
    let active_tab_id = state.active_tab().map(|tab| tab.id);

    let workspace_name_for = |ws_id: WorkspaceId| -> String {
        state
            .workspaces
            .iter()
            .find(|ws| ws.id == ws_id)
            .map(|ws| ws.name.trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("Workspace")
            .to_owned()
    };

    let active_tab_first = state
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == active_ws && active_tab_id == Some(tab.id));
    let other_active_ws_tabs = state
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == active_ws && active_tab_id != Some(tab.id));
    let other_ws_tabs = state
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id != active_ws);

    active_tab_first
        .chain(other_active_ws_tabs)
        .chain(other_ws_tabs)
        .take(limit)
        .map(|tab| {
            let title = if tab.title.trim().is_empty() {
                "Untitled".to_owned()
            } else {
                tab.title.clone()
            };
            let language = if tab.language.trim().is_empty() {
                "plain".to_owned()
            } else {
                tab.language.clone()
            };
            ResumeTabEntry {
                id: tab.id,
                workspace_id: tab.workspace_id,
                workspace_name: workspace_name_for(tab.workspace_id),
                title,
                language,
                dirty: tab.dirty,
                is_active: active_tab_id == Some(tab.id),
            }
        })
        .collect()
}

/// Formats clean singular/plural workspace metadata (`"1 tab | Single"`, `"3 tabs | Tile Vertical"`).
#[must_use]
fn format_workspace_meta(tab_count: usize, layout_label: &str) -> String {
    if tab_count == 1 {
        format!("1 tab | {layout_label}")
    } else {
        format!("{tab_count} tabs | {layout_label}")
    }
}

/// Renders the flagship Unified Start Page / Home Dashboard when the Home tab is active.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_page_view(
    wb: Signal<WorkbenchState>,
    app_icon_style: Signal<AppIconStyle>,
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
    on_switch_ws: impl Fn(WorkspaceId) + Copy + 'static,
    on_activate_tab: impl Fn(WorkspaceId, TabId) + Copy + 'static,
    on_command: impl Fn(CommandId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    scroll()
        .smooth_wheel(true)
        .test_id("start-page-root")
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .bg(move || theme().background)
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .items_center()
                .px(px(28.0))
                .py(px(24.0))
                .child(
                    view()
                        .w_full()
                        .max_w(px(START_PAGE_MAX_WIDTH))
                        .min_w(px(0.0))
                        .flex_col()
                        .gap(px(20.0))
                        // 1. Flagship Modern Hero Header Card
                        .child(hero_header_card(
                            wb,
                            app_icon_style,
                            on_command,
                            on_close_home,
                        ))
                        // 2. Balanced 2-Column Main Workbench Grid
                        .child(
                            view()
                                .w_full()
                                .min_w(px(0.0))
                                .flex_row()
                                .flex_wrap()
                                .items_start()
                                .gap(px(18.0))
                                .child(view().flex_1().min_w(px(280.0)).flex_col().child(
                                    quick_actions_card(
                                        icon_size_px,
                                        font_size_px,
                                        on_command,
                                        on_close_home,
                                    ),
                                ))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(280.0))
                                        .flex_col()
                                        .gap(px(16.0))
                                        .child(workspaces_card(
                                            wb,
                                            icon_size_px,
                                            font_size_px,
                                            on_switch_ws,
                                            on_command,
                                            on_close_home,
                                        ))
                                        .child(open_tabs_card(
                                            wb,
                                            icon_size_px,
                                            font_size_px,
                                            on_activate_tab,
                                            on_close_home,
                                        )),
                                ),
                        )
                        // 3. Bottom 3-Column Bento Capability Row
                        .child(capabilities_bento_section(icon_size_px, font_size_px)),
                ),
        )
}

/// Renders the elevated Hero Header card with app icon, edition pill, live metrics, and CTAs.
fn hero_header_card(
    wb: Signal<WorkbenchState>,
    app_icon_style: Signal<AppIconStyle>,
    on_command: impl Fn(CommandId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    surface_card()
        .test_id("start-page-hero")
        .rounded(px(14.0))
        .shadow_sm()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p(px(22.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(18.0))
                // Left cluster: 56x56 icon + identity stack + live stat pills
                .child(
                    view()
                        .flex_1()
                        .min_w(px(260.0))
                        .flex_row()
                        .items_center()
                        .gap(px(16.0))
                        .child(
                            view()
                                .w(px(56.0))
                                .h(px(56.0))
                                .flex_shrink(0.0)
                                .rounded(px(13.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().sidebar)
                                .border_1()
                                .border_color(move || theme().border)
                                .shadow_md()
                                .overflow_hidden()
                                .items_center()
                                .justify_center()
                                .child(
                                    image(move || app_icon_style.get().data_uri())
                                        .w(px(56.0))
                                        .h(px(56.0))
                                        .object_fit(ResizeMode::Contain),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            text("Ecclesia Editor")
                                                .text_size(px(22.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(accent_pill("Pure Rust")),
                                )
                                .child(
                                    text("Pure Rust | Native GPU Interface | Modal Editing + Typst & Tinymist Studio")
                                        .text_size(px(13.5))
                                        .line_height(px(19.0))
                                        .text_color(move || theme().muted_foreground)
                                        .min_w(px(0.0)),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pt(px(4.0))
                                        .child(hero_stat_pill(move || {
                                            let count = wb.with(|s| s.workspaces.len());
                                            if count == 1 {
                                                "1 Workspace".to_owned()
                                            } else {
                                                format!("{count} Workspaces")
                                            }
                                        }))
                                        .child(hero_stat_pill(move || {
                                            let count = wb.with(|s| s.tabs.len());
                                            if count == 1 {
                                                "1 Open Tab".to_owned()
                                            } else {
                                                format!("{count} Open Tabs")
                                            }
                                        }))
                                        .child(hero_stat_pill("Local-First")),
                                ),
                        ),
                )
                // Right CTA cluster
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink(0.0)
                        .child(action_button_with_tooltip(
                            "Cycle Theme",
                            "Cycle theme family (Ctrl+K T)",
                            ButtonVariant::Ghost,
                            move || on_command(CommandId::CycleThemeFamily),
                        ))
                        .child(action_button_with_tooltip(
                            "Settings",
                            "Open Settings (Ctrl+,)",
                            ButtonVariant::Secondary,
                            move || on_command(CommandId::ToggleSettingsModal),
                        ))
                        .child(action_button(
                            "Return to Editor",
                            ButtonVariant::Primary,
                            on_close_home,
                        )),
                ),
        )
}

/// Renders the left-column `START & QUICK ACTIONS` card with 6 interactive shortcut rows.
fn quick_actions_card(
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
    on_command: impl Fn(CommandId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    surface_card()
        .test_id("start-page-quick-actions")
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(42.0))
                .px(px(16.0))
                .py(px(10.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(icon_view(Icon::Zap, 16.0)),
                )
                .child(
                    text("START & QUICK ACTIONS")
                        .role(AccessibilityRole::Header)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.6))
                        .text_color(move || theme().foreground)
                        .number_of_lines(1_u32)
                        .text_overflow(EllipsizeMode::Tail)
                        .min_w(px(0.0))
                        .flex_1(),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink(0.0)
                        .child(
                            text("All Shortcuts")
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(keycap("F2")),
                ),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p(px(10.0))
                .flex_col()
                .gap(px(4.0))
                .child(quick_action_row(
                    Icon::FileText,
                    "Open File from Disk...",
                    "Load any source, Markdown, or Typst file",
                    "Ctrl+O",
                    icon_size_px,
                    font_size_px,
                    move || {
                        on_close_home();
                        on_command(CommandId::OpenFileFromDisk);
                    },
                ))
                .child(quick_action_row(
                    Icon::Folder,
                    "Open Folder in Sidebar...",
                    "Mount a project tree in Explorer",
                    "Ctrl+K O",
                    icon_size_px,
                    font_size_px,
                    move || {
                        on_close_home();
                        on_command(CommandId::OpenFolderFromDisk);
                    },
                ))
                .child(quick_action_row(
                    Icon::Plus,
                    "New Persistent Buffer Note",
                    "Instant SQLite-backed scratch buffer",
                    "Ctrl+N",
                    icon_size_px,
                    font_size_px,
                    move || {
                        on_close_home();
                        on_command(CommandId::NewBufferNote);
                    },
                ))
                .child(quick_action_row(
                    Icon::BookOpen,
                    "Open Typst Studio & Live Preview",
                    "Live compiled pages, symbols & export",
                    "Ctrl+Shift+X",
                    icon_size_px,
                    font_size_px,
                    move || {
                        on_close_home();
                        on_command(CommandId::RunChainTypstFocus);
                    },
                ))
                .child(quick_action_row(
                    Icon::Zap,
                    "Quick Commands (F2)",
                    "Search every editor & Typst command",
                    "Ctrl+Shift+P",
                    icon_size_px,
                    font_size_px,
                    move || on_command(CommandId::ToggleQuickCommands),
                ))
                .child(quick_action_row(
                    Icon::Settings,
                    "Appearance, Themes & Paths",
                    "Themes, fonts, icons & privacy shield",
                    "Ctrl+,",
                    icon_size_px,
                    font_size_px,
                    move || on_command(CommandId::ToggleSettingsModal),
                )),
        )
}

/// Renders a single quick-action row whose icon well, icon glyph, title, description, and shortcut
/// keycap scale smoothly from the user's Start Page icon & font size preferences.
fn quick_action_row(
    icon: Icon,
    title: &'static str,
    description: &'static str,
    shortcut: &'static str,
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_w(px(0.0))
        .overflow_hidden()
        .px(px(12.0))
        .py(move || px((f32::from(font_size_px.get()) * 0.62).clamp(8.5, 14.0)))
        .rounded(px(9.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .justify_start()
        .gap(px(13.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(move || px((f32::from(icon_size_px.get()) + 14.0).max(32.0)))
                .h(move || px((f32::from(icon_size_px.get()) + 14.0).max(32.0)))
                .flex_shrink(0.0)
                .rounded(px(9.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .items_center()
                .justify_center()
                .child(icon_view_sized(icon, move || f32::from(icon_size_px.get()))),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex_col()
                .gap(px(2.5))
                .child(
                    text(title)
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(move || px(f32::from(font_size_px.get())))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_left()
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(description)
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(move || {
                            px((f32::from(font_size_px.get()) * 0.82).clamp(11.0, 21.0))
                        })
                        .text_left()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_shrink(0.0)
                .px(px(8.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().muted.opacity(0.8))
                .border_1()
                .border_color(move || theme().border)
                .child(
                    text(shortcut)
                        .text_size(move || {
                            px((f32::from(font_size_px.get()) * 0.78).clamp(10.5, 19.0))
                        })
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

/// Renders the right-column `ECCLESIA WORKSPACES` speed-dial card.
fn workspaces_card(
    wb: Signal<WorkbenchState>,
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
    on_switch_ws: impl Fn(WorkspaceId) + Copy + 'static,
    on_command: impl Fn(CommandId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let new_ws_hovered = signal(false);
    surface_card()
        .test_id("start-page-workspaces")
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(42.0))
                .px(px(16.0))
                .py(px(10.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(icon_view(Icon::Layers, 16.0)),
                )
                .child(
                    text("ECCLESIA WORKSPACES")
                        .role(AccessibilityRole::Header)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.6))
                        .text_color(move || theme().foreground)
                        .number_of_lines(1_u32)
                        .text_overflow(EllipsizeMode::Tail)
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                )
                .child(count_pill(move || {
                    wb.with(|s| s.workspaces.len().to_string())
                }))
                .child(view().flex_1().min_w(px(4.0)))
                .child(
                    button()
                        .on_press(move || on_command(CommandId::NewWorkspace))
                        .on_mouse_enter(move |_: &MouseEvent| new_ws_hovered.set(true))
                        .on_mouse_leave(move |_: &MouseEvent| new_ws_hovered.set(false))
                        .accessibility_label("Create New Workspace")
                        .tooltip(bar_tooltip("Create a new isolated Workspace"))
                        .cursor(Cursor::Pointer)
                        .h(px(24.0))
                        .px(px(9.0))
                        .flex_shrink(0.0)
                        .flex_row()
                        .gap(px(5.0))
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Plus, 12.0, move || {
                            if new_ws_hovered.get() {
                                theme().accent_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }))
                        .child(
                            text("New Workspace")
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || {
                                    if new_ws_hovered.get() {
                                        theme().accent_foreground
                                    } else {
                                        theme().secondary_foreground
                                    }
                                }),
                        ),
                ),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p(px(10.0))
                .flex_col()
                .gap(px(4.0))
                .child(each(
                    move || wb.with(|s| s.workspaces.clone()),
                    |ws| ws.id,
                    move |ws_sig, _idx| {
                        let ws_id = ws_sig.get_untracked().id;
                        let is_active = move || wb.with(|s| s.active_workspace == ws_id);

                        let row_tid = format!("start-page-ws-row-{}", ws_id.0);
                        let title_tid = format!("start-page-ws-title-{}", ws_id.0);
                        button()
                            .test_id(row_tid.as_str())
                            .accessibility_label(move || {
                                Some(SharedString::from(ws_sig.get().name))
                            })
                            .selected(is_active)
                            .on_press(move || {
                                on_switch_ws(ws_id);
                                on_close_home();
                            })
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .px(px(10.0))
                            .py(px(8.5))
                            .rounded(px(8.0))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap(px(11.0))
                            .bg(move || {
                                if is_active() {
                                    theme().accent.opacity(0.55)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w(move || px((f32::from(icon_size_px.get()) + 14.0).max(34.0)))
                                    .h(move || px((f32::from(icon_size_px.get()) + 14.0).max(34.0)))
                                    .flex_shrink(0.0)
                                    .rounded(px(9.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || {
                                        if is_active() {
                                            theme().primary.opacity(0.14)
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .items_center()
                                    .justify_center()
                                    .child(dynamic(move || {
                                        let custom = ws_sig.with(|w| w.custom_icon.clone());
                                        let sz = f32::from(icon_size_px.get());
                                        workspace_icon_view(ws_id, custom, sz, move || {
                                            if is_active() {
                                                theme().primary
                                            } else {
                                                theme().foreground
                                            }
                                        })
                                    })),
                            )
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex_col()
                                    .gap(px(2.5))
                                    .child(
                                        text(move || ws_sig.get().name)
                                            .test_id(title_tid.as_str())
                                            .w_full()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(move || px(f32::from(font_size_px.get())))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_left()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || {
                                            let count = wb.with(|s| s.workspace_tab_count(ws_id));
                                            let layout = ws_sig.get().tile_layout.label();
                                            format_workspace_meta(count, layout)
                                        })
                                        .w_full()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(move || {
                                            px((f32::from(font_size_px.get()) * 0.80)
                                                .clamp(11.0, 20.0))
                                        })
                                        .tabular_nums()
                                        .text_left()
                                        .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_shrink(0.0)
                                    .items_center()
                                    .justify_center()
                                    .child(when(is_active, move || accent_pill("Active")))
                                    .child(when(
                                        move || !is_active() && ws_sig.get().hibernated,
                                        hibernated_pill,
                                    )),
                            )
                    },
                )),
        )
}

/// Renders the right-column `JUMP BACK IN` open-tabs quick-resume card.
fn open_tabs_card(
    wb: Signal<WorkbenchState>,
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
    on_activate_tab: impl Fn(WorkspaceId, TabId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    surface_card()
        .test_id("start-page-open-tabs")
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(42.0))
                .px(px(16.0))
                .py(px(10.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(icon_view(Icon::FileText, 16.0)),
                )
                .child(
                    text("JUMP BACK IN")
                        .role(AccessibilityRole::Header)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.6))
                        .text_color(move || theme().foreground)
                        .number_of_lines(1_u32)
                        .text_overflow(EllipsizeMode::Tail)
                        .min_w(px(0.0)),
                )
                .child(count_pill(move || wb.with(|s| s.tabs.len().to_string())))
                .child(view().flex_1()),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p(px(8.0))
                .flex_col()
                .gap(px(2.0))
                .child(when(
                    move || wb.with(|s| s.tabs.is_empty()),
                    move || {
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .px(px(12.0))
                            .py(px(18.0))
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .flex_shrink(0.0)
                                    .rounded(px(7.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .items_center()
                                    .justify_center()
                                    .child(icon_view(Icon::FileText, 15.0)),
                            )
                            .child(
                                text("No open tabs yet. Open a file or create a Buffer Note to begin.")
                                    .text_size(px(12.0))
                                    .text_color(move || theme().muted_foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                    },
                ))
                .child(when(
                    move || wb.with(|s| !s.tabs.is_empty()),
                    move || {
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .flex_col()
                            .gap(px(2.0))
                            .child(each(
                                move || wb.with(|s| collect_resume_tabs(s, MAX_RESUME_TABS)),
                                |entry| entry.id,
                                move |entry_sig, _idx| {
                                    let is_active = move || entry_sig.with(|e| e.is_active);
                                    let is_dirty = move || entry_sig.with(|e| e.dirty);

                                    button()
                                        .accessibility_label(move || {
                                            Some(SharedString::from(
                                                entry_sig.with(|e| e.title.clone()),
                                            ))
                                        })
                                        .selected(is_active)
                                        .on_press(move || {
                                            let (ws_id, tab_id) = entry_sig
                                                .with_untracked(|e| (e.workspace_id, e.id));
                                            on_activate_tab(ws_id, tab_id);
                                            on_close_home();
                                        })
                                        .cursor(Cursor::Pointer)
                                        .w_full()
                                        .min_w(px(0.0))
                                        .overflow_hidden()
                                        .px(px(10.0))
                                        .py(px(7.5))
                                        .rounded(px(7.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .items_center()
                                        .justify_start()
                                        .gap(px(8.0))
                                        .bg(move || {
                                            if is_active() {
                                                theme().accent.opacity(0.55)
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(
                                            view()
                                                .flex_shrink(0.0)
                                                .items_center()
                                                .justify_center()
                                                .child(icon_view_sized(Icon::FileText, move || {
                                                    (f32::from(icon_size_px.get()) * 0.84)
                                                        .clamp(14.0, 32.0)
                                                })),
                                        )
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .overflow_hidden()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    text(move || {
                                                        entry_sig.with(|e| e.title.clone())
                                                    })
                                                    .truncate()
                                                    .text_size(move || {
                                                        px((f32::from(font_size_px.get()) * 0.94)
                                                            .clamp(11.5, 24.0))
                                                    })
                                                    .text_left()
                                                    .style_when(is_active, |s| {
                                                        s.font_weight(FontWeight::SEMIBOLD)
                                                    })
                                                    .text_color(move || theme().foreground)
                                                    .min_w(px(0.0))
                                                    .flex_shrink(1.0),
                                                )
                                                .child(when(is_dirty, move || {
                                                    view()
                                                        .w(px(6.0))
                                                        .h(px(6.0))
                                                        .flex_shrink(0.0)
                                                        .rounded_full()
                                                        .bg(move || theme().primary)
                                                })),
                                        )
                                        .child(view().flex_shrink(0.0).child(pill_badge(move || {
                                            entry_sig.with(|e| e.language.clone())
                                        })))
                                        .child(
                                            view()
                                                .flex_shrink(0.0)
                                                .max_w(px(128.0))
                                                .overflow_hidden()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .border_curve(BorderCurve::Continuous)
                                                .bg(move || theme().sidebar)
                                                .border_1()
                                                .border_color(move || theme().border.opacity(0.75))
                                                .child(
                                                    text(move || {
                                                        entry_sig
                                                            .with(|e| e.workspace_name.clone())
                                                    })
                                                    .truncate()
                                                    .min_w(px(0.0))
                                                    .text_size(px(10.5))
                                                    .text_color(move || theme().muted_foreground),
                                                ),
                                        )
                                },
                            ))
                    },
                )),
        )
}

/// Renders the bottom 3-column bento section (`BATTERIES INCLUDED IN CORE`).
fn capabilities_bento_section(
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
) -> impl IntoElement {
    view()
        .test_id("start-page-capabilities")
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap(px(10.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(2.0))
                .child(
                    text("BATTERIES INCLUDED IN CORE")
                        .role(AccessibilityRole::Header)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.7))
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(1.0))
                        .bg(move || theme().border.opacity(0.6)),
                ),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .gap(px(14.0))
                .child(capability_card(
                    Icon::Code,
                    "609 Pygments Languages",
                    "Incremental line-resumable syntax highlighting, 49 themes, 14 export formatters, and syntax-aware prose metrics.",
                    icon_size_px,
                    font_size_px,
                ))
                .child(capability_card(
                    Icon::BookOpen,
                    "Native Typst 0.15.1 + Tinymist",
                    "In-process live preview, full Tinymist SVG symbol catalog, interactive hover & completions, and PDF/UA-1 or PDF/A export.",
                    icon_size_px,
                    font_size_px,
                ))
                .child(capability_card(
                    Icon::Shield,
                    "Modal Editing + Privacy",
                    "Standard & Modal keybindings, instant profile switching, WAL+FTS5 Buffer Notes, and OS screen-capture Privacy Shield.",
                    icon_size_px,
                    font_size_px,
                )),
        )
}

/// Renders one equal-width capability card in the bottom 3-column bento row.
fn capability_card(
    icon: Icon,
    title: &'static str,
    body: &'static str,
    icon_size_px: Signal<u16>,
    font_size_px: Signal<u16>,
) -> impl IntoElement {
    surface_card()
        .flex_1()
        .min_w(px(220.0))
        .p(px(16.0))
        .gap(px(10.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(11.0))
                .child(
                    view()
                        .w(move || px((f32::from(icon_size_px.get()) + 14.0).max(34.0)))
                        .h(move || px((f32::from(icon_size_px.get()) + 14.0).max(34.0)))
                        .flex_shrink(0.0)
                        .rounded(px(9.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .child(icon_view_sized(icon, move || f32::from(icon_size_px.get()))),
                )
                .child(
                    text(title)
                        .text_size(move || {
                            px((f32::from(font_size_px.get()) * 0.96).clamp(12.5, 24.0))
                        })
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground)
                        .min_w(px(0.0))
                        .flex_1(),
                ),
        )
        .child(
            text(body)
                .text_size(move || px((f32::from(font_size_px.get()) * 0.84).clamp(11.5, 21.0)))
                .line_height(move || px((f32::from(font_size_px.get()) * 1.24).clamp(16.5, 29.0)))
                .text_color(move || theme().muted_foreground)
                .min_w(px(0.0)),
        )
}

/// Renders a subtle muted pill used for `"Hibernated"` status on inactive workspaces.
fn hibernated_pill() -> impl IntoElement {
    view()
        .flex_shrink(0.0)
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().muted.opacity(0.85))
        .border_1()
        .border_color(move || theme().border.opacity(0.8))
        .child(
            text("Hibernated")
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
}

/// Renders a high-contrast accented status pill used for `"Pure Rust"` and active workspace status.
fn accent_pill(label: &'static str) -> impl IntoElement {
    view()
        .flex_shrink(0.0)
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().primary.opacity(0.55))
        .child(
            text(label)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
}

/// Renders a compact bordered telemetry pill with tabular numerals inside the Hero Header.
fn hero_stat_pill(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_shrink(0.0)
        .px(px(8.0))
        .py(px(2.5))
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().muted.opacity(0.85))
        .border_1()
        .border_color(move || theme().border.opacity(0.75))
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || theme().muted_foreground),
        )
}

/// Renders a compact tabular-numeral count pill inside card headers.
fn count_pill(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_shrink(0.0)
        .px(px(6.5))
        .py(px(1.5))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().muted)
        .child(
            text(label)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || theme().muted_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::{EditorTab, StackColor, TabKind};

    fn make_tab(id: u64, ws: WorkspaceId, title: &str, language: &str, dirty: bool) -> EditorTab {
        EditorTab {
            id: TabId(id),
            workspace_id: ws,
            stack_id: None,
            title: title.to_owned(),
            language: language.to_owned(),
            content: String::new(),
            kind: TabKind::File { path: None },
            pinned: false,
            dirty,
            hibernated: false,
            tab_color: None,
        }
    }

    #[test]
    fn resume_tabs_orders_active_workspace_first() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        let starter_entries = collect_resume_tabs(&wb, MAX_RESUME_TABS);

        assert_eq!(starter_entries.len(), 3);
        assert_eq!(starter_entries[0].title, "main.rs");
        assert!(starter_entries[0].is_active);
        assert_eq!(starter_entries[0].workspace_name, "Default Workspace");
        assert_eq!(starter_entries[1].title, "script.py");
        assert!(!starter_entries[1].is_active);
        assert_eq!(starter_entries[2].title, "paper.typ");
        assert_eq!(starter_entries[2].workspace_name, "Typst Papers");

        // Switching to the second workspace moves its tabs ahead of Default Workspace tabs.
        let typst_ws = wb.workspaces[1].id;
        wb.switch_workspace(typst_ws);
        let switched_entries = collect_resume_tabs(&wb, MAX_RESUME_TABS);

        assert_eq!(switched_entries.len(), 3);
        assert_eq!(switched_entries[0].title, "paper.typ");
        assert!(switched_entries[0].is_active);
        assert_eq!(switched_entries[0].workspace_id, typst_ws);
        assert_eq!(switched_entries[1].title, "main.rs");
        assert_eq!(switched_entries[2].title, "script.py");
    }

    #[test]
    fn resume_tabs_caps_at_six_and_preserves_active_tab_priority() {
        let mut wb = WorkbenchState::starter("", "", "");
        let ws_default = wb.workspaces[0].id;
        let ws_research = wb.create_workspace("Research Notes", StackColor::Emerald);

        // Add 4 tabs to Research Notes (making the last one active) and 5 more to Default.
        wb.tabs
            .push(make_tab(301, ws_research, "alpha.typ", "typst", false));
        wb.tabs
            .push(make_tab(302, ws_research, "beta.typ", "typst", true));
        wb.tabs
            .push(make_tab(303, ws_research, "gamma.md", "markdown", false));
        wb.tabs
            .push(make_tab(304, ws_research, "delta.rs", "rust", true));
        for offset in 0..5 {
            wb.tabs.push(make_tab(
                400 + offset,
                ws_default,
                &format!("extra_{offset}.rs"),
                "rust",
                false,
            ));
        }
        wb.workspaces
            .iter_mut()
            .find(|w| w.id == ws_research)
            .expect("research workspace exists")
            .active_tab = Some(TabId(304));

        let entries = collect_resume_tabs(&wb, MAX_RESUME_TABS);
        assert_eq!(entries.len(), MAX_RESUME_TABS);

        // Active tab in active workspace comes first, followed by remaining active workspace tabs.
        assert_eq!(entries[0].id, TabId(304));
        assert!(entries[0].is_active);
        assert!(entries[0].dirty);
        assert_eq!(entries[0].workspace_name, "Research Notes");
        assert_eq!(entries[1].id, TabId(301));
        assert_eq!(entries[2].id, TabId(302));
        assert!(entries[2].dirty);
        assert_eq!(entries[3].id, TabId(303));

        // Remaining 2 slots are filled by tabs from other workspaces.
        assert_ne!(entries[4].workspace_id, ws_research);
        assert_ne!(entries[5].workspace_id, ws_research);
    }

    #[test]
    fn workspace_meta_uses_natural_singular_and_plural_tab_labels() {
        assert_eq!(format_workspace_meta(0, "Single"), "0 tabs | Single");
        assert_eq!(format_workspace_meta(1, "Single"), "1 tab | Single");
        assert_eq!(
            format_workspace_meta(3, "Tile Vertical"),
            "3 tabs | Tile Vertical"
        );
    }

    #[test]
    fn resume_tabs_handles_empty_workbench_and_zero_limit() {
        let mut wb = WorkbenchState::starter("", "", "");
        assert!(collect_resume_tabs(&wb, 0).is_empty());

        wb.tabs.clear();
        assert!(collect_resume_tabs(&wb, MAX_RESUME_TABS).is_empty());
    }
}
