//! Native NSH keyboard shortcut engine for standard desktop and Tinymist
//! default keybindings, including two-key chords (`Ctrl+K V`, `Ctrl+K Ctrl+T`, `Ctrl+K Z`,
//! `Ctrl+K P`, `Ctrl+K D`, `Ctrl+K E`, `Ctrl+K C`, `Ctrl+K U`, `Ctrl+K S`), plus Typst
//! `EditorLanguage` registration (`//` line comments, `/* */` block comments, `$ $` auto-close).
//!
//! All bindings use NSH's native [`on_key_with`] keymap with [`KeyScope::App`], [`When::Always`],
//! and [`OverFocused::Always`] so shortcuts work reliably whether focus is inside `editor()`,
//! a sidebar filter input, or the workbench shell, while preserving every built-in
//! editing shortcut of `nsh_base::editor` (`Ctrl+C/X/V/A/Z/Y/D/L`, `Ctrl+/`, `Shift+Alt+A`,
//! `Alt+Up/Down`, `Shift+Alt+Up/Down`, `Ctrl+Shift+K/L`, `Ctrl+.` Quick Fix, `F3`, `F12`, etc.).

use nsh_base::editor::{EditorLanguage, register_language};
use nsh_base::{Editor, EditorApi, EditorCommand};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::context_menu::EditorContextMenuState;
use crate::typst_assist::TypstAssistState;

/// First-class Typst language configuration registered with `nsh_base::editor` so `Ctrl+/`
/// toggles `//` line comments, `Alt+Shift+A` toggles `/* */` block comments, `$` / `[` / `{` /
/// `(` / `` ` `` / `*` / `_` auto-close and wrap selections cleanly, and hyphenated identifiers
/// (`line-height`) select as whole words.
static TYPST_EDITOR_LANGUAGE: EditorLanguage = EditorLanguage::new("Typst")
    .aliases(&["typst", "typ"])
    .extensions(&["typ"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('$', '$')])
    .auto_close(&[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('"', '"'),
        ('$', '$'),
        ('`', '`'),
        ('*', '*'),
        ('_', '_'),
    ])
    .word_chars("-")
    .tab_size(2);

/// First-class Markdown language configuration registered with `nsh_base::editor` so `Ctrl+/`
/// toggles `<!-- -->` comments, brackets/emphasis/math delimiters auto-close and wrap selections,
/// and 2-space list indentation is used by default.
static MARKDOWN_EDITOR_LANGUAGE: EditorLanguage = EditorLanguage::new("Markdown")
    .aliases(&["markdown", "md", "mdx", "gfm"])
    .extensions(&["md", "markdown", "mdx"])
    .block_comment("<!--", "-->")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('$', '$')])
    .auto_close(&[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
        ('*', '*'),
        ('_', '_'),
        ('$', '$'),
        ('~', '~'),
    ])
    .word_chars("-")
    .tab_size(2);

/// Registers Ecclesia's native Typst and Markdown language rules with the current NSH editor
/// engine. Safe to call on every shell mount.
pub(crate) fn register_typst_editor_language() {
    register_language(&TYPST_EDITOR_LANGUAGE);
    register_language(&MARKDOWN_EDITOR_LANGUAGE);
}

/// Shared reactive handles used by global keyboard shortcuts and overlays.
#[derive(Clone, Copy)]
pub(crate) struct ShortcutHandles {
    pub editor_ref: ComponentRef<Editor>,
    pub quick_open: Signal<bool>,
    pub go_to_line_open: Signal<bool>,
    pub context_menu: Signal<EditorContextMenuState>,
    pub settings_open: Signal<bool>,
    pub summary_open: Signal<bool>,
    pub ws_popover_open: Signal<bool>,
    pub break_mode: Signal<bool>,
    pub typst_assist: Signal<TypstAssistState>,
    pub chord_pending: Signal<bool>,
    pub toast_status: Signal<SharedString>,
}

const ALWAYS_OVERRIDE: KeyOptions = KeyOptions {
    scope: KeyScope::App,
    when: When::Always,
    repeat: false,
    pass_through: false,
    for_focus: false,
    over_focused: OverFocused::Always,
};

const ALWAYS_OVERRIDE_REPEAT: KeyOptions = KeyOptions {
    scope: KeyScope::App,
    when: When::Always,
    repeat: true,
    pass_through: false,
    for_focus: false,
    over_focused: OverFocused::Always,
};

const ESCAPE_PASS_THROUGH: KeyOptions = KeyOptions {
    scope: KeyScope::App,
    when: When::Always,
    repeat: false,
    pass_through: true,
    for_focus: false,
    over_focused: OverFocused::Always,
};

/// Canonical list of all single-stroke global shortcuts validated by unit
/// tests for Windows, macOS, and Linux compatibility (none may ever be platform-reserved).
#[cfg(test)]
const GLOBAL_SHORTCUT_KEYS: &[&str] = &[
    "f1",
    "f2",
    "mod+shift+p",
    "mod+p",
    "mod+b",
    "f4",
    "mod+,",
    "mod+`",
    "mod+j",
    "mod+s",
    "mod+shift+s",
    "mod+o",
    "mod+n",
    "mod+alt+n",
    "mod+w",
    "mod+shift+w",
    "mod+shift+t",
    "ctrl+tab",
    "ctrl+shift+tab",
    "ctrl+pagedown",
    "ctrl+pageup",
    "mod+\\",
    "mod+f9",
    "mod+f",
    "alt+mod+f",
    "f3",
    "shift+f3",
    "ctrl+g",
    "alt+z",
    "mod+alt+w",
    "mod+alt+l",
    "mod+alt+j",
    "f7",
    "shift+f7",
    "f8",
    "shift+f8",
    "shift+f10",
    "mod+shift+alt+t",
    "mod+shift+alt+u",
    "mod+shift+alt+l",
    "mod+1",
    "mod+2",
    "mod+3",
    "mod+4",
    "mod+5",
    "mod+6",
    "mod+7",
    "mod+8",
    "mod+9",
    "mod+shift+e",
    "mod+shift+f",
    "mod+shift+g",
    "mod+shift+d",
    "mod+shift+x",
    "mod+shift+o",
    "mod+shift+y",
    "mod+shift+n",
    "mod+shift+h",
    "mod+shift+c",
    "mod+shift+v",
    "mod+shift+m",
    "ctrl+space",
    "alt+shift+f",
    "mod+alt+d",
    "mod+alt+p",
    "mod+alt+e",
    "mod+shift+b",
    "f5",
    "shift+f5",
    "alt+shift+b",
    "alt+shift+i",
    "alt+shift+u",
    "alt+shift+h",
    "alt+shift+s",
    "alt+shift+5",
    "alt+shift+=",
    "alt+shift+-",
    "alt+shift+m",
    "alt+shift+e",
    "alt+shift+c",
    "alt+shift+k",
    "ctrl+alt+k",
    "alt+shift+o",
    "alt+shift+q",
    "alt+shift+t",
    "alt+shift+r",
    "alt+shift+]",
    "alt+shift+[",
    "alt+shift+l",
    "mod+alt+1",
    "mod+alt+2",
    "mod+alt+3",
    "mod+alt+4",
    "mod+alt+5",
    "mod+alt+6",
    "ctrl+alt+s",
    "ctrl+alt+m",
    "ctrl+alt+c",
    "ctrl+alt+h",
    "f12",
    "shift+f12",
    "shift+f2",
    "ctrl+shift+space",
    "mod+.",
    "mod+=",
    "mod+shift+=",
    "mod+-",
    "mod+shift+-",
    "mod+0",
    "mod+alt+]",
    "mod+alt+[",
    "mod+alt+0",
    "alt+p",
    "alt+shift+p",
    "mod+shift+r",
    "mod+alt+t",
    "alt+j",
    "alt+shift+z",
    "mod+alt+b",
    "mod+alt+a",
    "alt+shift+d",
    "mod+shift+alt+d",
    "mod+shift+alt+p",
    "mod+shift+a",
    "alt+f12",
    "alt+f3",
    "mod+alt+v",
    "alt+shift+y",
    "alt+shift+n",
    "alt+shift+g",
    "alt+shift+v",
    "mod+alt+g",
    "mod+alt+r",
    "mod+k",
    "escape",
];

/// Canonical list of second-stroke keys mounted transiently while a `Ctrl+K` chord is pending.
#[cfg(test)]
const CHORD_SECOND_KEYS: &[&str] = &[
    "v", "mod+v", "d", "mod+d", "p", "mod+p", "e", "mod+e", "c", "mod+c", "t", "mod+t", "u",
    "mod+u", "z", "mod+z", "s", "mod+s", "w", "mod+w", "b", "mod+b", "o", "mod+o", "0", "mod+0",
    "j", "mod+j", "[", "mod+[", "]", "mod+]", "x", "mod+x", "m", "f", "mod+f", "l", "mod+l", "a",
    "mod+a", "r", "mod+r", "i", "mod+i", "n", "mod+n",
];

/// Registers standard desktop + Tinymist default shortcuts on the active NSH app via
/// [`on_key_with`].
pub(crate) fn register_shell_shortcuts(
    handles: ShortcutHandles,
    is_doc_editor_focused: impl Fn() -> bool + Copy + 'static,
    dispatch: impl Fn(CommandId) + Copy + 'static,
    on_select_tab_index: impl Fn(usize) + Copy + 'static,
    on_escape_extra: impl Fn() -> bool + Copy + 'static,
) {
    let bind = move |key: &'static str, cmd: CommandId| {
        on_key_with(key, ALWAYS_OVERRIDE, move |_| {
            handles.chord_pending.set(false);
            dispatch(cmd);
        });
    };

    // --- 1. Command Palette, Quick Open File Picker, Sidebar, Settings & Terminal ---
    bind("f1", CommandId::ToggleQuickCommands);
    bind("f2", CommandId::ToggleQuickCommands);
    bind("mod+shift+p", CommandId::ToggleQuickCommands);
    bind("mod+shift+a", CommandId::ToggleTabList);
    // `Ctrl+P`: Quick Open File Picker (`Ctrl+Shift+P` / `F1` / `F2` = Command Palette).
    bind("mod+p", CommandId::OpenFuzzyPickerFiles);
    // Document-aware `Ctrl+B`: Bold while typing inside Markdown/Typst, Sidebar toggle otherwise
    // (`F4` and `Ctrl+K B` always toggle the Sidebar everywhere).
    on_key_with("mod+b", ALWAYS_OVERRIDE, move |_| {
        handles.chord_pending.set(false);
        if is_doc_editor_focused() {
            dispatch(CommandId::TypstToggleBold);
        } else {
            dispatch(CommandId::ToggleSidePanel);
        }
    });
    bind("f4", CommandId::ToggleSidePanel);
    bind("mod+,", CommandId::ToggleSettingsModal);
    bind("mod+`", CommandId::ToggleTerminalDrawer);
    bind("mod+j", CommandId::ToggleTerminalDrawer);
    // Document-aware `Ctrl+Shift+H`: Highlight (`==...==` / `#highlight[...]`) while typing
    // inside Markdown/Typst, Start Page toggle otherwise (`Alt+Shift+H` always toggles Highlight).
    on_key_with("mod+shift+h", ALWAYS_OVERRIDE, move |_| {
        handles.chord_pending.set(false);
        if is_doc_editor_focused() {
            dispatch(CommandId::TypstToggleHighlight);
        } else {
            dispatch(CommandId::ToggleStartPage);
        }
    });
    bind("mod+shift+c", CommandId::ToggleWordCountSummary);

    // --- 2. File, Tab, Navigation & View Management ---
    bind("mod+s", CommandId::SaveActiveFile);
    bind("mod+shift+s", CommandId::SaveFileAs);
    bind("mod+o", CommandId::OpenFileFromDisk);
    bind("mod+n", CommandId::NewBufferNote);
    bind("mod+alt+n", CommandId::NewBufferNote);
    bind("mod+w", CommandId::CloseActiveTab);
    bind("mod+shift+w", CommandId::CloseAllTabs);
    bind("mod+shift+t", CommandId::RestoreLastClosed);
    bind("ctrl+tab", CommandId::CycleMruTab);
    bind("ctrl+shift+tab", CommandId::PreviousTab);
    bind("ctrl+pagedown", CommandId::NextTab);
    bind("ctrl+pageup", CommandId::PreviousTab);
    bind("mod+\\", CommandId::CycleTileLayout);
    bind("mod+f9", CommandId::CycleTileLayout);

    // Go to Line (`Ctrl+G`), Word Wrap (`Alt+Z`), View & Writing tools.
    bind("ctrl+g", CommandId::OpenGoToLine);
    bind("alt+z", CommandId::ToggleWordWrap);
    bind("mod+alt+w", CommandId::ToggleRenderWhitespace);
    bind("mod+alt+l", CommandId::ToggleLineNumbers);
    bind("mod+alt+j", CommandId::JoinLines);
    bind("f7", CommandId::ToggleSpellCheck);
    bind("shift+f7", CommandId::NextSpellIssue);
    bind("f8", CommandId::NextDiagnostic);
    bind("shift+f8", CommandId::PrevDiagnostic);
    bind("shift+f10", CommandId::OpenContextMenu);
    bind("mod+shift+alt+t", CommandId::TransformTitleCase);
    bind("mod+shift+alt+u", CommandId::TransformUppercase);
    bind("mod+shift+alt+l", CommandId::TransformLowercase);

    // Inline Find (`Ctrl+F`), Find & Replace (`Ctrl+H` on
    // Windows/Linux, `Alt+Cmd+F` on macOS), and Find Next/Previous (`F3` / `Shift+F3`), plus
    // Windows/Linux Navigate Back/Forward (`Alt+Left` / `Alt+Right`).
    bind("mod+f", CommandId::OpenFindInFile);
    bind("alt+mod+f", CommandId::OpenReplaceInFile);
    bind("f3", CommandId::FindNextMatch);
    bind("shift+f3", CommandId::FindPrevMatch);
    if !apple_keys() {
        bind("ctrl+h", CommandId::OpenReplaceInFile);
        bind("alt+left", CommandId::NavigateBack);
        bind("alt+right", CommandId::NavigateForward);
    }

    // `Ctrl+1`..`Ctrl+9`: Switch directly to tab 1..9 in the active Workspace.
    for (idx, key) in [
        "mod+1", "mod+2", "mod+3", "mod+4", "mod+5", "mod+6", "mod+7", "mod+8", "mod+9",
    ]
    .into_iter()
    .enumerate()
    {
        on_key_with(key, ALWAYS_OVERRIDE, move |_| {
            handles.chord_pending.set(false);
            on_select_tab_index(idx);
        });
    }

    // --- 3. Activity Bar / Sidebar View Shortcuts ---
    bind("mod+shift+e", CommandId::FocusExplorer);
    bind("mod+shift+f", CommandId::FocusSearch);
    bind("mod+shift+g", CommandId::FocusSourceControl);
    bind("mod+shift+d", CommandId::FocusDiagnostics);
    bind("mod+shift+x", CommandId::FocusTypstStudio);
    bind("mod+shift+y", CommandId::FocusTypstStudio);
    bind("mod+shift+o", CommandId::FocusOutline);
    bind("mod+shift+n", CommandId::FocusBufferNotes);

    // --- 4. Editing / Preview / Format / Suggest Shortcuts ---
    bind("ctrl+space", CommandId::ToggleTypstAssist);
    bind("alt+shift+f", CommandId::FormatTypstDocument);
    bind("mod+alt+d", CommandId::ToggleTypstPreviewDarkMode);
    bind("mod+alt+p", CommandId::ToggleTypstPinMain);
    bind("mod+alt+e", CommandId::ExportTypstPdf);
    bind("mod+shift+b", CommandId::CompileTypstNow);
    bind("f5", CommandId::CompileTypstNow);
    bind("shift+f5", CommandId::TypstPresentMode);
    bind("mod+shift+m", CommandId::CycleMarkdownViewMode);

    // Unified Markdown & Typst inline formatting, headings, lists, links, quotes, checkboxes &
    // code/math blocks (zero collisions across Win/macOS/Linux; `Ctrl+B/I/U/E/M/Shift+H` also
    // activate while typing inside Markdown or Typst documents).
    bind("alt+shift+b", CommandId::TypstToggleBold);
    bind("alt+shift+i", CommandId::TypstToggleItalic);
    bind("alt+shift+u", CommandId::TypstToggleUnderline);
    bind("alt+shift+h", CommandId::TypstToggleHighlight);
    bind("alt+shift+s", CommandId::TypstToggleStrike);
    bind("alt+shift+5", CommandId::TypstToggleStrike);
    bind("alt+shift+=", CommandId::TypstToggleSuper);
    bind("alt+shift+-", CommandId::TypstToggleSub);
    bind("alt+shift+m", CommandId::TypstInsertMath);
    bind("alt+shift+e", CommandId::DocToggleDisplayMath);
    bind("alt+shift+c", CommandId::TypstToggleInlineCode);
    bind("alt+shift+k", CommandId::DocInsertLink);
    bind("ctrl+alt+k", CommandId::DocInsertLink);
    bind("alt+shift+o", CommandId::DocToggleCodeBlock);
    bind("alt+shift+q", CommandId::DocToggleBlockquote);
    bind("alt+shift+t", CommandId::DocToggleTaskCheckbox);
    bind("alt+shift+r", CommandId::DocInsertHorizontalRule);
    bind("alt+shift+]", CommandId::TypstHeadingUp);
    bind("alt+shift+[", CommandId::TypstHeadingDown);
    bind("alt+shift+l", CommandId::TypstCycleList);
    bind("mod+alt+1", CommandId::DocHeading1);
    bind("mod+alt+2", CommandId::DocHeading2);
    bind("mod+alt+3", CommandId::DocHeading3);
    bind("mod+alt+4", CommandId::DocHeading4);
    bind("mod+alt+5", CommandId::DocHeading5);
    bind("mod+alt+6", CommandId::DocHeading6);
    bind("ctrl+alt+s", CommandId::TypstToggleMathConceal);
    bind("ctrl+alt+m", CommandId::TypstInsertMatrix);
    bind("ctrl+alt+c", CommandId::TypstPickColor);
    bind("ctrl+alt+h", CommandId::TypstToggleHtmlPreview);
    bind("f12", CommandId::TypstGoToDefinition);
    bind("shift+f12", CommandId::TypstFindReferences);
    bind("shift+f2", CommandId::TypstRenameSymbol);
    bind("ctrl+shift+space", CommandId::TypstSignatureHelp);
    bind("mod+.", CommandId::TypstCodeActions);

    // `Ctrl+Shift+V`: "Open Preview" (works for both Typst & Markdown!).
    bind("mod+shift+v", CommandId::OpenPreviewToSide);

    // --- 5. Zoom (`Ctrl+=` / `Ctrl++` / `Ctrl+-` / `Ctrl+0`) & Typst Icon Size ---
    // Zoom in/out enable native key repeat so holding `Ctrl+=` or `Ctrl+-` zooms continuously.
    let bind_repeat = move |key: &'static str, cmd: CommandId| {
        on_key_with(key, ALWAYS_OVERRIDE_REPEAT, move |_| {
            handles.chord_pending.set(false);
            dispatch(cmd);
        });
    };
    bind_repeat("mod+=", CommandId::TypstPreviewZoomIn);
    bind_repeat("mod+shift+=", CommandId::TypstPreviewZoomIn);
    bind_repeat("mod+-", CommandId::TypstPreviewZoomOut);
    bind_repeat("mod+shift+-", CommandId::TypstPreviewZoomOut);
    bind("mod+0", CommandId::TypstPreviewZoomReset);
    bind_repeat("mod+alt+]", CommandId::IncreaseTypstIconSize);
    bind_repeat("mod+alt+[", CommandId::DecreaseTypstIconSize);
    bind("mod+alt+0", CommandId::ResetTypstIconSize);

    // --- 5b. Workbench Power Tools (Fuzzy Picker, Workspace Replace, Diagnostics, Flash Jump, Zen Dim, Git Blame) ---
    bind("alt+p", CommandId::OpenFuzzyPickerFiles);
    bind("alt+shift+p", CommandId::OpenFuzzyPickerGrep);
    bind("mod+shift+r", CommandId::OpenWorkspaceReplace);
    bind("mod+alt+t", CommandId::ToggleDiagnosticsDrawer);
    bind("alt+j", CommandId::StartFlashJump);
    bind("alt+shift+z", CommandId::ToggleFocusDimMode);
    bind("mod+alt+b", CommandId::ToggleGitBlameInline);
    bind("mod+alt+a", CommandId::ToggleCursorMotion);
    bind("alt+shift+d", CommandId::OpenInsertDateTimeModal);
    bind("mod+shift+alt+d", CommandId::QuickInsertDateTime);
    bind("mod+shift+alt+p", CommandId::ToggleScreenCaptureProtection);

    // --- 5c. Code Intelligence & Navigation Features (Peek, Inline/Split Diff, Timeline, Minimap,
    // Sticky Scroll, Project Color Palette, Editable Multibuffer & Workspace Tasks) ---
    bind("alt+f12", CommandId::PeekDefinition);
    bind("alt+f3", CommandId::ToggleInlineDiffHunk);
    bind("mod+alt+v", CommandId::OpenSplitDiff);
    bind("alt+shift+y", CommandId::OpenFileTimeline);
    bind("alt+shift+n", CommandId::ToggleMinimap);
    bind("alt+shift+g", CommandId::ToggleStickyScroll);
    bind("alt+shift+v", CommandId::OpenProjectColorPalette);
    bind("mod+alt+g", CommandId::OpenMultibuffer);
    bind("mod+alt+r", CommandId::OpenTasksRunner);

    // --- 6. Two-Key Chord Prefix (`Ctrl+K ...`) ---
    on_key_with("mod+k", ALWAYS_OVERRIDE, move |_| {
        handles.chord_pending.set(true);
        handles.toast_status.set(SharedString::from(
            "(Ctrl+K) waiting: I Hover | O Folder | F Close | 0/J Fold/Unfold | X Trim | M Lang | L Path | A SaveAll | V Preview | T Theme | Z Zen",
        ));
    });

    // --- 7. Universal `Escape` Dismissal (restores editor focus + pass-through for carets) ---
    on_key_with("escape", ESCAPE_PASS_THROUGH, move |_| {
        let focus_editor = || {
            if let Some(api) = handles.editor_ref.api::<EditorApi>() {
                api.focus();
            }
        };
        if on_escape_extra() {
            focus_editor();
            return;
        }
        if handles.chord_pending.get_untracked() {
            handles.chord_pending.set(false);
            handles
                .toast_status
                .set(SharedString::from("Cancelled Ctrl+K chord"));
            focus_editor();
            return;
        }
        if handles.context_menu.with_untracked(|m| m.open) {
            handles.context_menu.update(|m| m.open = false);
            focus_editor();
            return;
        }
        if handles.go_to_line_open.get_untracked() {
            handles.go_to_line_open.set(false);
            focus_editor();
            return;
        }
        if handles.quick_open.get_untracked() {
            handles.quick_open.set(false);
            focus_editor();
            return;
        }
        if handles.settings_open.get_untracked() {
            handles.settings_open.set(false);
            focus_editor();
            return;
        }
        if handles.typst_assist.with_untracked(|a| a.open) {
            handles.typst_assist.update(|a| a.open = false);
            focus_editor();
            return;
        }
        if handles.summary_open.get_untracked() {
            handles.summary_open.set(false);
            focus_editor();
            return;
        }
        if handles.ws_popover_open.get_untracked() {
            handles.ws_popover_open.set(false);
            focus_editor();
            return;
        }
        if handles.break_mode.get_untracked() {
            handles.break_mode.set(false);
            focus_editor();
            return;
        }
        // No overlay was open: delegate `Escape` to the editor so multi-cursors (`Ctrl+D`)
        // and selections collapse back to a single caret cleanly.
        if let Some(api) = handles.editor_ref.api::<EditorApi>() {
            api.run(EditorCommand::SingleSelection);
        }
    });
}

/// Transient reactive overlay mounted ONLY while `chord_pending` is `true` (`Ctrl+K` pressed).
///
/// Because NSH automatically unregisters [`on_key_with`] handlers on component cleanup, binding
/// the second chord keys here guarantees ZERO interference with normal typing once the chord
/// finishes or is cancelled.
pub(crate) fn chord_key_bindings_view(
    chord_pending: Signal<bool>,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let bind_chord = move |plain: &'static str, modded: &'static str, cmd: CommandId| {
        on_key_with(plain, ALWAYS_OVERRIDE, move |_| {
            chord_pending.set(false);
            dispatch(cmd);
        });
        on_key_with(modded, ALWAYS_OVERRIDE, move |_| {
            chord_pending.set(false);
            dispatch(cmd);
        });
    };

    // `Ctrl+K V` / `Ctrl+K Ctrl+V` -> Open Preview to the Side (Typst & Markdown)
    for key in ["v", "mod+v", "shift+v", "mod+shift+v"] {
        on_key_with(key, ALWAYS_OVERRIDE, move |_| {
            chord_pending.set(false);
            dispatch(CommandId::OpenPreviewToSide);
        });
    }

    // `Ctrl+K D` -> Toggle Typst Output Document Dark Mode
    bind_chord("d", "mod+d", CommandId::ToggleTypstPreviewDarkMode);
    // `Ctrl+K P` -> Pin / Unpin Main Typst File (`tinymist.pinMain`)
    bind_chord("p", "mod+p", CommandId::ToggleTypstPinMain);
    // `Ctrl+K E` -> Export Typst Document to PDF (`tinymist.exportPdf`)
    bind_chord("e", "mod+e", CommandId::ExportTypstPdf);
    // `Ctrl+K C` -> Clear Tinymist Compiler Cache (`tinymist.clearCache`)
    bind_chord("c", "mod+c", CommandId::ClearTypstCache);
    // `Ctrl+K Ctrl+T` / `Ctrl+K T` -> Color Theme
    bind_chord("t", "mod+t", CommandId::CycleThemeFamily);
    // `Ctrl+K U` -> Untile to Single Editor Group
    bind_chord("u", "mod+u", CommandId::Untile);
    // `Ctrl+K Z` -> Toggle Break Mode / Zen Veil
    bind_chord("z", "mod+z", CommandId::ToggleBreakMode);
    // `Ctrl+K S` -> Save Session Snapshot
    bind_chord("s", "mod+s", CommandId::SaveSessionSnapshot);
    // `Ctrl+K W` -> Close Active Tab
    bind_chord("w", "mod+w", CommandId::CloseActiveTab);
    // `Ctrl+K B` -> Toggle Primary Side Bar
    bind_chord("b", "mod+b", CommandId::ToggleSidePanel);
    // `Ctrl+K Ctrl+O` / `Ctrl+K O` -> Open Folder in Sidebar
    bind_chord("o", "mod+o", CommandId::OpenFolderFromDisk);
    // `Ctrl+K Ctrl+0` / `Ctrl+K 0` -> Fold All
    bind_chord("0", "mod+0", CommandId::FoldAll);
    // `Ctrl+K Ctrl+J` / `Ctrl+K J` -> Unfold All
    bind_chord("j", "mod+j", CommandId::UnfoldAll);
    // `Ctrl+K Ctrl+[` / `Ctrl+K [` -> Fold Recursive
    bind_chord("[", "mod+[", CommandId::FoldRecursive);
    // `Ctrl+K Ctrl+]` / `Ctrl+K ]` -> Unfold Recursive
    bind_chord("]", "mod+]", CommandId::UnfoldRecursive);
    // `Ctrl+K Ctrl+X` / `Ctrl+K X` -> Trim Trailing Whitespace
    bind_chord("x", "mod+x", CommandId::TrimTrailingWhitespace);
    // `Ctrl+K M` / `Cmd+K M` -> Change Language Mode (plain `m` avoids macOS `Cmd+M` minimize)
    on_key_with("m", ALWAYS_OVERRIDE, move |_| {
        chord_pending.set(false);
        dispatch(CommandId::ChangeLanguageMode);
    });
    // `Ctrl+K F` -> Close Workspace Folder
    bind_chord("f", "mod+f", CommandId::CloseFolder);
    // `Ctrl+K L` -> Copy Active File Path
    bind_chord("l", "mod+l", CommandId::CopyFilePath);
    // `Ctrl+K A` -> Save All Modified Files
    bind_chord("a", "mod+a", CommandId::SaveAllFiles);
    // `Ctrl+K R` -> Toggle Render Whitespace
    bind_chord("r", "mod+r", CommandId::ToggleRenderWhitespace);
    // `Ctrl+K Ctrl+I` / `Ctrl+K I` -> Show Interactive Hover at Cursor
    bind_chord("i", "mod+i", CommandId::TypstShowHover);
    // `Ctrl+K N` -> Toggle Word Wrap
    bind_chord("n", "mod+n", CommandId::ToggleWordWrap);

    // Zero-size invisible anchor keeping the chord owner alive while `chord_pending == true`.
    view().w(px(0.0)).h(px(0.0))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use nsh_core::keymap::Keystroke;
    use nsh_core::platform::Os;

    use super::*;

    #[test]
    fn every_shortcut_keystroke_parses_is_unique_and_never_reserved() {
        for (os, apple) in [(Os::Windows, false), (Os::Linux, false), (Os::MacOs, true)] {
            let mut seen = HashSet::new();
            for &spec in GLOBAL_SHORTCUT_KEYS {
                let parsed = Keystroke::parse_with(spec, apple)
                    .unwrap_or_else(|err| panic!("invalid shortcut {spec:?} on {os:?}: {err}"));
                assert!(
                    parsed.reserved(os).is_none(),
                    "shortcut {spec:?} is platform-reserved on {os:?}: {:?}",
                    parsed.reserved(os)
                );
                assert!(
                    seen.insert(parsed),
                    "duplicate global shortcut {spec:?} on {os:?}"
                );
            }

            // Sacred native editor clipboard, undo/redo, selection & comment shortcuts must NEVER
            // be shadowed by `GLOBAL_SHORTCUT_KEYS` (`OverFocused::Always`)!
            let sacred_editor_keys = [
                "mod+c",
                "mod+x",
                "mod+v",
                "mod+a",
                "mod+z",
                "mod+shift+z",
                "mod+d",
                "mod+l",
                "mod+shift+l",
                "mod+shift+k",
                "mod+/",
                "shift+alt+a",
            ];
            for &sacred in &sacred_editor_keys {
                let parsed = Keystroke::parse_with(sacred, apple)
                    .unwrap_or_else(|err| panic!("invalid sacred key {sacred:?}: {err}"));
                assert!(
                    !seen.contains(&parsed),
                    "global shortcut shadows native editor key {sacred:?} on {os:?}"
                );
            }
            if !apple {
                let redo = Keystroke::parse_with("ctrl+y", false).expect("ctrl+y");
                assert!(
                    !seen.contains(&redo),
                    "global shortcut shadows native editor Redo (`ctrl+y`) on {os:?}"
                );
            }

            let mut chord_seen = HashSet::new();
            for &spec in CHORD_SECOND_KEYS {
                let parsed = Keystroke::parse_with(spec, apple)
                    .unwrap_or_else(|err| panic!("invalid chord key {spec:?} on {os:?}: {err}"));
                assert!(
                    parsed.reserved(os).is_none(),
                    "chord key {spec:?} is platform-reserved on {os:?}"
                );
                assert!(
                    chord_seen.insert(parsed),
                    "duplicate chord key {spec:?} on {os:?}"
                );
            }
        }
    }
}
