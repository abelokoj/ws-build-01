//! Theme-styled editor right-click context menu (`on_context_menu` & `Shift+F10`) combining the
//! signature selection & text actions from **VS Code**, **Zed**, and **Notepad++**:
//!
//! - **VS Code:** Cut/Copy/Paste/Delete, Add Next & Change All Occurrences, Expand/Shrink
//!   Selection, Split Selection into Lines, Go to Definition, Find All References, Rename Symbol,
//!   Code Actions / Quick Fixes, Format Document, Command Palette, Line/Block Comments, Fold/Unfold.
//! - **Zed:** Copy Trimmed (dedented), Find Selection in File, Search Selection in Project,
//!   Surround Selection (`(...)`, `"..."`, `` `...` ``, `[...]`, `{...}`), Duplicate/Move Lines,
//!   Copy File Path.
//! - **Notepad++:** 5-Color Style Token Highlighting (highlight all occurrences in Cyan / Amber /
//!   Rose / Violet / Emerald + Clear Styles), 10 Case Conversions, Line Sort / Deduplicate /
//!   Reverse / Join / Wrap / Trim / Number / Quotes / Slugify, JSON / Base64 / URL / HTML /
//!   SHA-256 Encoders, Search on Web (respecting Air-Gapped Offline Mode), Word & Selection Count.
//! - **Plus:** Live Offline Spell-Check Quick Fixes & Native Typst Authoring Formatting.

use ecclesia_search::{SpellIssue, WordSpanAtCursor};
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
    /// Exact text currently selected (or empty when caret only).
    pub selected_text: String,
    /// Word count inside the current selection (0 when no selection).
    pub selection_words: usize,
    /// Character count inside the current selection (0 when no selection).
    pub selection_chars: usize,
    /// Whether the active editor buffer is a Typst (`.typ`) document, enabling the
    /// `TYPST FORMAT & TOOLS` section in the context menu.
    pub is_typst: bool,
    /// Whether the active editor buffer is a Markdown (`.md`) document, enabling the
    /// `MARKDOWN FORMAT & TOOLS` section in the context menu.
    pub is_markdown: bool,
    /// Whether the right-edge Code Map (GPU Minimap & Overview Ruler) is currently visible.
    pub codemap_visible: bool,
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
    /// Run a native `nsh_base::EditorCommand` (Cut, Copy, Paste, Delete, Select, Multi-Cursor,
    /// Expand/Shrink, Duplicate/Move Lines, Indent/Outdent, Comment, Fold/Unfold).
    EditorCmd(EditorCommand),
    /// Dispatch a shell [`CommandId`] (selection-aware Case/Line/Encode transforms, LSP, View).
    ShellCmd(CommandId),
    /// Zed-style Copy Trimmed: dedent/trim the active selection and write to the system clipboard.
    CopyTrimmedSelection,
    /// Zed / Notepad++: populate the buffer Find panel with the selected text and focus Search.
    FindSelectionInFile,
    /// Zed / VS Code: open Workspace Grep Fuzzy Picker pre-filled with the selected text.
    SearchSelectionInProject,
    /// Zed / LazyVim: surround the active selection with a delimiter pair (`(`, `"`, `` ` ``, `[`, `{`).
    SurroundWith(char),
    /// Notepad++ 5-Color Style Token: highlight every occurrence of the selection/word in slot `1..=5`.
    StyleTokenSlot(u8),
    /// Notepad++: clear all 5 Style Token highlight slots.
    ClearAllStyleTokens,
    /// Notepad++: search the selected text on the web (blocked cleanly in Air-Gapped Offline Mode).
    SearchSelectionOnWeb,
}

/// Removes shared leading indentation and trims surrounding blank lines from `text` (Zed Copy Trimmed).
#[must_use]
pub(crate) fn trim_and_dedent_selection(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return text.trim().to_owned();
    }
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count()
        })
        .min()
        .unwrap_or(0);
    let dedented: Vec<&str> = lines
        .iter()
        .map(|line| {
            if line.len() >= min_indent && line.is_char_boundary(min_indent) {
                &line[min_indent..]
            } else {
                line.trim_start()
            }
        })
        .collect();
    dedented.join("\n").trim().to_owned()
}

/// Renders the positioned floating editor context menu with click-outside dismissal.
pub(crate) fn editor_context_menu_view(
    state: Signal<EditorContextMenuState>,
    on_action: impl Fn(ContextMenuAction) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let snap = state.get_untracked();
    let left_x = snap.x.clamp(12.0, 1480.0);
    let top_y = snap.y.clamp(42.0, 380.0);
    let has_sel = snap.has_selection;
    let codemap_on = snap.codemap_visible;
    let scope_badge = if snap.is_typst {
        if has_sel {
            format!(
                "Typst | Selection | {}w / {}ch",
                snap.selection_words, snap.selection_chars
            )
        } else {
            "Typst | Document / Caret".to_owned()
        }
    } else if snap.is_markdown {
        if has_sel {
            format!(
                "Markdown | Selection | {}w / {}ch",
                snap.selection_words, snap.selection_chars
            )
        } else {
            "Markdown | Document / Caret".to_owned()
        }
    } else if has_sel {
        format!(
            "Selection | {}w / {}ch",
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
                .w(px(336.0))
                .max_h(px(520.0))
                .flex_col()
                .overflow_hidden()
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
                        .bg(move || theme().sidebar)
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
                                .cursor(Cursor::Pointer)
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
                    scroll().smooth_wheel(true).flex_1().min_h(px(0.0)).child(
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
                            // 2. Clipboard & Selection Core (VS Code + Zed + Notepad++)
                            .child(menu_heading("EDIT & SELECTION"))
                            .child(menu_item("Cut", "Ctrl+X", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Cut));
                            }))
                            .child(menu_item("Copy", "Ctrl+C", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Copy));
                            }))
                            .child(when(
                                move || has_sel,
                                move || {
                                    menu_item("Copy Trimmed", "Zed", move || {
                                        on_action(ContextMenuAction::CopyTrimmedSelection);
                                    })
                                },
                            ))
                            .child(menu_item("Paste", "Ctrl+V", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Paste));
                            }))
                            .child(when(
                                move || has_sel,
                                move || {
                                    menu_item("Delete Selection", "Del", move || {
                                        on_action(ContextMenuAction::EditorCmd(
                                            EditorCommand::DeleteForward,
                                        ));
                                    })
                                },
                            ))
                            .child(menu_item("Select All", "Ctrl+A", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectAll));
                            }))
                            .child(menu_item("Select Line", "Ctrl+L", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectLine));
                            }))
                            .child(
                                button()
                                    .test_id("ctx-toggle-codemap")
                                    .accessibility_label(if codemap_on {
                                        "Hide Code Map"
                                    } else {
                                        "Show Code Map"
                                    })
                                    .cursor(Cursor::Pointer)
                                    .on_press(move || {
                                        on_action(ContextMenuAction::ShellCmd(
                                            CommandId::ToggleMinimap,
                                        ));
                                    })
                                    .w_full()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .child(
                                        text(if codemap_on {
                                            "Hide Code Map"
                                        } else {
                                            "Show Code Map"
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().popover_foreground),
                                    )
                                    .child(view().flex_1())
                                    .child(keycap("Alt+Shift+N")),
                            )
                            // 3. Selection Search, Multi-Cursor & Smart Range (VS Code + Zed + Notepad++)
                            .child(menu_divider())
                            .child(menu_heading("SELECTION & SEARCH"))
                            .child(when(
                                move || has_sel,
                                move || {
                                    view()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(menu_item(
                                            "Find Selection in File",
                                            "Ctrl+F",
                                            move || {
                                                on_action(ContextMenuAction::FindSelectionInFile);
                                            },
                                        ))
                                        .child(menu_item(
                                            "Search Selection in Project",
                                            "Alt+Shift+P",
                                            move || {
                                                on_action(
                                                    ContextMenuAction::SearchSelectionInProject,
                                                );
                                            },
                                        ))
                                        .child(menu_item(
                                            "Search Selection on Web",
                                            "Web",
                                            move || {
                                                on_action(ContextMenuAction::SearchSelectionOnWeb);
                                            },
                                        ))
                                },
                            ))
                            .child(menu_item("Add Next Occurrence", "Ctrl+D", move || {
                                on_action(ContextMenuAction::EditorCmd(
                                    EditorCommand::SelectNextOccurrence,
                                ));
                            }))
                            .child(menu_item(
                                "Change All Occurrences",
                                "Ctrl+Shift+L",
                                move || {
                                    on_action(ContextMenuAction::EditorCmd(
                                        EditorCommand::SelectAllOccurrences,
                                    ));
                                },
                            ))
                            .child(menu_item("Expand Selection", "Alt+Shift+→", move || {
                                on_action(ContextMenuAction::EditorCmd(
                                    EditorCommand::ExpandSelection,
                                ));
                            }))
                            .child(menu_item("Shrink Selection", "Alt+Shift+←", move || {
                                on_action(ContextMenuAction::EditorCmd(
                                    EditorCommand::ShrinkSelection,
                                ));
                            }))
                            .child(menu_item(
                                "Split Selection into Lines",
                                "Alt+Shift+I",
                                move || {
                                    on_action(ContextMenuAction::EditorCmd(
                                        EditorCommand::SplitSelectionIntoLines,
                                    ));
                                },
                            ))
                            // 4. Code Navigation & Refactor (VS Code + Zed)
                            .child(menu_divider())
                            .child(menu_heading("CODE & NAVIGATION"))
                            .child(menu_item("Go to Definition", "F12", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TypstGoToDefinition,
                                ));
                            }))
                            .child(menu_item("Peek Definition", "Alt+F12", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::PeekDefinition));
                            }))
                            .child(menu_item("Find All References", "Shift+F12", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TypstFindReferences,
                                ));
                            }))
                            .child(menu_item("Peek Inline Diff Hunk", "Alt+F3", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::ToggleInlineDiffHunk,
                                ));
                            }))
                            .child(menu_item(
                                "Side-by-Side Split Diff...",
                                "Ctrl+Alt+V",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::OpenSplitDiff,
                                    ));
                                },
                            ))
                            .child(menu_item(
                                "Local History & Timeline...",
                                "Alt+Shift+Y",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::OpenFileTimeline,
                                    ));
                                },
                            ))
                            .child(menu_item("Rename Symbol", "Shift+F2", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::TypstRenameSymbol,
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
                            .child(menu_item("Format Document", "Alt+Shift+F", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::FormatTypstDocument,
                                ));
                            }))
                            .child(menu_item("Command Palette...", "F1", move || {
                                on_action(ContextMenuAction::ShellCmd(
                                    CommandId::ToggleQuickCommands,
                                ));
                            }))
                            // 5. Typst Authoring Format & Tools (only for `.typ` buffers)
                            .child(when(
                                move || state.with(|s| s.is_typst),
                                move || {
                                    view()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .pt(px(4.0))
                                        .mt(px(4.0))
                                        .border_t_1()
                                        .border_color(move || theme().border)
                                        .child(menu_heading("TYPST FORMAT & TOOLS"))
                                        .child(menu_item("Bold (*...*)", "Ctrl+B", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstToggleBold,
                                            ));
                                        }))
                                        .child(menu_item("Italic (_..._)", "Ctrl+I", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstToggleItalic,
                                            ));
                                        }))
                                        .child(menu_item(
                                            "Underline (#underline[...])",
                                            "Ctrl+U",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleUnderline,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Highlight (#highlight[...])",
                                            "Ctrl+Shift+H",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleHighlight,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Strikethrough (#strike[...])",
                                            "Alt+S",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleStrike,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Inline Code (`...`)",
                                            "Ctrl+E",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleInlineCode,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Inline Math ($...$)",
                                            "Ctrl+M",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstInsertMath,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Display Math Block ($ ... $)",
                                            "Alt+Shift+E",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleDisplayMath,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Insert / Wrap Link (#link)",
                                            "Alt+Shift+K",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocInsertLink,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Blockquote (#quote[...])",
                                            "Alt+Shift+Q",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleBlockquote,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Task Checkbox (- [ ] / - [x])",
                                            "Alt+C",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleTaskCheckbox,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Fenced Code Block (```)",
                                            "Alt+Shift+O",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleCodeBlock,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Insert Matrix (mat(...))",
                                            "Ctrl+Alt+M",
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
                            .child(when(
                                move || state.with(|s| s.is_markdown),
                                move || {
                                    view()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .pt(px(4.0))
                                        .mt(px(4.0))
                                        .border_t_1()
                                        .border_color(move || theme().border)
                                        .child(menu_heading("MARKDOWN FORMAT & TOOLS"))
                                        .child(menu_item("Bold (**...**)", "Ctrl+B", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstToggleBold,
                                            ));
                                        }))
                                        .child(menu_item("Italic (*...*)", "Ctrl+I", move || {
                                            on_action(ContextMenuAction::ShellCmd(
                                                CommandId::TypstToggleItalic,
                                            ));
                                        }))
                                        .child(menu_item(
                                            "Underline (<u>...</u>)",
                                            "Ctrl+U",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleUnderline,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Highlight (==...==)",
                                            "Ctrl+Shift+H",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleHighlight,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Strikethrough (~~...~~)",
                                            "Alt+S",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleStrike,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Inline Code (`...`)",
                                            "Ctrl+E",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstToggleInlineCode,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Inline Math ($...$)",
                                            "Ctrl+M",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstInsertMath,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Display Math Block ($$...$$)",
                                            "Alt+Shift+E",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleDisplayMath,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Insert / Wrap Link ([text](url))",
                                            "Alt+Shift+K",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocInsertLink,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Task Checkbox (- [ ] / - [x])",
                                            "Alt+C",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleTaskCheckbox,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Blockquote (> )",
                                            "Alt+Shift+Q",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleBlockquote,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Fenced Code Block (```)",
                                            "Alt+Shift+O",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocToggleCodeBlock,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Cycle List (- / 1. / - [ ])",
                                            "Alt+Shift+L",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstCycleList,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Increase Heading (#)",
                                            "Ctrl+Shift+]",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::TypstHeadingUp,
                                                ));
                                            },
                                        ))
                                        .child(menu_item(
                                            "Horizontal Rule (---)",
                                            "Alt+Shift+R",
                                            move || {
                                                on_action(ContextMenuAction::ShellCmd(
                                                    CommandId::DocInsertHorizontalRule,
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
                                },
                            ))
                            // 6. Surround, Comments, Indent & Folding (Zed + VS Code + Notepad++)
                            .child(menu_divider())
                            .child(menu_heading("SURROUND, COMMENTS & LINES"))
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
                            .child(when(
                                move || has_sel,
                                move || {
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1()
                                        .px(px(6.0))
                                        .py(px(4.0))
                                        .child(
                                            text("Surround:")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(compact_chip("( )", move || {
                                            on_action(ContextMenuAction::SurroundWith('('));
                                        }))
                                        .child(compact_chip("\" \"", move || {
                                            on_action(ContextMenuAction::SurroundWith('"'));
                                        }))
                                        .child(compact_chip("` `", move || {
                                            on_action(ContextMenuAction::SurroundWith('`'));
                                        }))
                                        .child(compact_chip("[ ]", move || {
                                            on_action(ContextMenuAction::SurroundWith('['));
                                        }))
                                        .child(compact_chip("{ }", move || {
                                            on_action(ContextMenuAction::SurroundWith('{'));
                                        }))
                                },
                            ))
                            .child(menu_item("Indent Selection / Line", "Tab", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Indent));
                            }))
                            .child(menu_item(
                                "Outdent Selection / Line",
                                "Shift+Tab",
                                move || {
                                    on_action(ContextMenuAction::EditorCmd(EditorCommand::Outdent));
                                },
                            ))
                            .child(menu_item(
                                "Duplicate Line Down",
                                "Alt+Shift+↓",
                                move || {
                                    on_action(ContextMenuAction::EditorCmd(
                                        EditorCommand::DuplicateLinesDown,
                                    ));
                                },
                            ))
                            .child(menu_item("Move Line Up", "Alt+↑", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::MoveLinesUp));
                            }))
                            .child(menu_item("Move Line Down", "Alt+↓", move || {
                                on_action(ContextMenuAction::EditorCmd(
                                    EditorCommand::MoveLinesDown,
                                ));
                            }))
                            .child(menu_item("Fold Region", "Ctrl+Shift+[", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Fold));
                            }))
                            .child(menu_item("Unfold Region", "Ctrl+Shift+]", move || {
                                on_action(ContextMenuAction::EditorCmd(EditorCommand::Unfold));
                            }))
                            // 7. Style Token Highlighting (Notepad++ 5-Color All-Occurrences Marker)
                            .child(menu_divider())
                            .child(menu_heading("STYLE ALL OCCURRENCES (NOTEPAD++)"))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .child(style_token_chip(
                                        "1 Cyan",
                                        hsla(192.0 / 360.0, 0.82, 0.48, 0.30),
                                        move || {
                                            on_action(ContextMenuAction::StyleTokenSlot(1));
                                        },
                                    ))
                                    .child(style_token_chip(
                                        "2 Amber",
                                        hsla(38.0 / 360.0, 0.90, 0.50, 0.30),
                                        move || {
                                            on_action(ContextMenuAction::StyleTokenSlot(2));
                                        },
                                    ))
                                    .child(style_token_chip(
                                        "3 Rose",
                                        hsla(346.0 / 360.0, 0.80, 0.55, 0.30),
                                        move || {
                                            on_action(ContextMenuAction::StyleTokenSlot(3));
                                        },
                                    ))
                                    .child(style_token_chip(
                                        "4 Violet",
                                        hsla(270.0 / 360.0, 0.78, 0.60, 0.30),
                                        move || {
                                            on_action(ContextMenuAction::StyleTokenSlot(4));
                                        },
                                    ))
                                    .child(style_token_chip(
                                        "5 Green",
                                        hsla(146.0 / 360.0, 0.72, 0.44, 0.30),
                                        move || {
                                            on_action(ContextMenuAction::StyleTokenSlot(5));
                                        },
                                    ))
                                    .child(compact_chip("Clear All", move || {
                                        on_action(ContextMenuAction::ClearAllStyleTokens);
                                    })),
                            )
                            // 8. Convert Case (Selection-Aware — Notepad++ / VS Code / Zed)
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
                            // 9. Writing & Line Operations (Selection-Aware — Notepad++ / Zed)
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
                            // 10. Encode, Hash & Format (Selection-Aware — Notepad++)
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
                            // 11. File, View, Insert & Navigation
                            .child(menu_divider())
                            .child(menu_heading("INSERT, FILE & VIEW"))
                            .child(menu_item(
                                "Pick Color at Cursor...",
                                "Ctrl+Alt+C",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::TypstPickColor,
                                    ));
                                },
                            ))
                            .child(menu_item(
                                "Insert Date, Time & Week...",
                                "Alt+Shift+D",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::OpenInsertDateTimeModal,
                                    ));
                                },
                            ))
                            .child(menu_item(
                                "Quick Insert Date & Time",
                                "Ctrl+Shift+Alt+D",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::QuickInsertDateTime,
                                    ));
                                },
                            ))
                            .child(menu_item("Copy File Path", "Ctrl+K L", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::CopyFilePath));
                            }))
                            .child(menu_item("Toggle Live Spell Check", "F7", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ToggleSpellCheck));
                            }))
                            .child(menu_item("Toggle Word Wrap", "Alt+Z", move || {
                                on_action(ContextMenuAction::ShellCmd(CommandId::ToggleWordWrap));
                            }))
                            .child(menu_item(
                                if codemap_on {
                                    "Hide Code Map (Minimap)"
                                } else {
                                    "Show Code Map (Minimap)"
                                },
                                "Alt+Shift+N",
                                move || {
                                    on_action(ContextMenuAction::ShellCmd(
                                        CommandId::ToggleMinimap,
                                    ));
                                },
                            ))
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

fn compact_chip(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

fn style_token_chip(
    label: &'static str,
    tint: Hsla,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(format!("Style Token {label}"))
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(tint)
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().popover_foreground),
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
        .cursor(Cursor::Pointer)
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
        .cursor(Cursor::Pointer)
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

/// Reactive state for the VS Code-style click / `Ctrl+.` Spell Quick-Fix popover.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SpellQuickFixState {
    /// Whether the quick-fix popover is visible.
    pub open: bool,
    /// Anchor X coordinate in root window points.
    pub x: f32,
    /// Anchor Y coordinate in root window points.
    pub y: f32,
    /// Active misspelled word and ranked replacement suggestions.
    pub issue: Option<SpellIssue>,
}

/// Action emitted by [`spell_quick_fix_popover_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpellQuickFixAction {
    /// Replace the misspelled word in-place with a chosen correction.
    Replace {
        /// Exact misspelled issue span to replace.
        issue: SpellIssue,
        /// Replacement text.
        replacement: String,
    },
    /// Permanently add the word to `.ecclesia/dictionary.txt`.
    AddToDictionary(String),
    /// Ignore the word for the remainder of this session.
    IgnoreForSession(String),
    /// Jump to the next misspelled word (`Shift+F7`).
    NextIssue,
    /// Dismiss the popover without editing.
    Close,
}

/// Renders the compact VS Code-style Spell Quick-Fix popover when the user clicks a misspelled
/// word or presses `Ctrl+.` on one.
pub(crate) fn spell_quick_fix_popover_view(
    state: Signal<SpellQuickFixState>,
    on_action: impl Fn(SpellQuickFixAction) + Copy + 'static,
) -> impl IntoElement {
    let snap = state.get_untracked();
    let Some(issue) = snap.issue else {
        return view().w(px(0.0)).h(px(0.0));
    };
    let left_x = snap.x.clamp(12.0, 1480.0);
    let top_y = snap.y.clamp(42.0, 560.0);
    let word = issue.word.clone();
    let word_for_add = word.clone();
    let word_for_ignore = word.clone();
    let suggestions = issue.suggestions.clone();

    let mut content = view()
        .flex_col()
        .p(px(6.0))
        .gap(px(2.0))
        .child(menu_heading("SPELLING CORRECTIONS"));

    if suggestions.is_empty() {
        content = content.child(
            text("No dictionary suggestions available")
                .px(px(8.0))
                .py(px(4.0))
                .text_xs()
                .text_color(move || theme().muted_foreground),
        );
    } else {
        for cand in suggestions {
            let iss = issue.clone();
            let repl = cand.clone();
            let label = format!("Replace with \"{cand}\"");
            content = content.child(menu_item_dynamic(label, "Fix", move || {
                on_action(SpellQuickFixAction::Replace {
                    issue: iss.clone(),
                    replacement: repl.clone(),
                });
            }));
        }
    }

    let add_label = format!("Add \"{word_for_add}\" to Dictionary");
    let ignore_label = format!("Ignore \"{word_for_ignore}\" for Session");
    content = content
        .child(menu_divider())
        .child(menu_heading("DICTIONARY & NAVIGATION"))
        .child(menu_item_dynamic(add_label, "Dict", move || {
            on_action(SpellQuickFixAction::AddToDictionary(word_for_add.clone()));
        }))
        .child(menu_item_dynamic(ignore_label, "Skip", move || {
            on_action(SpellQuickFixAction::IgnoreForSession(
                word_for_ignore.clone(),
            ));
        }))
        .child(menu_item(
            "Jump to Next Misspelling",
            "Shift+F7",
            move || on_action(SpellQuickFixAction::NextIssue),
        ));

    view()
        .test_id("spell-quick-fix-backdrop")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .child(
            button()
                .accessibility_label("Dismiss Spell Quick Fix")
                .on_press(move || on_action(SpellQuickFixAction::Close))
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .test_id("spell-quick-fix-popover")
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(304.0))
                .max_h(px(340.0))
                .flex_col()
                .overflow_hidden()
                .rounded(px(10.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            text(format!("Quick Fix: \"{word}\""))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            button()
                                .accessibility_label("Close Spell Quick Fix")
                                .cursor(Cursor::Pointer)
                                .on_press(move || on_action(SpellQuickFixAction::Close))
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
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_h(px(0.0))
                        .child(content),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_and_dedent_selection_removes_shared_indent() {
        let input = "\n    fn hello() {\n        println!(\"hi\");\n    }\n";
        assert_eq!(
            trim_and_dedent_selection(input),
            "fn hello() {\n    println!(\"hi\");\n}"
        );
    }
}
