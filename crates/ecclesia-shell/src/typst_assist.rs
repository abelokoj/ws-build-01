//! VS Code-style Typst Autocomplete and Command Documentation & Help Popup.
//!
//! Merges live completions and hover documentation from the background `tinymist lsp` server with
//! Ecclesia's instant offline Typst command catalog (`ecclesia_typst::complete_typst_prefix`).

use std::collections::HashSet;

use ecclesia_typst::{
    LspCompletionItem, LspHoverInfo, TypstDocEntry, complete_typst_prefix, typst_command_catalog,
};
use ecclesia_ui::controls::{ButtonVariant, action_button, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Maximum offline catalog completions merged alongside live `tinymist lsp` items.
const MAX_OFFLINE_COMPLETIONS: usize = 14;

/// Reactive state controlling the Typst Autocomplete & Command Documentation popup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TypstAssistState {
    /// Whether the popup is currently open.
    pub open: bool,
    /// Active filter prefix used for completion matching.
    pub query: String,
    /// Zero-based index of the currently selected completion item.
    pub selected_index: usize,
    /// Live completion items received from background `tinymist lsp`.
    pub lsp_items: Vec<LspCompletionItem>,
    /// Live hover documentation received from background `tinymist lsp`, if present.
    pub lsp_hover: Option<LspHoverInfo>,
}

/// Normalized completion + documentation row merging live LSP and offline catalog entries.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MergedAssistItem {
    label: String,
    kind_pill: String,
    category_label: String,
    source_label: &'static str,
    signature: String,
    summary: String,
    details: String,
    example: String,
    insert_text: String,
}

impl MergedAssistItem {
    fn from_lsp(item: &LspCompletionItem) -> Self {
        let insert_text = if item.insert_text.is_empty() {
            item.label.clone()
        } else {
            item.insert_text.clone()
        };
        let signature = item
            .detail
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(item.label.as_str())
            .to_owned();
        let summary = item
            .documentation
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Completion provided live by background Tinymist LSP.")
            .to_owned();
        let category_label = if item.kind.is_empty() {
            "LSP".to_owned()
        } else {
            item.kind.clone()
        };
        Self {
            label: item.label.clone(),
            kind_pill: "lsp".to_owned(),
            category_label,
            source_label: "Tinymist LSP",
            signature,
            summary,
            details: String::new(),
            example: insert_text.clone(),
            insert_text,
        }
    }

    fn from_doc(entry: &TypstDocEntry) -> Self {
        let insert_text = if entry.insert_text.is_empty() {
            entry.name.to_owned()
        } else {
            entry.insert_text.to_owned()
        };
        let kind_pill = match entry.kind {
            "Function" => "fn".to_owned(),
            "Keyword" => "kw".to_owned(),
            "Math" => "math".to_owned(),
            "Rule" => "rule".to_owned(),
            other => other.to_ascii_lowercase(),
        };
        Self {
            label: entry.name.to_owned(),
            kind_pill,
            category_label: entry.category.to_owned(),
            source_label: "Typst Reference",
            signature: entry.signature.to_owned(),
            summary: entry.summary.to_owned(),
            details: entry.details.to_owned(),
            example: entry.example.to_owned(),
            insert_text,
        }
    }
}

/// Merges deduplicated live LSP items with offline Typst command completions.
fn merge_assist_items(state: &TypstAssistState) -> Vec<MergedAssistItem> {
    let mut merged = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let query_lower = state.query.trim().to_ascii_lowercase();

    for item in &state.lsp_items {
        if !query_lower.is_empty() && !item.label.to_ascii_lowercase().contains(&query_lower) {
            continue;
        }
        let key = item.label.to_ascii_lowercase();
        if seen.insert(key) {
            merged.push(MergedAssistItem::from_lsp(item));
        }
    }

    let trimmed = state.query.trim();
    if trimmed.is_empty() {
        for entry in typst_command_catalog().iter().take(MAX_OFFLINE_COMPLETIONS) {
            let key = entry.name.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push(MergedAssistItem::from_doc(entry));
            }
        }
    } else {
        for entry in complete_typst_prefix(trimmed, MAX_OFFLINE_COMPLETIONS) {
            let key = entry.name.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push(MergedAssistItem::from_doc(entry));
            }
        }
    }

    merged
}

/// Renders the floating VS Code-style Typst Autocomplete & Command Documentation popup.
pub(crate) fn typst_assist_popup(
    assist: Signal<TypstAssistState>,
    on_insert: impl Fn(String) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let items_sig = computed(move || assist.with(merge_assist_items));

    let selected_item = computed(move || {
        let items = items_sig.get();
        if items.is_empty() {
            return None;
        }
        let idx = assist
            .with(|a| a.selected_index)
            .min(items.len().saturating_sub(1));
        items.into_iter().nth(idx)
    });

    // Keyboard navigation while the Typst Autocomplete & Command Help popup is mounted:
    // Up / Down move selection; Tab accepts the highlighted command snippet.
    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    on_key_with("down", nav_opts, move |_| {
        let count = items_sig.with_untracked(Vec::len);
        if count > 0 {
            assist.update(|a| {
                a.selected_index = (a.selected_index + 1) % count;
            });
        }
    });
    on_key_with("up", nav_opts, move |_| {
        let count = items_sig.with_untracked(Vec::len);
        if count > 0 {
            assist.update(|a| {
                a.selected_index = a.selected_index.checked_sub(1).unwrap_or(count - 1);
            });
        }
    });
    on_key_with(
        "tab",
        KeyOptions {
            repeat: false,
            ..nav_opts
        },
        move |_| {
            if let Some(item) = selected_item.get_untracked() {
                on_insert(item.insert_text);
                on_close();
            }
        },
    );

    view()
        .absolute()
        .bottom(px(40.0))
        .left_0()
        .right_0()
        .items_center()
        .child(
            view()
                .w(px(620.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .overflow_hidden()
                // Header Bar
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Code, 15.0))
                        .child(
                            text("Typst Autocomplete & Command Help")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            let q = assist.with(|a| a.query.clone());
                            if q.trim().is_empty() {
                                "All commands".to_owned()
                            } else {
                                format!("filter: {q}")
                            }
                        }))
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            format!("{} item(s)", items_sig.with(Vec::len))
                        }))
                        .child(action_button("Close", ButtonVariant::Ghost, on_close)),
                )
                // Interactive Filter Input
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(icon_view(Icon::Search, 14.0))
                        .child(
                            input()
                                .value(move || assist.with(|a| a.query.clone()))
                                .on_change(move |next: &str| {
                                    assist.update(|a| {
                                        a.query = next.to_owned();
                                        a.selected_index = 0;
                                    });
                                })
                                .on_submit(move |_: &str| {
                                    if let Some(item) = selected_item.get_untracked() {
                                        on_insert(item.insert_text);
                                        on_close();
                                    }
                                })
                                .placeholder("Filter Typst commands, functions, or math symbols...")
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .auto_focus(true)
                                .flex_1()
                                .h(px(28.0))
                                .px(px(6.0))
                                .text_xs()
                                .text_color(move || theme().foreground),
                        ),
                )
                // Two-Column Body: Left completion list + Right Command Documentation Viewer
                .child(
                    view()
                        .flex_row()
                        .h(px(280.0))
                        // Left Column: Scrollable Completion List (250px)
                        .child(
                            scroll()
                                .w(px(250.0))
                                .h_full()
                                .border_r_1()
                                .border_color(move || theme().border)
                                .child(
                                    view()
                                        .flex_col()
                                        .p_2()
                                        .gap_1()
                                        .child(when(
                                            move || items_sig.with(Vec::is_empty),
                                            move || {
                                                text("No matching Typst completions.")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground)
                                            },
                                        ))
                                        .child(each(
                                            move || {
                                                items_sig
                                                    .get()
                                                    .into_iter()
                                                    .enumerate()
                                                    .collect::<Vec<_>>()
                                            },
                                            |(idx, item)| (*idx, item.label.clone()),
                                            move |row_sig, _pos| {
                                                let (row_idx, item) = row_sig.get_untracked();
                                                let insert_on_double = item.insert_text.clone();
                                                let insert_on_btn = item.insert_text.clone();
                                                let a11y_row = format!(
                                                    "Select {} ({})",
                                                    item.label, item.kind_pill
                                                );
                                                let a11y_insert =
                                                    format!("Insert {}", item.label);

                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                let was_selected = assist.with(|a| {
                                                                    a.selected_index == row_idx
                                                                });
                                                                if was_selected {
                                                                    on_insert(
                                                                        insert_on_double.clone(),
                                                                    );
                                                                    on_close();
                                                                } else {
                                                                    assist.update(|a| {
                                                                        a.selected_index = row_idx;
                                                                    });
                                                                }
                                                            })
                                                            .accessibility_label(a11y_row)
                                                            .selected(move || {
                                                                assist.with(|a| {
                                                                    a.selected_index == row_idx
                                                                })
                                                            })
                                                            .flex_1()
                                                            .px(px(6.0))
                                                            .py(px(5.0))
                                                            .rounded(px(6.0))
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .selected_style(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .active(|s| s.opacity(0.84))
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(pill_badge(item.kind_pill))
                                                            .child(
                                                                text(item.label)
                                                                    .text_xs()
                                                                    .font_family(
                                                                        DEFAULT_CODE_FONT_STACK,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().popover_foreground
                                                                    })
                                                                    .min_w(px(0.0))
                                                                    .flex_1(),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                on_insert(insert_on_btn.clone());
                                                                on_close();
                                                            })
                                                            .accessibility_label(a11y_insert)
                                                            .px(px(5.0))
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(
                                                                text("+")
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    )
                                            },
                                        )),
                                ),
                        )
                        // Right Column: Scrollable Command Documentation & Help Viewer
                        .child(
                            scroll().flex_1().h_full().child(
                                view()
                                    .flex_col()
                                    .p_3()
                                    .gap_2()
                                    // Live LSP Hover section when available
                                    .child(when(
                                        move || {
                                            assist.with(|a| {
                                                a.lsp_hover
                                                    .as_ref()
                                                    .is_some_and(|h| !h.contents.trim().is_empty())
                                            })
                                        },
                                        move || {
                                            view()
                                                .p_2()
                                                .gap_1()
                                                .rounded(px(8.0))
                                                .bg(move || theme().secondary)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .flex_col()
                                                .child(
                                                    text("LIVE TINYMIST LSP HOVER")
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().primary),
                                                )
                                                .child(
                                                    text(move || {
                                                        assist.with(|a| {
                                                            a.lsp_hover
                                                                .as_ref()
                                                                .map(|h| h.contents.clone())
                                                                .unwrap_or_default()
                                                        })
                                                    })
                                                    .text_xs()
                                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                                    .text_color(move || {
                                                        theme().secondary_foreground
                                                    }),
                                                )
                                        },
                                    ))
                                    // Selected command documentation panel
                                    .child(when(
                                        move || selected_item.with(Option::is_some),
                                        move || {
                                            view()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text(move || {
                                                                selected_item
                                                                    .get()
                                                                    .map(|i| i.label)
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                theme().popover_foreground
                                                            }),
                                                        )
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.kind_pill)
                                                                .unwrap_or_default()
                                                        }))
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.category_label)
                                                                .unwrap_or_default()
                                                        }))
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.source_label)
                                                                .unwrap_or("")
                                                        })),
                                                )
                                                // Monospace Signature Box
                                                .child(
                                                    view()
                                                        .p_2()
                                                        .rounded(px(6.0))
                                                        .bg(move || theme().muted)
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .child(
                                                            text(move || {
                                                                selected_item
                                                                    .get()
                                                                    .map(|i| i.signature)
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().foreground
                                                            }),
                                                        ),
                                                )
                                                // Summary & Detailed Parameter Help
                                                .child(
                                                    text(move || {
                                                        selected_item
                                                            .get()
                                                            .map(|i| i.summary)
                                                            .unwrap_or_default()
                                                    })
                                                    .text_xs()
                                                    .text_color(move || theme().popover_foreground),
                                                )
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref()
                                                                .is_some_and(|i| !i.details.is_empty())
                                                        })
                                                    },
                                                    move || {
                                                        text(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.details)
                                                                .unwrap_or_default()
                                                        })
                                                        .text_xs()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        })
                                                    },
                                                ))
                                                // Runnable Example Box
                                                .child(
                                                    text("EXAMPLE")
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                )
                                                .child(
                                                    view()
                                                        .p_2()
                                                        .rounded(px(6.0))
                                                        .bg(move || theme().background)
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .child(
                                                            text(move || {
                                                                selected_item
                                                                    .get()
                                                                    .map(|i| i.example)
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().foreground
                                                            }),
                                                        ),
                                                )
                                                // Primary Insert Action
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .pt_1()
                                                        .child(action_button(
                                                            "Insert Command",
                                                            ButtonVariant::Primary,
                                                            move || {
                                                                if let Some(item) =
                                                                    selected_item.get_untracked()
                                                                {
                                                                    on_insert(item.insert_text);
                                                                    on_close();
                                                                }
                                                            },
                                                        )),
                                                )
                                        },
                                    ))
                                    .child(when(
                                        move || selected_item.with(Option::is_none),
                                        move || {
                                            text("Type a Typst prefix above to inspect command documentation and insert snippets.")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground)
                                        },
                                    )),
                            ),
                        ),
                ),
        )
}
