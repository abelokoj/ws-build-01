//! Theme-styled editor right-click context menu (`on_context_menu` & `Shift+F10`) featuring
//! live offline spell-check quick fixes, standard clipboard/selection actions, selection-aware
//! case conversions (Title Case, UPPERCASE, lowercase, Sentence case, camelCase, PascalCase,
//! snake_case, kebab-case, CONSTANT_CASE, Invert Case), writing & line operations, and encoders.

use ecclesia_search::WordSpanAtCursor;
use ecclesia_ui::controls::keycap;
use nsh_base::{EditorCommand, button, theme};
use nsh_core::prelude::*;

use crate::commands::CommandId;

/// Reactive state for the floating editor right-click context menu.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct EditorContextMenuState {
    /// Whether the menu is currently visible.
    pub open: bool,
    /// Anchor X coordinate in root window points.
    pub x: f32,
    /// Anchor Y coordinate in root window points.
    pub y: f32,
    /// Misspelled word span under the right-click pointer (if any).
    pub misspelled_word: Option<WordSpanAtCursor>,
    /// Ranked spelling replacement suggestions for [`Self::misspelled_word`].
    pub suggestions: Vec<String>,
    /// Whether the editor currently has a non-empty text selection.
    pub has_selection: bool,
    /// Word count inside the current selection (0 when no selection).
    pub selection_words: usize,
    /// Character count inside the current selection (0 when no selection).
    pub selection_chars: usize,
    /// Whether the active editor buffer is a Typst (`.typ`) document, enabling the
    /// `TYPST FORMAT & TOOLS` section in the context menu.
    pub is_typst: bool,
}

/// Action emitted when the user clicks an item in the editor right-click context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContextMenuAction {
    /// Replace a misspelled word in-place using its exact UTF-16 span.
    ReplaceWord {
        /// Exact word span in the active buffer.
        span: WordSpanAtCursor,
        /// Chosen dictionary suggestion.
        replacement: String,
    },
    /// Add the misspelled word to `.ecclesia/dictionary.txt`.
    AddToDictionary(String),
    /// Ignore the misspelled word for this session.
    IgnoreWord(String),
    /// Run a native `nsh_base::EditorCommand` (Cut, Copy, Paste, Select, Comment, Fold).
    EditorCmd(EditorCommand),
    /// Dispatch a shell [`CommandId`] (selection-aware Case/Line/Encode transforms, View toggles).
    ShellCmd(CommandId),
}

/// Renders the positioned floating editor context menu with click-outside dismissal.
pub(crate) fn editor_context_menu_view(
    state: Signal<EditorContextMenuState>,
    on_action: impl Fn(ContextMenuAction) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let snap = state.get_untracked();
    let left_x = snap.x.clamp(12.0, 828.0);
    let top_y = snap.y.clamp(42.0, 260.0);
    let scope_badge = if snap.is_typst {
        if snap.has_selection {
            format!(
                "Typst · Selection · {}w / {}ch",
                snap.selection_words, snap.selection_chars
            )
        } else {
            "Typst · Document / Caret".to_owned()
        }
    } else if snap.has_selection {
        format!(
            "Selection · {}w / {}ch",
            snap.selection_words, snap.selection_chars
        )
    } else {
        "Document / Caret".to_owned()
    };

    view()
        .test_id("editor-context-menu-backdrop")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        // Transparent click-outside layer
        .child(
            button()
                .accessibility_label("Dismiss Context Menu")
                .on_press(on_close)
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        // Floating menu card
        .child(
            view()
                .test_id("editor-context-menu")
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(316.0))
                .max_h(px(480.0))
                .flex_col()
                .rounded(px(10.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                // Header
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            text(scope_badge)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            button()
                                .on_press(on_close)
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .hover(|s| s.bg(move || theme().accent))
                                .child(
                                    text("Esc")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .p(px(6.0))
                            .gap(px(2.0))
                            // 1. Live Offline Spell-Check Quick Fixes (if right-clicked a typo)
                            .child(when(
                                move || state.with(|s| s.misspelled_word.is_some()),
                                move || {
                                    let current = state.get_untracked();
                                    let Some(span) = current.misspelled_word else {
                                        return view().flex_col();
                                    };
                                    let word_for_add = span.word.clone();
                                    let word_for_ignore = span.word.clone();
                                    let suggestions = current.suggestions;
                                    let mut box_el = view()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .pb(px(4.0))
                                        .mb(px(4.0))
                                        .border_b_1()
                                        .border_color(move || theme().border)
                                        .child(menu_heading("SPELLING SUGGESTIONS"));

                                    if suggestions.is_empty() {
                                        box_el = box_el.child(
                                            text("No spelling suggestions")
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        );
                                    } else {
                                        for cand in suggestions {
                                            let span_c = span.clone();
                                            let repl = cand.clone();
                                            let label = format!("Replace with \"{cand}\"");
                                            box_el = box_el.child(menu_item_dynamic(
                                                label,
                                                "Fix",
                                                move || {
                                                    on_action(ContextMenuAction::ReplaceWord {
                                                        span: span_c.clone(),
                                                        replacement: repl.clone(),
                                                    });
                                                },
                                            ));
                                        }
                                    }

                                    let add_label = format!("Add \"{word_for_add}\" to Dictionary");
                                    let ignore_label = format!("Ignore \"{word_for_ignore}\"");
                                    box_el
                                        .child(menu_item_dynamic(add_label, "", move || {
                                            on_action(ContextMenuAction::AddToDictionary(
                                                word_for_add.clone(),
                                            ));
                                        }))
                                        .child(menu_item_dynamic(ignore_label, "", move || {
                                            on_action(ContextMenuAction::IgnoreWord(
                                                word_for_ignore.clone(),
                                            ));
                                        }))
                                },
                            ))
                            // 1b. Typst Authoring Format & Tinymist LSP Tools (only for `.typ` buffers)
                            .child(when(
                                move || state.with(|s| s.is_typst),
                                move || {
                                    view()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .pb(px(4.0))
                                        .mb(px(4.0))
                                        .border_b_1()
                                        .border_color(move || theme().border)
                                        .child(menu_heading("TYPST FORMAT & TOOLS"))
                                        .child(menu_item(
                                            "Bold (*...*)",
                                            "Alt+Shift+B",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleBold,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Italic (_..._)",
                                            "Alt+Shift+I",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleItalic,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Underline (#underline[...])",
                                            "Alt+Shift+U",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleUnderline,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Highlight (#highlight[...])",
                                            "Alt+Shift+H",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleHighlight,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Inline Math ($...$)",
                                            "Alt+Shift+M",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstInsertMath,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Insert Matrix (mat(...))",
                                            "",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstInsertMatrix,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Paste Image from Clipboard",
                                            "",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstPasteClipboardImage,
                                                ));
                                            },
                                        ))
                                        .child(menu_item("Go to Definition", "F12", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstGoToDefinition,
                                            ));
                                        }))
                                        .child(menu_item(
                                            "Code Actions / Quick Fixes",
                                            "Ctrl+.",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstCodeActions,
                                                ));
                                            },
                                        ))
                                        .child(menu_item("Rename Symbol", "Shift+F2", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstRenameSymbol,
                                            ));
                                        }))
                                        .child(menu_item(
                                            "Find All References",
                                            "Shift+F12",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstFindReferences,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Pick Color Literal",
                                            "Ctrl+Alt+C",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstPickColor,
                                                ));
                                            },
                                        ))
                                        .child(menu_item("Add Review Comment", "", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstAddReviewComment,
                                            ));
                                        }))
                                },
                            ))
                            // 2. Standard Clipboard & Selection
                            .child(menu_heading("EDIT & SELECTION"))
                            .child(menu_item("Cut", "Ctrl+X", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Cut));
                            }))
                            .child(menu_item("Copy", "Ctrl+C", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Copy));
                            }))
                            .child(menu_item("Paste", "Ctrl+V", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Paste));
                            }))
                            .child(menu_item("Select All", "Ctrl+A", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectAll));
                            }))
                            .child(menu_item("Select Line", "Ctrl+L", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectLine));
                            }))
                            .child(menu_item("Toggle Line Comment", "Ctrl+/", move || {
                                on_action(ContextMenuAction::EditorCmd(
                                    EditorCommand::ToggleComment,
                                ));
                            }))
                            .child(menu_item(
                                "Toggle Block Comment",
                                "Alt+Shift+A",
                                move || {
                                    on_action(ContextMenuAction::EditorCmd(
                                        EditorCommand::ToggleBlockComment,
                                    ));
                                },
                            ))
                            // 3. Convert Case (Selection-Aware)
                            .child(menu_divider())
                            .child(menu_heading("CONVERT CASE"))
                            .child(menu_item("Convert to Title Case", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformTitleCase,
                                ));
                            }))
                            .child(menu_item("Convert to UPPERCASE", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformUppercase,
                                ));
                            }))
                            .child(menu_item("Convert to lowercase", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformLowercase,
                                ));
                            }))
                            .child(menu_item("Convert to Sentence case", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformSentenceCase,
                                ));
                            }))
                            .child(menu_item("Convert to camelCase", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformCamelCase,
                                ));
                            }))
                            .child(menu_item("Convert to PascalCase", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformPascalCase,
                                ));
                            }))
                            .child(menu_item("Convert to snake_case", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformSnakeCase,
                                ));
                            }))
                            .child(menu_item("Convert to kebab-case", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformKebabCase,
                                ));
                            }))
                            .child(menu_item("Convert to CONSTANT_CASE", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformConstantCase,
                                ));
                            }))
                            .child(menu_item("Invert Case", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TransformInvertCase,
                                ));
                            }))
                            // 4. Writing & Line Operations (Selection-Aware)
                            .child(menu_divider())
                            .child(menu_heading("WRITING & LINE TOOLS"))
                            .child(menu_item("Sort Lines A → Z", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::SortLinesAscending,
                                ));
                            }))
                            .child(menu_item("Sort Lines Z → A", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::SortLinesDescending,
                                ));
                            }))
                            .child(menu_item("Sort Lines Numeric", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::SortLinesNumeric));
                            }))
                            .child(menu_item("Remove Duplicate Lines", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::DeduplicateLines));
                            }))
                            .child(menu_item("Remove Empty Lines", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::RemoveEmptyLines));
                            }))
                            .child(menu_item("Reverse Lines", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ReverseLines));
                            }))
                            .child(menu_item("Join Lines", "Ctrl+Alt+J", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::JoinLines));
                            }))
                            .child(menu_item("Wrap Lines at 80 Columns", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::WrapLines80));
                            }))
                            .child(menu_item(
                                "Trim Trailing Whitespace",
                                "Ctrl+K X",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::TrimTrailingWhitespace,
                                    ));
                                },
                            ))
                            .child(menu_item("Collapse Extra Spaces", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::CollapseWhitespace,
                                ));
                            }))
                            .child(menu_item("Number Lines (1. 2. 3.)", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::NumberLines));
                            }))
                            .child(menu_item("Toggle Bullet List (- )", "", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::ToggleBulletLines,
                                ));
                            }))
                            .child(menu_item("Toggle Blockquote (> )", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ToggleQuoteLines));
                            }))
                            .child(menu_item("Smart Curly Quotes (“ ”)", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::SmartQuotes));
                            }))
                            .child(menu_item("Straighten Quotes (\" \")", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::StraightenQuotes));
                            }))
                            .child(menu_item("Slugify (url-friendly)", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::SlugifyText));
                            }))
                            // 5. Encode, Hash & Format (Selection-Aware)
                            .child(menu_divider())
                            .child(menu_heading("ENCODE & FORMAT"))
                            .child(menu_item("Format JSON (Pretty)", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::FormatJsonBuffer));
                            }))
                            .child(menu_item("Minify JSON", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::MinifyJsonBuffer));
                            }))
                            .child(menu_item("Base64 Encode", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::Base64EncodeText));
                            }))
                            .child(menu_item("Base64 Decode", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::Base64DecodeText));
                            }))
                            .child(menu_item("URL Encode", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::UrlEncodeText));
                            }))
                            .child(menu_item("URL Decode", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::UrlDecodeText));
                            }))
                            .child(menu_item("HTML Escape", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::HtmlEscapeText));
                            }))
                            .child(menu_item("HTML Unescape", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::HtmlUnescapeText));
                            }))
                            .child(menu_item("SHA-256 Hash", "", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::Sha256HashText));
                            }))
                            // 6. View, Spell Check & Navigation
                            .child(menu_divider())
                            .child(menu_heading("VIEW & WRITING"))
                            .child(menu_item("Toggle Live Spell Check", "F7", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ToggleSpellCheck));
                            }))
                            .child(menu_item("Toggle Word Wrap", "Alt+Z", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ToggleWordWrap));
                            }))
                            .child(menu_item(
                                "Word & Selection Count",
                                "Ctrl+Shift+C",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::ToggleWordCountSummary,
                                    ));
                                },
                            ))
                            .child(menu_item("Go to Line...", "Ctrl+G", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::OpenGoToLine));
                            })),
                    ),
                ),
        )
}

fn menu_heading(label: &'static str) -> impl IntoElement {
    text(label)
        .px(px(8.0))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn menu_divider() -> impl IntoElement {
    view().my(px(4.0)).h(px(1.0)).bg(move || theme().border)
}

fn menu_item(
    label: &'static str,
    shortcut: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .flex_row()
        .items_center()
        .gap_2()
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().popover_foreground),
        )
        .child(view().flex_1())
        .child(when(move || !shortcut.is_empty(), move || keycap(shortcut)))
}

fn menu_item_dynamic(
    label: String,
    badge: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .flex_row()
        .items_center()
        .gap_2()
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().popover_foreground),
        )
        .child(view().flex_1())
        .child(when(move || !badge.is_empty(), move || keycap(badge)))
}
