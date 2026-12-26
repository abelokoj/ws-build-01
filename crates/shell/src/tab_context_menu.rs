#![forbid(unsafe_code)]
//! File Tab right-click context menu (`nsh_base::context_menu()` + cascading
//! `submenu()`s) attached to every open tab in the primary tab strip and Two-Level stack sub-row.
//!
//! Covers file-tab right-click actions natively in Ecclesia Editor:
//! - **Dirty File Actions:** Save, Save As..., Discard Unsaved Changes
//! - **File & Path Inspection:** File Properties & Stats, Show in File Explorer, Copy File Path,
//!   Copy File Name
//! - **Split, Preview & Cloning:** Open Preview to the Side, Open in Split (`Split Vertically`,
//!   `Split Horizontally`, `Tile in 2x2 Grid`, `Untile Panes`), Duplicate Tab
//! - **Workspace, Pin & Color:** Move to Workspace (all other workspaces + Move to New Workspace),
//!   Pin Tab / Unpin Tab, Change Tab Color (`Default` + 8 `StackColor` swatches with live indicator)
//! - **Tab Closing:** Close Tab, Close Other Tabs, Close Tabs to the Right, Close Tabs to the Left,
//!   Close All Tabs
//! - **Tab Group & Trash:** Save Tab Group Snapshot, Restore Closed Tab

use ecclesia_ui::icons::{Icon, icon_view_tinted};
use nsh_base::{
    MenuItemElement, SubmenuElement, context_menu, menu_item, menu_separator, submenu, theme,
};
use nsh_core::color::rgb;
use nsh_core::prelude::*;

use crate::workbench::{StackColor, TabId, TabKind, TileLayout, WorkbenchState, WorkspaceId};

/// Discrete action emitted when the user selects an item in a tab's right-click context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileTabMenuAction {
    /// Save `tab_id` in place (`Ctrl+S`, falling back to Save As when untitled).
    Save(TabId),
    /// Activate `tab_id` and open Save As (`Ctrl+Shift+S`).
    SaveAs(TabId),
    /// Reload `tab_id` from disk (or reset dirty flag) discarding unsaved edits.
    DiscardChanges(TabId),
    /// Open inline rename for `tab_id` (works for workspace files, scratch files, untitled tabs, and Buffer Notes).
    Rename(TabId),
    /// Activate `tab_id` and open Document Properties, Path & Word Count summary.
    Properties(TabId),
    /// Reveal `tab_id`'s backing file in Windows Explorer / Finder / OS file manager.
    ShowInFolder(TabId),
    /// Copy `tab_id`'s full file path (or tab title when untitled) to the system clipboard.
    CopyFilePath(TabId),
    /// Copy `tab_id`'s filename / tab title to the system clipboard.
    CopyFileName(TabId),
    /// Activate `tab_id` and open its live Typst / Markdown Preview to the side (`Ctrl+K V`).
    OpenPreviewToSide(TabId),
    /// Activate `tab_id` and tile the workspace in `TileLayout` (`Vertical`, `Horizontal`, `Grid`, or `Single`).
    SetSplitLayout(TabId, TileLayout),
    /// Clone `tab_id` into a new tab right alongside it.
    DuplicateTab(TabId),
    /// Move `tab_id` into existing workspace `WorkspaceId`.
    MoveToWorkspace(TabId, WorkspaceId),
    /// Create a new workspace, move `tab_id` into it, and switch to it.
    MoveToNewWorkspace(TabId),
    /// Toggle pin / unpin on `tab_id`.
    TogglePin(TabId),
    /// Set or clear `tab_id`'s custom tab accent color swatch.
    SetTabColor(TabId, Option<StackColor>),
    /// Close `tab_id` (if unpinned).
    CloseTab(TabId),
    /// Close all other unpinned tabs in `tab_id`'s workspace.
    CloseOthers(TabId),
    /// Close all unpinned tabs to the right of `tab_id`.
    CloseToRight(TabId),
    /// Close all unpinned tabs to the left of `tab_id`.
    CloseToLeft(TabId),
    /// Close all unpinned tabs in `tab_id`'s workspace.
    CloseAll(TabId),
    /// Save a named session / tab-group snapshot of the current workbench.
    SaveTabGroupSnapshot,
    /// Restore the most recently closed tab or stack from Trash (`Ctrl+Shift+T`).
    RestoreClosedTab,
}

/// Converts a [`StackColor`] into an NSH [`Hsla`] swatch fill.
#[must_use]
pub(crate) fn stack_color_hsla(color: StackColor) -> Hsla {
    Hsla::from(rgb(color.hex()))
}

/// Reveals `path` inside the native OS file manager (`explorer.exe /select,` on Windows,
/// `open -R` on macOS, `xdg-open <parent>` on Linux).
pub(crate) fn reveal_path_in_os_file_manager(path: &std::path::Path) -> bool {
    if !path.exists() {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .is_ok()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .is_ok()
    }
}

/// Wraps a rendered tab `trigger` element in a cascading `context_menu()`.
pub(crate) fn attach_file_tab_context_menu(
    wb: Signal<WorkbenchState>,
    tab_id: TabId,
    trigger: impl IntoElement,
    on_action: impl Fn(FileTabMenuAction) + Copy + 'static,
) -> impl IntoElement {
    let is_dirty = move || wb.with(|w| w.tab_by_id(tab_id).is_some_and(|t| t.dirty));
    let is_pinned = move || wb.with(|w| w.tab_by_id(tab_id).is_some_and(|t| t.pinned));
    let has_disk_path = move || {
        wb.with(|w| {
            w.tab_by_id(tab_id).is_some_and(|t| match &t.kind {
                TabKind::File { path: Some(p) } => !p.trim().is_empty(),
                TabKind::DirectoryBuffer { dir_path } => !dir_path.trim().is_empty(),
                _ => false,
            })
        })
    };
    let supports_preview = move || {
        wb.with(|w| {
            w.tab_by_id(tab_id).is_some_and(|t| {
                let lang = t.language.to_ascii_lowercase();
                let title = t.title.to_ascii_lowercase();
                lang == "typst"
                    || lang == "markdown"
                    || title.ends_with(".typ")
                    || title.ends_with(".md")
            })
        })
    };
    let tab_color = move || wb.with(|w| w.tab_by_id(tab_id).and_then(|t| t.tab_color));

    context_menu()
        .trigger(trigger)
        .popup_class(
            "p-1.5 rounded-xl border border-border bg-popover shadow-lg transition-opacity duration-120 ease-out motion-reduce:transition-none",
        )
        .popup_starting_class("opacity-0")
        .popup_ending_class("opacity-0")
        .popup_style(|s| s.min_w(px(244.0)).max_w(px(320.0)))
        // 1. Dirty-file actions (Save / Save As / Discard Unsaved Changes)
        .child(when(is_dirty, move || {
            view()
                .flex_col()
                .child(tab_menu_item("Save", "Ctrl+S", move || {
                    on_action(FileTabMenuAction::Save(tab_id));
                }))
                .child(tab_menu_item("Save As...", "Ctrl+Shift+S", move || {
                    on_action(FileTabMenuAction::SaveAs(tab_id));
                }))
                .child(tab_menu_item_destructive(
                    "Discard Unsaved Changes",
                    "",
                    move || {
                        on_action(FileTabMenuAction::DiscardChanges(tab_id));
                    },
                ))
                .child(tab_menu_separator())
        }))
        // 2. Rename, Properties, Show in Folder & Copy Path
        .child(tab_menu_item("Rename...", "", move || {
            on_action(FileTabMenuAction::Rename(tab_id));
        }))
        .child(tab_menu_item("Properties & File Stats", "", move || {
            on_action(FileTabMenuAction::Properties(tab_id));
        }))
        .child(
            tab_menu_item("Show in File Explorer", "", move || {
                on_action(FileTabMenuAction::ShowInFolder(tab_id));
            })
            .disabled(move || !has_disk_path()),
        )
        .child(tab_menu_item("Copy File Path", "Ctrl+K L", move || {
            on_action(FileTabMenuAction::CopyFilePath(tab_id));
        }))
        .child(tab_menu_item("Copy File Name", "", move || {
            on_action(FileTabMenuAction::CopyFileName(tab_id));
        }))
        // 3. Preview, Open in Split & Duplicate
        .child(when(supports_preview, move || {
            tab_menu_item("Open Preview to the Side", "Ctrl+K V", move || {
                on_action(FileTabMenuAction::OpenPreviewToSide(tab_id));
            })
        }))
        .child(open_in_split_submenu(wb, tab_id, on_action))
        .child(tab_menu_item("Duplicate Tab", "", move || {
            on_action(FileTabMenuAction::DuplicateTab(tab_id));
        }))
        // 4. Move to Workspace, Pin / Unpin & Change Tab Color
        .child(move_to_workspace_submenu(wb, tab_id, on_action))
        .child(tab_menu_item_reactive(
            move || {
                if is_pinned() {
                    "Unpin Tab".to_owned()
                } else {
                    "Pin Tab".to_owned()
                }
            },
            move || on_action(FileTabMenuAction::TogglePin(tab_id)),
        ))
        .child(tab_color_submenu(tab_id, tab_color, on_action))
        .child(tab_menu_separator())
        // 5. Close Tab / Close Others / Close Right / Close Left / Close All
        .child(
            tab_menu_item("Close Tab", "Ctrl+W", move || {
                on_action(FileTabMenuAction::CloseTab(tab_id));
            })
            .disabled(is_pinned),
        )
        .child(
            tab_menu_item("Close Other Tabs", "", move || {
                on_action(FileTabMenuAction::CloseOthers(tab_id));
            })
            .disabled(move || !wb.with(|w| w.can_close_others(tab_id))),
        )
        .child(
            tab_menu_item("Close Tabs to the Right", "", move || {
                on_action(FileTabMenuAction::CloseToRight(tab_id));
            })
            .disabled(move || !wb.with(|w| w.can_close_right(tab_id))),
        )
        .child(
            tab_menu_item("Close Tabs to the Left", "", move || {
                on_action(FileTabMenuAction::CloseToLeft(tab_id));
            })
            .disabled(move || !wb.with(|w| w.can_close_left(tab_id))),
        )
        .child(
            tab_menu_item("Close All Tabs", "Ctrl+Shift+W", move || {
                on_action(FileTabMenuAction::CloseAll(tab_id));
            })
            .disabled(move || {
                wb.with(|w| {
                    let Some(ws_id) = w.tab_by_id(tab_id).map(|t| t.workspace_id) else {
                        return true;
                    };
                    !w.tabs.iter().any(|t| t.workspace_id == ws_id && !t.pinned)
                })
            }),
        )
        .child(tab_menu_separator())
        // 6. Save & Restore Tab Group
        .child(tab_menu_item(
            "Save Tab Group Snapshot",
            "Ctrl+K S",
            move || {
                on_action(FileTabMenuAction::SaveTabGroupSnapshot);
            },
        ))
        .child(
            tab_menu_item("Restore Closed Tab", "Ctrl+Shift+T", move || {
                on_action(FileTabMenuAction::RestoreClosedTab);
            })
            .disabled(move || wb.with(|w| w.closed_trash.is_empty())),
        )
}

fn tab_menu_separator() -> impl IntoElement {
    menu_separator()
        .h(px(1.0))
        .my(px(4.0))
        .bg(move || theme().border)
}

fn tab_menu_item(
    label: &'static str,
    shortcut: &'static str,
    select: impl Fn() + 'static,
) -> MenuItemElement {
    tab_menu_item_styled(label, shortcut, false, select)
}

fn tab_menu_item_destructive(
    label: &'static str,
    shortcut: &'static str,
    select: impl Fn() + 'static,
) -> MenuItemElement {
    tab_menu_item_styled(label, shortcut, true, select).destructive(true)
}

fn tab_menu_item_styled(
    label: &'static str,
    shortcut: &'static str,
    is_destructive: bool,
    select: impl Fn() + 'static,
) -> MenuItemElement {
    menu_item()
        .on_select(select)
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .flex_row()
        .items_center()
        .gap_3()
        .min_h(px(30.0))
        .py(px(5.0))
        .px_2p5()
        .rounded(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .flex_auto()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.5))
                .text_color(move || {
                    if is_destructive {
                        theme().destructive
                    } else {
                        theme().popover_foreground
                    }
                }),
        )
        .child(when(
            move || !shortcut.is_empty(),
            move || {
                text(shortcut)
                    .flex_shrink(0.0)
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

fn tab_menu_item_reactive(
    label: impl Fn() -> String + Copy + 'static,
    select: impl Fn() + 'static,
) -> MenuItemElement {
    menu_item()
        .on_select(select)
        .accessibility_label(move || Some(SharedString::from(label())))
        .cursor(Cursor::Pointer)
        .flex_row()
        .items_center()
        .gap_3()
        .min_h(px(30.0))
        .py(px(5.0))
        .px_2p5()
        .rounded(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .flex_auto()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.5))
                .text_color(move || theme().popover_foreground),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmenuArrow {
    Right,
    Left,
}

fn submenu_row(label: &'static str, arrow: SubmenuArrow) -> impl IntoElement {
    let base = view()
        .cursor(Cursor::Pointer)
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(px(30.0))
        .py(px(5.0))
        .px_2p5()
        .rounded(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent));
    let label_el = text(label)
        .flex_auto()
        .min_w(px(0.0))
        .truncate()
        .text_size(px(12.5))
        .text_color(move || theme().popover_foreground);

    match arrow {
        SubmenuArrow::Left => base
            .child(
                view()
                    .flex_shrink(0.0)
                    .items_center()
                    .justify_center()
                    .child(icon_view_tinted(Icon::ChevronLeft, 13.0, move || {
                        theme().muted_foreground
                    })),
            )
            .child(label_el),
        SubmenuArrow::Right => base.child(label_el).child(
            view()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .child(icon_view_tinted(Icon::ChevronRight, 13.0, move || {
                    theme().muted_foreground
                })),
        ),
    }
}

fn open_in_split_submenu(
    wb: Signal<WorkbenchState>,
    tab_id: TabId,
    on_action: impl Fn(FileTabMenuAction) + Copy + 'static,
) -> SubmenuElement {
    let is_split = move || {
        wb.with(|w| {
            w.current_workspace()
                .is_some_and(|ws| ws.tile_layout != TileLayout::Single)
        })
    };
    submenu()
        .offset(px(2.0))
        .trigger(submenu_row("Open in Split", SubmenuArrow::Right))
        .back(submenu_row("Back", SubmenuArrow::Left))
        .child(tab_menu_item(
            "Split Vertically (Side by Side)",
            "",
            move || {
                on_action(FileTabMenuAction::SetSplitLayout(
                    tab_id,
                    TileLayout::Vertical,
                ));
            },
        ))
        .child(tab_menu_item(
            "Split Horizontally (Stacked)",
            "",
            move || {
                on_action(FileTabMenuAction::SetSplitLayout(
                    tab_id,
                    TileLayout::Horizontal,
                ));
            },
        ))
        .child(tab_menu_item("Tile in 2x2 Grid", "", move || {
            on_action(FileTabMenuAction::SetSplitLayout(tab_id, TileLayout::Grid));
        }))
        .child(when(is_split, move || {
            view()
                .flex_col()
                .child(tab_menu_separator())
                .child(tab_menu_item("Untile Panes (Single View)", "", move || {
                    on_action(FileTabMenuAction::SetSplitLayout(
                        tab_id,
                        TileLayout::Single,
                    ));
                }))
        }))
}

fn move_to_workspace_submenu(
    wb: Signal<WorkbenchState>,
    tab_id: TabId,
    on_action: impl Fn(FileTabMenuAction) + Copy + 'static,
) -> SubmenuElement {
    let other_workspaces = move || {
        wb.with(|w| {
            let owner = w
                .tab_by_id(tab_id)
                .map_or(w.active_workspace, |t| t.workspace_id);
            w.workspaces
                .iter()
                .filter(|ws| ws.id != owner)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let has_others = move || !other_workspaces().is_empty();

    submenu()
        .offset(px(2.0))
        .trigger(submenu_row("Move to Workspace", SubmenuArrow::Right))
        .back(submenu_row("Back", SubmenuArrow::Left))
        .child(each(
            other_workspaces,
            |ws| ws.id,
            move |ws_sig, _| {
                let target_id = ws_sig.with_untracked(|w| w.id);
                let fill = move || stack_color_hsla(ws_sig.with(|w| w.color));
                menu_item()
                    .on_select(move || {
                        on_action(FileTabMenuAction::MoveToWorkspace(tab_id, target_id));
                    })
                    .accessibility_label(move || {
                        Some(SharedString::from(ws_sig.with(|w| w.name.clone())))
                    })
                    .cursor(Cursor::Pointer)
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_h(px(30.0))
                    .py(px(5.0))
                    .px_2p5()
                    .rounded(px(6.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .focus(|s| s.bg(move || theme().accent))
                    .child(
                        view()
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded(px(5.0))
                            .flex_shrink(0.0)
                            .bg(fill),
                    )
                    .child(
                        text(move || ws_sig.with(|w| w.name.clone()))
                            .flex_auto()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(move || theme().popover_foreground),
                    )
            },
        ))
        .child(when(
            move || !has_others(),
            move || tab_menu_item("No Other Workspaces", "", || {}).disabled(true),
        ))
        .child(tab_menu_separator())
        .child(tab_menu_item("Move to New Workspace", "", move || {
            on_action(FileTabMenuAction::MoveToNewWorkspace(tab_id));
        }))
}

fn tab_color_submenu(
    tab_id: TabId,
    current: impl Fn() -> Option<StackColor> + Copy + 'static,
    on_action: impl Fn(FileTabMenuAction) + Copy + 'static,
) -> SubmenuElement {
    let base = submenu()
        .offset(px(2.0))
        .trigger(submenu_row("Change Tab Color", SubmenuArrow::Right))
        .back(submenu_row("Back", SubmenuArrow::Left));

    Some(None)
        .into_iter()
        .chain(StackColor::ALL.into_iter().map(Some))
        .fold(base, |menu, choice| {
            let label = match choice {
                Some(c) => c.name(),
                None => "Default",
            };
            let dot = view()
                .w(px(12.0))
                .h(px(12.0))
                .flex_shrink(0.0)
                .rounded(px(6.0))
                .border_1()
                .border_color(move || theme().border);
            let dot = match choice {
                Some(c) => {
                    let fill = stack_color_hsla(c);
                    dot.bg(move || fill)
                }
                None => dot,
            };
            menu.child(
                menu_item()
                    .on_select(move || on_action(FileTabMenuAction::SetTabColor(tab_id, choice)))
                    .accessibility_label(label)
                    .checked(move || Some(current() == choice))
                    .cursor(Cursor::Pointer)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .min_h(px(30.0))
                    .py(px(5.0))
                    .px_2p5()
                    .rounded(px(6.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .focus(|s| s.bg(move || theme().accent))
                    .child(dot)
                    .child(
                        text(label)
                            .flex_auto()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(move || theme().popover_foreground),
                    )
                    .child(
                        view()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink(0.0)
                            .items_center()
                            .justify_center()
                            .child(when(
                                move || current() == choice,
                                move || {
                                    icon_view_tinted(Icon::Check, 13.0, move || theme().primary)
                                },
                            )),
                    ),
            )
        })
}
