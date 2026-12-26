#![forbid(unsafe_code)]
//! Workspace Switcher button, searchable 2-line dropdown with vertical
//! drag-to-reorder handles and right-click context menu, plus Edit Workspace and Delete Workspace
//! dialogs.

use std::sync::OnceLock;

use ecclesia_search::{Base64Variant, base64_encode};
use ecclesia_ui::controls::{ButtonVariant, action_button, bar_tooltip, close_x_button};
use ecclesia_ui::icons::{Icon, icon_view_tinted};
use nsh_base::{MenuItemElement, button, context_menu, input, menu_item, theme, toggle};
use nsh_core::EllipsizeMode;
use nsh_core::element::{AdaptiveColor, BorderCurve, ClaimRequest, TouchClaim};
use nsh_core::prelude::*;

use crate::workbench::{StackColor, WorkbenchState, Workspace, WorkspaceId};

/// Preset emoji icons offered in the Edit Workspace dialog; clicking the active emoji resets to the
/// workspace's deterministic Phosphor vector SVG icon.
const WORKSPACE_EMOJI_ICONS: [&str; 8] = ["📚", "📄", "🎓", "💼", "🧾", "🔬", "✏️", "⭐"];

/// Embedded SVG for the stacked-layers header icon.
const WS_LAYERS_SVG: &[u8] = include_bytes!("../assets/icons/ws-layers.svg");
/// Embedded SVG for the active workspace checkmark indicator.
const WS_CHECK_SVG: &[u8] = include_bytes!("../assets/icons/ws-check.svg");

/// Curated pool of 10 Phosphor vector SVG icons automatically assigned when a workspace has no custom emoji icon.
const WS_AUTO_SVGS: [&[u8]; 10] = [
    include_bytes!("../assets/icons/ws-sailboat.svg"),
    include_bytes!("../assets/icons/ws-plane.svg"),
    include_bytes!("../assets/icons/ws-chart.svg"),
    include_bytes!("../assets/icons/ws-book.svg"),
    include_bytes!("../assets/icons/ws-compass.svg"),
    include_bytes!("../assets/icons/ws-bulb.svg"),
    include_bytes!("../assets/icons/ws-briefcase.svg"),
    include_bytes!("../assets/icons/ws-globe.svg"),
    include_bytes!("../assets/icons/ws-grad.svg"),
    include_bytes!("../assets/icons/ws-rocket.svg"),
];

/// Approximate vertical stride of one workspace row in logical pixels for drag-to-reorder stepping.
const ROW_STRIDE_PX: f32 = 52.0;

/// Minimum vertical pointer movement before the `=` drag handle claims touches.
const DRAG_THRESHOLD_PX: f32 = 4.0;

/// Active modal or dropdown state for the Workspace Switcher UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceDialogState {
    /// No workspace dropdown or dialog is open.
    #[default]
    Closed,
    /// Top-left workspace switcher dropdown is open.
    Switcher,
    /// Centered Edit Workspace dialog for the given workspace is open.
    Edit(WorkspaceId),
    /// Centered Delete Workspace confirmation dialog for the given workspace is open.
    Delete(WorkspaceId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct WorkspaceDrag {
    id: WorkspaceId,
    anchor_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogButtonTone {
    Primary,
    Secondary,
    Destructive,
}

fn svg_data_uri(bytes: &[u8]) -> String {
    format!(
        "data:image/svg+xml;base64,{}",
        base64_encode(bytes, Base64Variant::Standard)
    )
}

fn layers_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(WS_LAYERS_SVG)).clone()
}

fn check_icon_src() -> String {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| svg_data_uri(WS_CHECK_SVG)).clone()
}

/// Deterministic index (`0..10`) into the 10 built-in Phosphor workspace vector icons for `id`.
#[must_use]
pub fn auto_icon_index(id: WorkspaceId) -> usize {
    let mixed = id.0.wrapping_mul(2_654_435_761) >> 24;
    (mixed as usize) % WS_AUTO_SVGS.len()
}

fn auto_icon_src(id: WorkspaceId) -> String {
    static CACHE: [OnceLock<String>; 10] = [
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
    ];
    let slot = auto_icon_index(id);
    CACHE[slot]
        .get_or_init(|| svg_data_uri(WS_AUTO_SVGS[slot]))
        .clone()
}

/// Renders either the workspace's user-picked custom emoji icon or its deterministic Phosphor vector SVG.
pub fn workspace_icon_view(
    id: WorkspaceId,
    custom_icon: Option<String>,
    size: f32,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> AnyElement {
    if let Some(emoji) = custom_icon.filter(|s| !s.trim().is_empty()) {
        text(emoji)
            .text_size(px(size))
            .text_color(tint)
            .into_element()
    } else {
        image(auto_icon_src(id))
            .w(px(size))
            .h(px(size))
            .object_fit(ResizeMode::Contain)
            .tint_color(tint)
            .into_element()
    }
}

fn display_workspace_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Workspace".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Renders the left titlebar Workspace Switcher button showing the active workspace's vector/emoji
/// icon, name, and dropdown chevron.
pub fn workspace_switcher_button(
    wb: Signal<WorkbenchState>,
    dialog_state: Signal<WorkspaceDialogState>,
    icon_size_px: Signal<u16>,
    on_toggle: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let name = move || {
        wb.with(|w| {
            w.current_workspace().map_or_else(
                || "Default Workspace".to_owned(),
                |ws| display_workspace_name(&ws.name),
            )
        })
    };

    view().window_drag(false).flex_shrink(0.0).child(
        button()
            .test_id("workspace-switcher-btn")
            .accessibility_label("Switch Workspace")
            .tooltip(bar_tooltip("Switch Workspace"))
            .has_popup(true)
            .expanded(move || Some(dialog_state.get() == WorkspaceDialogState::Switcher))
            .on_press(on_toggle)
            .cursor(Cursor::Pointer)
            .h(move || px((f32::from(icon_size_px.get()) + 10.0).clamp(28.0, 36.0)))
            .max_w(px(240.0))
            .overflow_hidden()
            .px_2()
            .gap(px(7.0))
            .flex_row()
            .items_center()
            .rounded(px(6.0))
            .hover(|s| s.bg(move || theme().sidebar_accent))
            .active(|s| s.opacity(0.7))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(view().flex_shrink(0.0).child(dynamic(move || {
                let (ws_id, icon) = wb.with(|w| {
                    w.current_workspace()
                        .map_or((w.active_workspace, None), |ws| {
                            (ws.id, ws.custom_icon.clone())
                        })
                });
                let icon_px = (f32::from(icon_size_px.get()) * 0.96).clamp(18.0, 26.0);
                workspace_icon_view(ws_id, icon, icon_px, move || {
                    let current = theme();
                    if ecclesia_ui::icons::icons_follow_theme() {
                        current.primary
                    } else {
                        current.sidebar_foreground
                    }
                })
            })))
            .child(
                text(name)
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .number_of_lines(1_u32)
                    .text_overflow(EllipsizeMode::Middle)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().sidebar_foreground),
            )
            .child(view().flex_shrink(0.0).child(icon_view_tinted(
                Icon::ChevronDown,
                14.5,
                move || theme().muted_foreground,
            ))),
    )
}

/// Renders the active workspace overlay (`Switcher` dropdown, `Edit` dialog, or `Delete` dialog)
/// with a full-window click-outside dismissible backdrop.
pub fn workspace_dialogs_overlay(
    wb: Signal<WorkbenchState>,
    dialog_state: Signal<WorkspaceDialogState>,
    title_bar_height: f32,
    on_switch_workspace: impl Fn(WorkspaceId) + Copy + 'static,
    on_new_workspace: impl Fn() + Copy + 'static,
    on_delete_workspace: impl Fn(WorkspaceId, bool) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    dynamic(move || {
        let state = dialog_state.get();
        untracked(move || match state {
            WorkspaceDialogState::Closed => view().into_element(),
            WorkspaceDialogState::Switcher => switcher_dropdown_overlay(
                wb,
                dialog_state,
                title_bar_height,
                on_switch_workspace,
                on_new_workspace,
                on_close,
            )
            .into_element(),
            WorkspaceDialogState::Edit(ws_id) => {
                edit_workspace_overlay(wb, dialog_state, ws_id, on_close).into_element()
            }
            WorkspaceDialogState::Delete(ws_id) => {
                delete_workspace_overlay(wb, ws_id, on_delete_workspace, on_close).into_element()
            }
        })
    })
}

fn dismiss_backdrop(on_close: impl Fn() + Copy + 'static) -> impl IntoElement {
    button()
        .accessibility_label("Dismiss Workspace Dialog")
        .on_press(on_close)
        .absolute()
        .inset_0()
}

fn switcher_dropdown_overlay(
    wb: Signal<WorkbenchState>,
    dialog_state: Signal<WorkspaceDialogState>,
    title_bar_height: f32,
    on_switch_workspace: impl Fn(WorkspaceId) + Copy + 'static,
    on_new_workspace: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let searching = signal(false);
    let query = signal(String::new());
    let drag = signal(None::<WorkspaceDrag>);

    let header = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(46.0))
        .px(px(14.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(dynamic(move || {
            if searching.get() {
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_view_tinted(Icon::Search, 15.0, move || {
                        theme().muted_foreground
                    }))
                    .child(
                        input()
                            .flex_1()
                            .min_w(px(0.0))
                            .value(move || query.get())
                            .placeholder("Search workspaces...")
                            .label("Search workspaces")
                            .auto_correct(false)
                            .auto_focus(true)
                            .on_change(move |txt: &str| query.set(txt.to_owned()))
                            .text_size(px(13.5))
                            .text_color(move || theme().popover_foreground)
                            .placeholder_color(move || color(theme().muted_foreground))
                            .caret_color(move || color(theme().popover_foreground)),
                    )
                    .child(close_x_button(
                        "Close workspace search",
                        24.0,
                        12.0,
                        6.0,
                        move || {
                            query.set(String::new());
                            searching.set(false);
                        },
                    ))
                    .into_element()
            } else {
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        image(layers_icon_src())
                            .w(px(18.0))
                            .h(px(18.0))
                            .object_fit(ResizeMode::Contain)
                            .tint_color(move || theme().popover_foreground),
                    )
                    .child(
                        text("Workspaces")
                            .flex_1()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                    )
                    .child(
                        button()
                            .accessibility_label("Search workspaces")
                            .tooltip(bar_tooltip("Search workspaces"))
                            .on_press(move || searching.set(true))
                            .cursor(Cursor::Pointer)
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(icon_view_tinted(Icon::Search, 15.0, move || {
                                theme().muted_foreground
                            })),
                    )
                    .into_element()
            }
        }));

    let rows_list = each(
        move || {
            let needle = query.with(|q| q.trim().to_ascii_lowercase());
            wb.with(|w| {
                w.workspaces
                    .iter()
                    .filter(|ws| {
                        needle.is_empty()
                            || display_workspace_name(&ws.name)
                                .to_ascii_lowercase()
                                .contains(&needle)
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
        },
        |ws: &Workspace| ws.id,
        move |ws, _| {
            let ws_id = ws.with_untracked(|w| w.id);
            workspace_dropdown_row(
                wb,
                dialog_state,
                ws,
                ws_id,
                drag,
                on_switch_workspace,
                on_close,
            )
        },
    );

    let list_body = scroll()
        .smooth_wheel(true)
        .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
        .max_h(px(420.0))
        .child(
            view()
                .flex_col()
                .px(px(8.0))
                .py(px(6.0))
                .gap(px(2.0))
                .child(rows_list)
                .child(when(
                    move || {
                        let needle = query.with(|q| q.trim().to_ascii_lowercase());
                        !needle.is_empty()
                            && wb.with(|w| {
                                !w.workspaces.iter().any(|ws| {
                                    display_workspace_name(&ws.name)
                                        .to_ascii_lowercase()
                                        .contains(&needle)
                                })
                            })
                    },
                    move || {
                        view().px(px(12.0)).py(px(14.0)).child(
                            text("No matching workspaces")
                                .text_size(px(12.5))
                                .text_color(move || theme().muted_foreground),
                        )
                    },
                )),
        );

    let footer = view()
        .px(px(12.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_center()
        .child(
            button()
                .accessibility_label("New Workspace")
                .on_press(move || {
                    on_close();
                    on_new_workspace();
                })
                .cursor(Cursor::Pointer)
                .h(px(32.0))
                .px(px(14.0))
                .rounded(px(7.0))
                .items_center()
                .justify_center()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.8))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("New Workspace")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                ),
        );

    let panel = view()
        .test_id("workspace-dropdown-panel")
        .absolute()
        .top(px(title_bar_height + 4.0))
        .left(px(44.0))
        .w(px(292.0))
        .rounded(px(12.0))
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .overflow_hidden()
        .flex_col()
        .child(header)
        .child(list_body)
        .child(footer);

    view()
        .absolute()
        .inset_0()
        .child(dismiss_backdrop(on_close))
        .child(panel)
}

fn workspace_dropdown_row(
    wb: Signal<WorkbenchState>,
    dialog_state: Signal<WorkspaceDialogState>,
    ws: ReadSignal<Workspace>,
    ws_id: WorkspaceId,
    drag: Signal<Option<WorkspaceDrag>>,
    on_switch_workspace: impl Fn(WorkspaceId) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let is_active = move || wb.with(|w| w.active_workspace == ws_id);
    let is_dragging = move || drag.with(|d| d.is_some_and(|active| active.id == ws_id));
    let name = move || ws.with(|w| display_workspace_name(&w.name));
    let subtitle = move || {
        let count = wb.with(|w| w.workspace_tab_count(ws_id));
        let tabs_part = if count == 1 {
            "1 tab".to_owned()
        } else {
            format!("{count} tabs")
        };
        if is_active() {
            format!("{tabs_part} | Active")
        } else {
            format!("{tabs_part} | Hibernated")
        }
    };
    let can_delete = move || wb.with(|w| w.workspaces.len() > 1);

    let handle_hovered = signal(false);
    let drag_handle = view()
        .label("Reorder workspace")
        .w(px(28.0))
        .h(px(34.0))
        .flex_shrink(0.0)
        .rounded(px(6.0))
        .items_center()
        .justify_center()
        .cursor(Cursor::Grab)
        .style_when(is_dragging, |s| s.cursor(Cursor::Grabbing))
        .on_mouse_enter(move |_: &MouseEvent| handle_hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| handle_hovered.set(false))
        .hover(|s| s.bg(move || theme().muted))
        .claim_touches(TouchClaim::on_move().ask(move |req: &ClaimRequest| {
            if req.event.gesture.delta.y.0.abs() >= DRAG_THRESHOLD_PX {
                req.claim();
            }
        }))
        .keep_touches(true)
        .on_responder_grant(move |event: &ResponderEvent| {
            drag.set(Some(WorkspaceDrag {
                id: ws_id,
                anchor_y: event.page.y.0,
            }));
        })
        .on_responder_move(move |event: &ResponderEvent| {
            let Some(mut active) = drag.get_untracked() else {
                return;
            };
            if active.id != ws_id {
                return;
            }
            let dy = event.page.y.0 - active.anchor_y;
            let steps = compute_vertical_drag_steps(dy, ROW_STRIDE_PX);
            if steps != 0 {
                let mut moved = false;
                wb.update(|w| {
                    moved = w.step_workspace_by(ws_id, steps);
                });
                if moved {
                    active.anchor_y += steps as f32 * ROW_STRIDE_PX;
                } else {
                    active.anchor_y = event.page.y.0;
                }
                drag.set(Some(active));
            }
        })
        .on_responder_release(move |_: &ResponderEvent| {
            if drag.get_untracked().is_some_and(|d| d.id == ws_id) {
                drag.set(None);
            }
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            if drag.get_untracked().is_some_and(|d| d.id == ws_id) {
                drag.set(None);
            }
        })
        .child(dynamic(move || {
            if is_active() && !handle_hovered.get() && !is_dragging() {
                image(check_icon_src())
                    .w(px(16.0))
                    .h(px(16.0))
                    .object_fit(ResizeMode::Contain)
                    .tint_color(move || theme().primary)
                    .into_element()
            } else {
                view()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(
                        view()
                            .w(px(14.0))
                            .h(px(1.5))
                            .rounded_full()
                            .bg(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .w(px(14.0))
                            .h(px(1.5))
                            .rounded_full()
                            .bg(move || theme().muted_foreground),
                    )
                    .into_element()
            }
        }));

    let main_hit = button()
        .accessibility_label(move || {
            Some(SharedString::from(format!("{}, {}", name(), subtitle())))
        })
        .selected(is_active)
        .on_press(move || {
            on_close();
            on_switch_workspace(ws_id);
        })
        .cursor(Cursor::Pointer)
        .flex_1()
        .min_w(px(0.0))
        .rounded(px(7.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .py(px(6.0))
        .pl(px(8.0))
        .pr(px(4.0))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(px(28.0))
                .h(px(28.0))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .child(dynamic(move || {
                    let custom = ws.with(|w| w.custom_icon.clone());
                    workspace_icon_view(ws_id, custom, 20.0, move || theme().popover_foreground)
                })),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .gap(px(1.0))
                .child(
                    text(name)
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(subtitle)
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(move || theme().muted_foreground),
                ),
        );

    let row = view()
        .flex_row()
        .items_center()
        .min_h(px(48.0))
        .pr(px(6.0))
        .rounded(px(8.0))
        .bg(move || {
            if is_active() {
                theme().accent
            } else {
                theme().popover
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .style_when(is_dragging, |s| {
            s.border_1()
                .border_color(move || theme().primary)
                .opacity(0.88)
        })
        .child(main_hit)
        .child(drag_handle);

    context_menu()
        .trigger(row)
        .popup_class("p-1 rounded-xl border border-border bg-popover shadow-lg")
        .popup_style(|s| s.min_w(px(208.0)).max_w(px(340.0)))
        .child(ws_menu_item("Edit Workspace...", false, move || {
            dialog_state.set(WorkspaceDialogState::Edit(ws_id));
        }))
        .child(
            ws_menu_item("Delete Workspace...", true, move || {
                dialog_state.set(WorkspaceDialogState::Delete(ws_id));
            })
            .destructive(true)
            .disabled(move || !can_delete()),
        )
}

/// Computes whole vertical slot steps from cumulative drag delta `dy` and row `stride`.
fn compute_vertical_drag_steps(dy: f32, stride: f32) -> isize {
    if stride <= 0.0 {
        return 0;
    }
    let threshold = stride * 0.55;
    let abs_dy = dy.abs();
    if abs_dy < threshold {
        return 0;
    }
    let count = (((abs_dy - threshold) / stride).floor().min(1000.0) as isize) + 1;
    if dy.is_sign_positive() { count } else { -count }
}

fn ws_menu_item(
    label: &'static str,
    is_destructive: bool,
    select: impl Fn() + 'static,
) -> MenuItemElement {
    menu_item()
        .on_select(select)
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .flex_row()
        .items_center()
        .min_h(px(32.0))
        .py(px(5.0))
        .px_3()
        .rounded(px(7.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .flex_auto()
                .min_w(px(0.0))
                .text_size(px(13.0))
                .text_color(move || {
                    if is_destructive {
                        theme().destructive
                    } else {
                        theme().popover_foreground
                    }
                }),
        )
}

fn edit_workspace_overlay(
    wb: Signal<WorkbenchState>,
    dialog_state: Signal<WorkspaceDialogState>,
    ws_id: WorkspaceId,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let (initial_name, initial_icon, initial_color) = wb.with_untracked(|w| {
        w.workspaces.iter().find(|ws| ws.id == ws_id).map_or_else(
            || ("Workspace".to_owned(), None, StackColor::Blue),
            |ws| (ws.name.clone(), ws.custom_icon.clone(), ws.color),
        )
    });

    let name_sig = signal(initial_name);
    let icon_sig = signal(initial_icon);
    let color_sig = signal(initial_color);

    let sync_to_workbench = move || {
        let next_name = name_sig.get_untracked();
        let next_icon = icon_sig.get_untracked();
        let next_color = color_sig.get_untracked();
        wb.update(|w| {
            w.restyle_workspace(ws_id, next_name, next_icon, next_color);
        });
    };

    let name_field = view().w_full().min_w(px(0.0)).child(
        input()
            .w_full()
            .min_w(px(0.0))
            .value(move || name_sig.get())
            .on_change(move |txt: &str| {
                name_sig.set(txt.to_owned());
                sync_to_workbench();
            })
            .on_submit(move |_: &str| on_close())
            .placeholder("Workspace")
            .label("Workspace Name")
            .auto_focus(true)
            .min_h(px(36.0))
            .px_3()
            .py(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(move || theme().input)
            .focus(|s| s.border_color(move || theme().ring))
            .bg(move || theme().background)
            .text_size(px(14.0))
            .text_color(move || theme().foreground)
            .placeholder_color(move || color(theme().muted_foreground))
            .caret_color(move || color(theme().foreground)),
    );

    let icons_row = WORKSPACE_EMOJI_ICONS.into_iter().fold(
        view().flex_row().flex_wrap().gap_1(),
        |row, emoji| {
            row.child(emoji_toggle_button(
                emoji,
                move || icon_sig.with(|cur| cur.as_deref() == Some(emoji)),
                move || {
                    let next = icon_sig.with_untracked(|cur| {
                        (cur.as_deref() != Some(emoji)).then(|| emoji.to_owned())
                    });
                    icon_sig.set(next);
                    sync_to_workbench();
                },
            ))
        },
    );

    let swatches_row =
        StackColor::ALL
            .into_iter()
            .fold(view().flex_row().flex_wrap().gap_2(), |row, swatch| {
                row.child(color_swatch_toggle(
                    swatch,
                    move || color_sig.get() == swatch,
                    move || {
                        color_sig.set(swatch);
                        sync_to_workbench();
                    },
                ))
            });

    let card = view()
        .w(px(440.0))
        .rounded(px(12.0))
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .p_4()
        .gap_3()
        .flex_col()
        .child(
            text("Edit Workspace")
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().popover_foreground),
        )
        .child(name_field)
        .child(
            text("Workspace Icon (click active emoji to reset to vector icon)")
                .text_size(px(12.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(icons_row)
        .child(
            text("Accent Color")
                .text_size(px(12.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(swatches_row)
        .child(view().h(px(1.0)).w_full().bg(move || theme().border))
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(dialog_button(
                    "Move Earlier",
                    DialogButtonTone::Secondary,
                    move || {
                        wb.update(|w| {
                            w.shift_workspace(ws_id, -1);
                        });
                    },
                ))
                .child(dialog_button(
                    "Move Later",
                    DialogButtonTone::Secondary,
                    move || {
                        wb.update(|w| {
                            w.shift_workspace(ws_id, 1);
                        });
                    },
                ))
                .child(view().flex_1().min_w(px(8.0)))
                .child(when(
                    move || wb.with(|w| w.workspaces.len() > 1),
                    move || {
                        dialog_button("Delete", DialogButtonTone::Destructive, move || {
                            dialog_state.set(WorkspaceDialogState::Delete(ws_id));
                        })
                    },
                ))
                .child(dialog_button("Done", DialogButtonTone::Primary, on_close)),
        );

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.30))
        .items_center()
        .justify_center()
        .child(dismiss_backdrop(on_close))
        .child(card)
}

fn delete_workspace_overlay(
    wb: Signal<WorkbenchState>,
    ws_id: WorkspaceId,
    on_delete_workspace: impl Fn(WorkspaceId, bool) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let (name, count, neighbour) = wb.with_untracked(|w| {
        let ws_name = w.workspaces.iter().find(|ws| ws.id == ws_id).map_or_else(
            || "Workspace".to_owned(),
            |ws| display_workspace_name(&ws.name),
        );
        let tab_count = w.workspace_tab_count(ws_id);
        let neighbour_name = w.neighbour_workspace(ws_id).map_or_else(
            || "Default Workspace".to_owned(),
            |ws| display_workspace_name(&ws.name),
        );
        (ws_name, tab_count, neighbour_name)
    });

    let heading_text = format!("Delete Workspace \"{name}\"?");
    let hint_text = if count == 0 {
        "This workspace has no open tabs.".to_owned()
    } else if count == 1 {
        format!(
            "Should its 1 tab move to \"{neighbour}\", or close and move to Recently Closed Trash?"
        )
    } else {
        format!(
            "Should its {count} tabs move to \"{neighbour}\", or close and move to Recently Closed Trash?"
        )
    };

    let actions_row = if count == 0 {
        view()
            .flex_row()
            .gap_2()
            .justify_end()
            .child(dialog_button(
                "Cancel",
                DialogButtonTone::Secondary,
                on_close,
            ))
            .child(dialog_button(
                "Delete Workspace",
                DialogButtonTone::Destructive,
                move || {
                    on_close();
                    on_delete_workspace(ws_id, false);
                },
            ))
    } else {
        view()
            .flex_row()
            .gap_2()
            .justify_end()
            .child(dialog_button(
                "Cancel",
                DialogButtonTone::Secondary,
                on_close,
            ))
            .child(dialog_button(
                "Move Tabs",
                DialogButtonTone::Secondary,
                move || {
                    on_close();
                    on_delete_workspace(ws_id, true);
                },
            ))
            .child(dialog_button(
                "Close Tabs",
                DialogButtonTone::Destructive,
                move || {
                    on_close();
                    on_delete_workspace(ws_id, false);
                },
            ))
    };

    let card = view()
        .w(px(410.0))
        .rounded(px(12.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .p_4()
        .gap_3()
        .flex_col()
        .child(
            text(heading_text)
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().popover_foreground),
        )
        .child(
            text(hint_text)
                .text_size(px(13.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(actions_row);

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.30))
        .items_center()
        .justify_center()
        .child(dismiss_backdrop(on_close))
        .child(card)
}

fn emoji_toggle_button(
    emoji: &'static str,
    chosen: impl Fn() -> bool + 'static,
    on_pick: impl Fn() + 'static,
) -> impl IntoElement {
    toggle()
        .pressed(chosen)
        .accessibility_label(format!("Workspace icon {emoji}"))
        .on_change(move |_: &bool| on_pick())
        .cursor(Cursor::Pointer)
        .size(px(32.0))
        .rounded(px(8.0))
        .items_center()
        .justify_center()
        .border_2()
        .border_color(move || theme().popover)
        .hover(|s| s.bg(move || theme().muted))
        .pressed_style(|s| s.border_color(move || theme().foreground))
        .focus_visible(|s| s.border_color(move || theme().ring))
        .child(text(emoji).text_size(px(16.0)))
}

fn color_swatch_toggle(
    swatch: StackColor,
    chosen: impl Fn() -> bool + 'static,
    on_pick: impl Fn() + 'static,
) -> impl IntoElement {
    let hex_str = format!("#{:06x}", swatch.hex());
    let fill = Hsla::parse_hex(&hex_str).expect("built-in StackColor hex is valid");
    toggle()
        .pressed(chosen)
        .accessibility_label(format!("Accent color {}", swatch.name()))
        .on_change(move |_: &bool| on_pick())
        .cursor(Cursor::Pointer)
        .size(px(28.0))
        .rounded_full()
        .bg(fill)
        .border_2()
        .border_color(move || theme().popover)
        .hover(|s| {
            s.opacity(0.88)
                .border_color(move || theme().foreground.opacity(0.65))
        })
        .active(|s| s.opacity(0.80))
        .pressed_style(|s| s.border_color(move || theme().foreground))
        .focus_visible(|s| s.border_color(move || theme().ring))
}

fn dialog_button(
    label: &'static str,
    tone: DialogButtonTone,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let variant = match tone {
        DialogButtonTone::Primary => ButtonVariant::Primary,
        DialogButtonTone::Secondary => ButtonVariant::Secondary,
        DialogButtonTone::Destructive => ButtonVariant::Danger,
    };
    action_button(label, variant, on_press)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn vertical_drag_steps_require_threshold_and_preserve_sign() {
        assert_eq!(compute_vertical_drag_steps(0.0, 52.0), 0);
        assert_eq!(compute_vertical_drag_steps(20.0, 52.0), 0);
        assert_eq!(compute_vertical_drag_steps(30.0, 52.0), 1);
        assert_eq!(compute_vertical_drag_steps(-30.0, 52.0), -1);
        assert_eq!(compute_vertical_drag_steps(90.0, 52.0), 2);
        assert_eq!(compute_vertical_drag_steps(-90.0, 52.0), -2);
        assert_eq!(compute_vertical_drag_steps(40.0, 0.0), 0);
    }

    #[test]
    fn auto_icon_index_is_deterministic_and_well_distributed() {
        assert_eq!(
            auto_icon_index(WorkspaceId(1)),
            auto_icon_index(WorkspaceId(1))
        );
        let indices: Vec<usize> = (1_u64..=10)
            .map(|n| auto_icon_index(WorkspaceId(n)))
            .collect();
        assert!(indices.iter().all(|&i| i < WS_AUTO_SVGS.len()));
        let distinct: HashSet<usize> = indices.into_iter().collect();
        assert!(
            distinct.len() >= 8,
            "expected broad spread across 10 Phosphor icons, got {} distinct",
            distinct.len()
        );

        assert!(layers_icon_src().starts_with("data:image/svg+xml;base64,"));
        assert!(check_icon_src().starts_with("data:image/svg+xml;base64,"));
        for n in 1_u64..=10 {
            assert!(auto_icon_src(WorkspaceId(n)).starts_with("data:image/svg+xml;base64,"));
        }
    }
}
