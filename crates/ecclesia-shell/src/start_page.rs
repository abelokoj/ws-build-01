//! Unified Start Page / Dashboard (`DESIGN.md` §3) featuring a centered LazyVim-inspired
//! `ANSI Shadow` block-art hero banner (`ECCLESIA EDITOR`), quick-action shortcut list,
//! Ecclesia Workspaces speed-dial cards, and built-in engine highlights.

use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::controls::{ButtonVariant, action_button, keycap, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::workbench::{WorkbenchState, WorkspaceId};
use crate::workspace_dropdown::workspace_icon_view;

/// LazyVim-style `ANSI Shadow` block-art hero banner for **ECCLESIA EDITOR** (every row is
/// exactly 107 Unicode columns so solid `█` strokes and `╗ ╝ ╚ ╔ ═ ║` 3D shadows align cleanly).
const ECCLESIA_ASCII_BANNER: [&str; 6] = [
    "███████╗ ██████╗ ██████╗██╗     ███████╗███████╗██╗ █████╗    ███████╗██████╗ ██╗████████╗ ██████╗ ██████╗ ",
    "██╔════╝██╔════╝██╔════╝██║     ██╔════╝██╔════╝██║██╔══██╗   ██╔════╝██╔══██╗██║╚══██╔══╝██╔═══██╗██╔══██╗",
    "█████╗  ██║     ██║     ██║     █████╗  ███████╗██║███████║   █████╗  ██║  ██║██║   ██║   ██║   ██║██████╔╝",
    "██╔══╝  ██║     ██║     ██║     ██╔══╝  ╚════██║██║██╔══██║   ██╔══╝  ██║  ██║██║   ██║   ██║   ██║██╔══██╗",
    "███████╗╚██████╗╚██████╗███████╗███████╗███████║██║██║  ██║   ███████╗██████╔╝██║   ██║   ╚██████╔╝██║  ██║",
    "╚══════╝ ╚═════╝ ╚═════╝╚══════╝╚══════╝╚══════╝╚═╝╚═╝  ╚═╝   ╚══════╝╚═════╝ ╚═╝   ╚═╝    ╚═════╝ ╚═╝  ╚═╝",
];

/// Renders the calm, clean Unified Start Page / Speed-Dial Dashboard when the Home tab is active.
pub(crate) fn start_page_view(
    wb: Signal<WorkbenchState>,
    app_icon_style: Signal<AppIconStyle>,
    on_switch_ws: impl Fn(WorkspaceId) + Copy + 'static,
    on_command: impl Fn(CommandId) + Copy + 'static,
    on_close_home: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let mut banner_col = view().flex_col().items_center().gap(px(0.0));
    for line in ECCLESIA_ASCII_BANNER {
        banner_col = banner_col.child(
            text(line)
                .font_family(DEFAULT_CODE_FONT_STACK)
                .text_size(px(10.5))
                .line_height(px(11.0))
                .text_color(move || theme().primary),
        );
    }

    scroll().smooth_wheel(true).flex_1().child(
        view()
            .flex_col()
            .p_6()
            .gap_5()
            .bg(move || theme().background)
            // Top bar with subtle title + Return to Editor action
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        image(move || app_icon_style.get().data_uri())
                            .w(px(20.0))
                            .h(px(20.0))
                            .object_fit(ResizeMode::Contain),
                    )
                    .child(
                        text("Ecclesia Editor")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text("| Local-First | 597 Languages | Native Typst | Buffer Notes")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                            .min_w(px(0.0))
                            .flex_shrink(1.0),
                    )
                    .child(view().flex_1())
                    .child(
                        view().flex_shrink(0.0).child(action_button(
                            "Return to Editor",
                            ButtonVariant::Primary,
                            on_close_home,
                        )),
                    ),
            )
            // Centered LazyVim-style ANSI Shadow Hero Banner + Menu
            .child(
                view()
                    .w_full()
                    .py(px(18.0))
                    .px(px(16.0))
                    .rounded(px(12.0))
                    .bg(move || theme().sidebar)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .child(banner_col)
                    .child(
                        text("⚡ Pure Rust | Native GPU Chrome | VS Code + LazyVim + Tinymist Studio")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    // LazyVim-style centered vertical shortcut menu
                    .child(
                        view()
                            .w(px(420.0))
                            .flex_col()
                            .gap_1()
                            .child(dashboard_menu_row(
                                Icon::FileText,
                                "Open File from Disk...",
                                "Ctrl+O",
                                move || {
                                    on_close_home();
                                    on_command(CommandId::OpenFileFromDisk);
                                },
                            ))
                            .child(dashboard_menu_row(
                                Icon::Folder,
                                "Open Folder in Sidebar...",
                                "Ctrl+K O",
                                move || {
                                    on_close_home();
                                    on_command(CommandId::OpenFolderFromDisk);
                                },
                            ))
                            .child(dashboard_menu_row(
                                Icon::Plus,
                                "+ New Persistent Buffer Note",
                                "Ctrl+N",
                                move || {
                                    on_close_home();
                                    on_command(CommandId::NewBufferNote);
                                },
                            ))
                            .child(dashboard_menu_row(
                                Icon::BookOpen,
                                "Open Typst Studio & Live Preview",
                                "Ctrl+Shift+X",
                                move || {
                                    on_close_home();
                                    on_command(CommandId::RunChainTypstFocus);
                                },
                            ))
                            .child(dashboard_menu_row(
                                Icon::Zap,
                                "Quick Commands (F2)",
                                "Ctrl+Shift+P",
                                move || on_command(CommandId::ToggleQuickCommands),
                            ))
                            .child(dashboard_menu_row(
                                Icon::Settings,
                                "Appearance, Themes (Dracula / Material) & Paths",
                                "Ctrl+,",
                                move || on_command(CommandId::ToggleSettingsModal),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(action_button(
                                "+ New Workspace",
                                ButtonVariant::Ghost,
                                move || on_command(CommandId::NewWorkspace),
                            ))
                            .child(action_button(
                                "Cycle Theme (Ctrl+K T)",
                                ButtonVariant::Ghost,
                                move || on_command(CommandId::CycleThemeFamily),
                            )),
                    ),
            )
            // Workspaces Grid (Ecclesia Speed Dial cards)
            .child(
                view()
                    .flex_col()
                    .gap_2()
                    .child(
                        text("ECCLESIA WORKSPACES")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(view().flex_row().flex_wrap().gap_3().child(each(
                        move || wb.with(|s| s.workspaces.clone()),
                        |ws| ws.id,
                        move |ws_sig, _idx| {
                            let ws_id = ws_sig.get_untracked().id;
                            button()
                                .on_press(move || {
                                    on_switch_ws(ws_id);
                                    on_close_home();
                                })
                                .w(px(220.0))
                                .p_3()
                                .rounded(px(10.0))
                                .flex_col()
                                .items_start()
                                .gap_2()
                                .bg(move || theme().sidebar)
                                .border_1()
                                .border_color(move || theme().border)
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(dynamic(move || {
                                            let custom = ws_sig.with(|w| w.custom_icon.clone());
                                            workspace_icon_view(ws_id, custom, 16.0, move || {
                                                theme().foreground
                                            })
                                        }))
                                        .child(pill_badge(move || ws_sig.get().badge))
                                        .child(
                                            text(move || ws_sig.get().name)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    text(move || {
                                        let count = wb.with(|s| s.workspace_tab_count(ws_id));
                                        let layout = ws_sig.get().tile_layout.label();
                                        format!("{count} tab(s) | {layout}")
                                    })
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                                )
                        },
                    ))),
            )
            // Built-In Engines Overview Cards
            .child(
                view()
                    .flex_col()
                    .gap_2()
                    .child(
                        text("BATTERIES INCLUDED IN CORE")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_3()
                            .child(feature_card(
                                "597 Pygments Languages",
                                "Incremental line-resumable syntax highlighting, 49 styles, 14 export formatters, and syntax-aware prose word count.",
                            ))
                            .child(feature_card(
                                "Native Typst + Tinymist",
                                "Persistent warm watch preview (~22ms), 340-symbol catalog, live tinymist lsp completions, PDF/UA-1 & PDF/A export, and Dark Mode.",
                            ))
                            .child(feature_card(
                                "VS Code + LazyVim + Notepad++",
                                "100% VS Code default keys, instant Vim/LazyVim modal switch, Buffer Notes WAL+FTS5, drag-and-drop files & folders, Dracula & Material themes.",
                            )),
                    ),
            ),
    )
}

fn dashboard_menu_row(
    icon: Icon,
    label: &'static str,
    shortcut: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .w_full()
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .flex_row()
        .items_center()
        .justify_start()
        .gap_2()
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .child(icon_view(icon, 14.0))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_left()
                .text_color(move || theme().foreground),
        )
        .child(view().flex_1())
        .child(keycap(shortcut))
}

fn feature_card(title: &'static str, body: &'static str) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .p_3()
        .gap_1()
        .rounded(px(10.0))
        .bg(move || theme().sidebar)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .child(
            text(title)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(body)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazyvim_ansi_shadow_banner_rows_are_identically_aligned() {
        let first_width = ECCLESIA_ASCII_BANNER[0].chars().count();
        assert_eq!(first_width, 107);
        for (idx, row) in ECCLESIA_ASCII_BANNER.iter().enumerate() {
            assert_eq!(
                row.chars().count(),
                first_width,
                "banner row {idx} width mismatch"
            );
        }
    }
}
