#![forbid(unsafe_code)]
//! Vivaldi & EcclesiaPDF-style compact top-right Tab List dropdown trigger and searchable
//! workspace-grouped open-tabs + recently-closed overlay (`Ctrl+Shift+A`).

use ecclesia_ui::controls::{
    bar_tooltip, close_x_button, left_accent_bar, pill_badge, search_input_with_clear,
};
use ecclesia_ui::icons::{Icon, bold_chevron_down_view, icon_view_tinted};
use nsh_base::{button, theme};
use nsh_core::EllipsizeMode;
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::tab_context_menu::stack_color_hsla;
use crate::workbench::{ClosedItem, EditorTab, TabId, WorkbenchState, Workspace, WorkspaceId};
use crate::workspace_dropdown::workspace_icon_view;

/// Fixed 2 cm (~76 logical px at 96 DPI) draggable titlebar spacer kept to the left of the
/// top-right Tab List dropdown icon so dragging the window never accidentally opens the list.
pub const TITLEBAR_DROPDOWN_LEFT_SPACER_PX: f32 = 76.0;

/// Compact rounded-square top-right Tab List dropdown trigger (`24 x 22 px`, `6px` continuous
/// radius, recessed tonal fill, crisp `1.5px` outline border, bold rounded-cap downward chevron).
///
/// Positioned immediately next to the 3 native Windows caption buttons on the right (forming a
/// crisp 4-icon right cluster) with a fixed `2 cm` draggable buffer to its left.
pub fn tab_list_trigger_button(
    is_open: Signal<bool>,
    on_toggle: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view().window_drag(false).flex_shrink(0.0).child(
        button()
            .test_id("titlebar-tab-list-btn")
            .accessibility_label("Open Tab List (Ctrl+Shift+A)")
            .tooltip(bar_tooltip("Open Tabs & Recently Closed (Ctrl+Shift+A)"))
            .has_popup(true)
            .expanded(move || Some(is_open.get()))
            .on_press(on_toggle)
            .cursor(Cursor::Pointer)
            .w(px(24.0))
            .h(px(22.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .border(px(1.5))
            .border_color(move || {
                if is_open.get() {
                    theme().foreground.opacity(0.58)
                } else {
                    theme().foreground.opacity(0.36)
                }
            })
            .bg(move || {
                if is_open.get() {
                    theme().foreground.opacity(0.18)
                } else {
                    theme().foreground.opacity(0.095)
                }
            })
            .items_center()
            .justify_center()
            .hover(|s| {
                s.bg(move || theme().foreground.opacity(0.16))
                    .border_color(move || theme().foreground.opacity(0.58))
            })
            .active(|s| s.bg(move || theme().foreground.opacity(0.22)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(bold_chevron_down_view(13.5, move || theme().foreground)),
    )
}

/// Filtered snapshot of a single workspace group displayed inside the Tab List dropdown.
#[derive(Debug, Clone)]
struct WorkspaceTabGroup {
    workspace: Workspace,
    is_active_workspace: bool,
    tabs: Vec<EditorTab>,
}

/// Collects workspace-grouped open tabs matching `query`, ordering the active workspace first.
fn collect_filtered_groups(wb: &WorkbenchState, query: &str) -> Vec<WorkspaceTabGroup> {
    let needle = query.trim().to_ascii_lowercase();
    let mut ordered_workspaces: Vec<Workspace> = wb.workspaces.clone();
    ordered_workspaces.sort_by_key(|ws| if ws.id == wb.active_workspace { 0 } else { 1 });

    let mut groups = Vec::new();
    for ws in ordered_workspaces {
        let ws_name_lower = ws.name.to_ascii_lowercase();
        let tabs: Vec<EditorTab> = wb
            .tabs
            .iter()
            .filter(|t| t.workspace_id == ws.id)
            .filter(|t| {
                if needle.is_empty() {
                    return true;
                }
                t.title.to_ascii_lowercase().contains(&needle) || ws_name_lower.contains(&needle)
            })
            .cloned()
            .collect();
        if !tabs.is_empty() {
            groups.push(WorkspaceTabGroup {
                is_active_workspace: ws.id == wb.active_workspace,
                workspace: ws,
                tabs,
            });
        }
    }
    groups
}

/// Formats a display label for a [`ClosedItem`] entry in the Recently Closed section.
fn closed_item_label(item: &ClosedItem) -> String {
    match item {
        ClosedItem::SingleTab(tab) => tab.title.clone(),
        ClosedItem::Stack { stack, tabs } => format!("Stack: {} ({} tabs)", stack.name, tabs.len()),
    }
}

/// Collects recently closed tabs and stacks (most recent first) matching `query`.
fn collect_filtered_closed(wb: &WorkbenchState, query: &str) -> Vec<(usize, String)> {
    let needle = query.trim().to_ascii_lowercase();
    wb.closed_trash
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(idx, item)| {
            let label = closed_item_label(item);
            if needle.is_empty() || label.to_ascii_lowercase().contains(&needle) {
                Some((idx, label))
            } else {
                None
            }
        })
        .take(10)
        .collect()
}

/// Renders the top-right anchored searchable Tab List dropdown overlay when `open` is `true`.
#[allow(clippy::too_many_arguments)]
pub fn tab_list_dropdown_overlay(
    open: Signal<bool>,
    wb: Signal<WorkbenchState>,
    title_bar_height: f32,
    on_activate_tab: impl Fn(WorkspaceId, TabId) + Copy + 'static,
    on_close_tab: impl Fn(TabId) + Copy + 'static,
    on_restore_closed: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    when(
        move || open.get(),
        move || {
            let query = signal(String::new());

            let esc_opts = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                repeat: false,
                pass_through: false,
                for_focus: false,
                over_focused: OverFocused::Always,
            };
            on_key_with("escape", esc_opts, move |_| {
                if !query.with_untracked(String::is_empty) {
                    query.set(String::new());
                } else {
                    on_close();
                }
            });

            view()
                .test_id("tab-list-dropdown")
                .absolute()
                .inset_0()
                // Click-outside dismiss backdrop
                .child(
                    button()
                        .accessibility_label("Dismiss Tab List")
                        .on_press(on_close)
                        .absolute()
                        .inset_0(),
                )
                // Top-right anchored popover card
                .child(
                    view()
                        .absolute()
                        .top(px(title_bar_height + 4.0))
                        .right(px(8.0))
                        .w(px(356.0))
                        .max_h(px(500.0))
                        .rounded(px(10.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().popover)
                        .border_1()
                        .border_color(move || theme().border)
                        .shadow_lg()
                        .flex_col()
                        .overflow_hidden()
                        // Header + Search Box
                        .child(
                            view()
                                .flex_col()
                                .gap(px(8.0))
                                .p(px(10.0))
                                .bg(move || theme().sidebar)
                                .border_b_1()
                                .border_color(move || theme().border)
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            view()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(6.0))
                                                .border_curve(BorderCurve::Continuous)
                                                .bg(move || theme().primary.opacity(0.14))
                                                .items_center()
                                                .justify_center()
                                                .child(icon_view_tinted(
                                                    Icon::Layers,
                                                    13.0,
                                                    move || theme().primary,
                                                )),
                                        )
                                        .child(
                                            text("Open Tabs")
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(view().flex_1())
                                        .child(pill_badge(move || {
                                            wb.with(|w| format!("{} open", w.tabs.len()))
                                        }))
                                        .child(close_x_button(
                                            "Close Tab List",
                                            22.0,
                                            11.0,
                                            5.0,
                                            on_close,
                                        )),
                                )
                                .child(search_input_with_clear(
                                    "Search open tabs & closed...",
                                    query,
                                    |_| {},
                                )),
                        )
                        // Scrollable Workspace-Grouped Tab Rows + Recently Closed
                        .child(
                            scroll()
                                .smooth_wheel(true)
                                .flex_1()
                                .min_h(px(0.0))
                                .child(dynamic(move || {
                                    let q = query.get();
                                    let (groups, closed, active_tab_id) = wb.with(|w| {
                                        (
                                            collect_filtered_groups(w, &q),
                                            collect_filtered_closed(w, &q),
                                            w.active_tab().map(|t| t.id),
                                        )
                                    });

                                    let mut body =
                                        view().w_full().flex_col().p(px(8.0)).gap(px(8.0));

                                    if groups.is_empty() && closed.is_empty() {
                                        return body
                                            .child(
                                                view()
                                                    .w_full()
                                                    .py(px(20.0))
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        text("No tabs match your search.")
                                                            .text_xs()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            )
                                            .into_element();
                                    }

                                    for group in groups {
                                        let ws_id = group.workspace.id;
                                        let ws_icon = group.workspace.custom_icon.clone();
                                        let ws_label = if group.is_active_workspace {
                                            format!("{} (Active)", group.workspace.name)
                                        } else {
                                            group.workspace.name.clone()
                                        };
                                        let tab_count = group.tabs.len();

                                        let mut section = view()
                                            .w_full()
                                            .flex_col()
                                            .rounded(px(8.0))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .overflow_hidden()
                                            .child(
                                                view()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .bg(move || theme().muted.opacity(0.45))
                                                    .border_b_1()
                                                    .border_color(move || {
                                                        theme().border.opacity(0.75)
                                                    })
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(workspace_icon_view(
                                                        ws_id,
                                                        ws_icon,
                                                        13.0,
                                                        move || theme().primary,
                                                    ))
                                                    .child(
                                                        text(ws_label)
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .number_of_lines(1_u32)
                                                            .text_overflow(EllipsizeMode::Tail)
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    )
                                                    .child(
                                                        text(tab_count.to_string())
                                                            .text_size(px(10.5))
                                                            .tabular_nums()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            );

                                        for tab in group.tabs {
                                            let tid = tab.id;
                                            let is_current = active_tab_id == Some(tid);
                                            let title_display = if tab.dirty {
                                                format!("● {}", tab.title)
                                            } else {
                                                tab.title.clone()
                                            };
                                            let close_label = format!("Close {}", tab.title);
                                            let tab_color = tab.tab_color;
                                            let pinned = tab.pinned;

                                            let row = view()
                                                .w_full()
                                                .h(px(30.0))
                                                .px(px(6.0))
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .bg(move || {
                                                    if is_current {
                                                        theme().accent
                                                    } else {
                                                        AdaptiveColor::TRANSPARENT
                                                    }
                                                })
                                                .hover(|s| {
                                                    s.bg(move || theme().accent.opacity(0.65))
                                                })
                                                .child(left_accent_bar(move || is_current, 16.0))
                                                .child(
                                                    button()
                                                        .accessibility_label(format!(
                                                            "Switch to tab {}",
                                                            tab.title
                                                        ))
                                                        .cursor(Cursor::Pointer)
                                                        .on_press(move || {
                                                            on_activate_tab(ws_id, tid);
                                                            on_close();
                                                        })
                                                        .flex_1()
                                                        .h_full()
                                                        .min_w(px(0.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(when(
                                                            move || tab_color.is_some(),
                                                            move || {
                                                                view()
                                                                    .w(px(7.0))
                                                                    .h(px(7.0))
                                                                    .rounded_full()
                                                                    .flex_shrink(0.0)
                                                                    .bg(move || {
                                                                        tab_color.map_or_else(
                                                                            || theme().primary,
                                                                            |c| {
                                                                                stack_color_hsla(c)
                                                                                    .into()
                                                                            },
                                                                        )
                                                                    })
                                                            },
                                                        ))
                                                        .child(when(
                                                            move || pinned,
                                                            move || {
                                                                icon_view_tinted(
                                                                    Icon::Pin,
                                                                    11.0,
                                                                    move || theme().primary,
                                                                )
                                                            },
                                                        ))
                                                        .child(
                                                            text(title_display)
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .number_of_lines(1_u32)
                                                                .text_overflow(
                                                                    EllipsizeMode::Middle,
                                                                )
                                                                .text_xs()
                                                                .font_weight(if is_current {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                        ),
                                                )
                                                .child(when(
                                                    move || !pinned,
                                                    move || {
                                                        close_x_button(
                                                            close_label.clone(),
                                                            20.0,
                                                            10.0,
                                                            4.0,
                                                            move || on_close_tab(tid),
                                                        )
                                                    },
                                                ));
                                            section = section.child(row);
                                        }

                                        body = body.child(section);
                                    }

                                    if !closed.is_empty() {
                                        let mut closed_card = view()
                                            .w_full()
                                            .flex_col()
                                            .rounded(px(8.0))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .overflow_hidden()
                                            .child(
                                                view()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .bg(move || theme().muted.opacity(0.45))
                                                    .border_b_1()
                                                    .border_color(move || {
                                                        theme().border.opacity(0.75)
                                                    })
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(icon_view_tinted(
                                                        Icon::Trash,
                                                        12.0,
                                                        move || theme().muted_foreground,
                                                    ))
                                                    .child(
                                                        text("Recently Closed")
                                                            .flex_1()
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || theme().foreground),
                                                    )
                                                    .child(
                                                        text(closed.len().to_string())
                                                            .text_size(px(10.5))
                                                            .tabular_nums()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            );

                                        for (_, title) in closed {
                                            closed_card = closed_card.child(
                                                button()
                                                    .accessibility_label(format!(
                                                        "Restore closed tab {title}"
                                                    ))
                                                    .cursor(Cursor::Pointer)
                                                    .on_press(move || {
                                                        on_restore_closed();
                                                        on_close();
                                                    })
                                                    .w_full()
                                                    .h(px(28.0))
                                                    .px(px(10.0))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .hover(|s| {
                                                        s.bg(move || theme().accent.opacity(0.65))
                                                    })
                                                    .child(icon_view_tinted(
                                                        Icon::RefreshCw,
                                                        11.0,
                                                        move || theme().muted_foreground,
                                                    ))
                                                    .child(
                                                        text(title)
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .number_of_lines(1_u32)
                                                            .text_overflow(EllipsizeMode::Tail)
                                                            .text_xs()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            );
                                        }

                                        body = body.child(closed_card);
                                    }

                                    body.into_element()
                                })),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_groups_place_active_workspace_first_and_filter_by_title() {
        use crate::workbench::{StackColor, TabKind};

        let mut wb = WorkbenchState::starter("fn main() {}", "= Demo", "print(1)");
        let other_ws = wb.create_workspace("Research Notes", StackColor::Blue);
        wb.switch_workspace(other_ws);
        wb.open_tab(
            "quantum.typ",
            "typst",
            "= Quantum Notes\n",
            TabKind::File { path: None },
            false,
        );
        let all_groups = collect_filtered_groups(&wb, "");
        assert!(!all_groups.is_empty());
        assert_eq!(all_groups[0].workspace.id, other_ws);
        assert!(all_groups[0].is_active_workspace);

        let filtered = collect_filtered_groups(&wb, "quantum");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].tabs.len(), 1);
        assert_eq!(filtered[0].tabs[0].title, "quantum.typ");
    }

    #[test]
    fn titlebar_left_spacer_enforces_two_cm_buffer() {
        // 2.0 cm at 96 logical DPI = 75.59 logical px -> fixed 76.0 px.
        assert!((TITLEBAR_DROPDOWN_LEFT_SPACER_PX - 76.0).abs() < f32::EPSILON);
    }
}
