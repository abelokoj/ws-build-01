//! Unified Quick Commands registry, fuzzy scorer, inline math calculator, Emmet expander,
//! and Typst symbol quick-lookup (`F2` / `Ctrl+Shift+P`).

/// Command identifiers executable from Quick Commands, buttons, shortcuts, and Command Chains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    /// Open or close Quick Commands (`F2` / `Ctrl+Shift+P`).
    ToggleQuickCommands,
    /// Open or close the top-right searchable Tab List dropdown (`Ctrl+Shift+A`).
    ToggleTabList,
    /// Open or close the active Side Panel drawer (`F4`).
    ToggleSidePanel,
    /// Toggle Docked vs Floating auto-close side panel behavior.
    TogglePanelFloating,
    /// Toggle Light / Dark appearance.
    ToggleAppearance,
    /// Cycle through the built-in OKLCH theme families.
    CycleThemeFamily,
    /// Cycle through the 4 Left Sidebar Toolbar Icon designs (`Design 1` -> `Design 2` -> `Design 3` -> `Design 4`).
    CycleSidebarIconStyle,
    /// Toggle the detailed Document Word Count & Readability Summary popover.
    ToggleWordCountSummary,
    /// Toggle Vivaldi Break Mode (instant calm pause veil, `Ctrl+.`).
    ToggleBreakMode,
    /// Toggle Air-Gapped Offline Mode (`NetGate`).
    ToggleOfflineMode,
    /// Toggle Privacy Shield: prevent screenshots & screen recording across all open windows.
    ToggleScreenCaptureProtection,
    /// Toggle Unified Start Page / Dashboard.
    ToggleStartPage,
    /// Toggle Integrated Terminal bottom drawer (`Ctrl+\``).
    ToggleTerminalDrawer,
    /// Cycle 3-tier Input Mode (`VS Code` -> `Vim / LazyVim` -> `Hybrid`).
    CycleInputProfile,
    /// Cycle Tab Tiling (`Single` -> `Vertical` -> `Horizontal` -> `Grid`).
    CycleTileLayout,
    /// Untile immediately back to `Single` view.
    Untile,
    /// Save the active disk-backed file atomically (`Ctrl+S`).
    SaveActiveFile,
    /// Open a file from disk via the native OS file picker (`Ctrl+O`).
    OpenFileFromDisk,
    /// Open a folder in the Explorer sidebar via the native OS folder picker (`Ctrl+K O`).
    OpenFolderFromDisk,
    /// Open the configured Scratch / Home folder in the Explorer sidebar.
    OpenScratchHomeFolder,
    /// Pick a custom Scratch / Home directory via the native OS folder picker.
    ChooseScratchHomeFolder,
    /// Create a new scratch file directly inside the configured Scratch / Home directory.
    NewScratchFile,
    /// Switch to the next tab in the active Workspace (`Ctrl+PageDown`).
    NextTab,
    /// Switch to the previous tab in the active Workspace (`Ctrl+PageUp` / `Ctrl+Shift+Tab`).
    PreviousTab,
    /// Cycle Colored Tab Stack display mode (`Two-Level` -> `Accordion` -> `Compact`).
    CycleStackDisplayMode,
    /// Toggle Vivaldi vs Chrome tab bar visual style.
    ToggleTabVisualStyle,
    /// Create a new persistent Notepad++-style Buffer Note (never lost across restarts).
    NewBufferNote,
    /// Create a new named Workspace.
    NewWorkspace,
    /// Hibernate all background Workspaces to reclaim RAM.
    HibernateWorkspaces,
    /// Auto-stack unstacked tabs in the active Workspace by language.
    AutoStackByLanguage,
    /// Restore the most recently closed tab or stack from Trash.
    RestoreLastClosed,
    /// Close the active tab (if not pinned).
    CloseActiveTab,
    /// Pin or unpin the active tab.
    TogglePinActiveTab,
    /// Clone the active tab.
    CloneActiveTab,
    /// Cycle to the most recently used tab (MRU).
    CycleMruTab,
    /// Save a named snapshot of the current Session.
    SaveSessionSnapshot,
    /// Open Rust sample buffer.
    OpenRustSample,
    /// Open Typst sample buffer and auto-tile live preview.
    OpenTypstSample,
    /// Open Markdown sample guide with native NSH `TextView` live preview.
    OpenMarkdownSample,
    /// Open or focus the live Preview Tab to the right for the active Typst or Markdown file (`Ctrl+K V`).
    OpenPreviewToSide,
    /// Close the currently focused Preview Tab in the right-side Preview Area.
    CloseActivePreviewTab,
    /// Cycle Markdown display mode (`Split` -> `Preview Only` -> `Source Only`).
    CycleMarkdownViewMode,
    /// Open Settings modal for `typst` and `tinymist` binary paths.
    ToggleSettingsModal,
    /// Recompile active Typst document using the system/configured `typst` binary.
    CompileTypstNow,
    /// Toggle Dark Mode / Light Mode for the Typst preview output document.
    ToggleTypstPreviewDarkMode,
    /// Open or close the Typst Autocomplete & Command Documentation popup (`Ctrl+Space`).
    ToggleTypstAssist,
    /// Format the active Typst document via Tinymist LSP (`typstyle`).
    FormatTypstDocument,
    /// Pin or unpin the active Typst document as Tinymist's main entry file (`tinymist.pinMain`).
    ToggleTypstPinMain,
    /// Export the active Typst document to PDF (`tinymist.exportPdf`).
    ExportTypstPdf,
    /// Export the active Typst document to SVG (`tinymist.exportSvg`).
    ExportTypstSvg,
    /// Export the active Typst document to PNG (`tinymist.exportPng`).
    ExportTypstPng,
    /// Export the active Typst document to HTML (`tinymist.exportHtml`).
    ExportTypstHtml,
    /// Clear Tinymist compiler caches (`tinymist.clearCache`).
    ClearTypstCache,
    /// Increase the size of Typst math symbol & toolbar icons.
    IncreaseTypstIconSize,
    /// Decrease the size of Typst math symbol & toolbar icons.
    DecreaseTypstIconSize,
    /// Reset toolbar, sidebar & Typst math symbol icons to default size (20px).
    ResetTypstIconSize,
    /// Zoom in the Typst output preview (`Ctrl+=`).
    TypstPreviewZoomIn,
    /// Zoom out the Typst output preview (`Ctrl+-`).
    TypstPreviewZoomOut,
    /// Reset Typst output preview zoom to 100% (`Ctrl+0`).
    TypstPreviewZoomReset,
    /// Toggle Typst strong/bold emphasis (`*text*`, `Alt+Shift+B`).
    TypstToggleBold,
    /// Toggle Typst italic emphasis (`_text_`, `Alt+Shift+I`).
    TypstToggleItalic,
    /// Toggle Typst underline (`#underline[text]`, `Alt+Shift+U`).
    TypstToggleUnderline,
    /// Toggle Typst highlight (`#highlight[text]`, `Alt+Shift+H`).
    TypstToggleHighlight,
    /// Toggle Typst strikethrough (`#strike[text]`, `Alt+Shift+S`).
    TypstToggleStrike,
    /// Toggle Typst superscript (`#super[text]`).
    TypstToggleSuper,
    /// Toggle Typst subscript (`#sub[text]`).
    TypstToggleSub,
    /// Toggle Typst inline raw code (`` `text` ``, `Alt+Shift+C`).
    TypstToggleInlineCode,
    /// Toggle Typst inline math (`$text$`).
    TypstToggleInlineMath,
    /// Increase Typst heading level at the active line(s) (`Alt+Shift+]`).
    TypstHeadingUp,
    /// Decrease Typst heading level at the active line(s) (`Alt+Shift+[`).
    TypstHeadingDown,
    /// Cycle Typst list marker style (`- ` / `1. ` / `+ ` / none, `Alt+Shift+L`).
    TypstCycleList,
    /// Insert a Typst `#pagebreak()` directive cleanly outside raw/math blocks.
    TypstInsertPagebreak,
    /// Insert or wrap Typst math (`$...$` / display math, `Alt+Shift+M`).
    TypstInsertMath,
    /// Insert a Typst `mat(...)` matrix snippet (`Ctrl+Alt+M`).
    TypstInsertMatrix,
    /// Toggle inline Typst math concealing (`Ctrl+Alt+S`).
    TypstToggleMathConceal,
    /// Save a clipboard image to `typst_on_paste_dir` and insert `#image(...)`.
    TypstPasteClipboardImage,
    /// Fit Typst live preview width to the viewport.
    TypstPreviewFitWidth,
    /// Fit a full Typst live preview page within the viewport.
    TypstPreviewFitPage,
    /// Pop out the Typst live preview into a dedicated detached window/pane.
    TypstPreviewPopOut,
    /// Enter or exit full-screen Typst presentation / slide mode (`Shift+F5`).
    TypstPresentMode,
    /// Toggle rendered text search inside the Typst live preview pane.
    TypstPreviewSearchToggle,
    /// Cycle Typst preview layout mode (Document / Continuous / Slide).
    TypstPreviewModeCycle,
    /// Jump to symbol definition via Tinymist LSP (`F12`).
    TypstGoToDefinition,
    /// Open Tinymist LSP code actions & quick fixes (`Ctrl+.`).
    TypstCodeActions,
    /// Rename symbol across workspace via Tinymist LSP (`Shift+F2`).
    TypstRenameSymbol,
    /// Find all references to symbol via Tinymist LSP (`Shift+F12`).
    TypstFindReferences,
    /// Show function signature parameter hints at cursor (`Ctrl+Shift+Space`).
    TypstSignatureHelp,
    /// Show VS Code-style interactive scrollable Typst hover at cursor (`Ctrl+K I`).
    TypstShowHover,
    /// Open interactive color picker for `rgb`/`luma`/`oklch` literal at cursor (`Ctrl+Alt+C`).
    TypstPickColor,
    /// Toggle live Typst HTML preview mode (`Paged` <-> `HTML`, `Ctrl+Alt+H`).
    TypstToggleHtmlPreview,
    /// Profile Typst document compilation and export a Speedscope flamegraph.
    TypstProfileDocument,
    /// Open the Typst multi-format Export options modal (PDF/UA, PDF/A, SVG, PNG, HTML).
    TypstOpenExportModal,
    /// Add an anchored review comment at the current Typst cursor/selection.
    TypstAddReviewComment,
    /// Save a named document revision snapshot for the active Typst file.
    TypstSaveSnapshot,
    /// Toggle smooth scrolling across editor and preview panes.
    ToggleSmoothScrolling,
    /// Toggle remembering and resuming the last opened workspace and document on startup.
    ToggleRememberLastSession,
    /// Open Python sample buffer.
    OpenPythonSample,
    /// Toggle `oil.nvim` editable directory buffer.
    OpenOilDirectory,
    /// Sort lines ascending in the active buffer or selection (Notepad++ Line Ops).
    SortLinesAscending,
    /// Sort lines descending in the active buffer or selection.
    SortLinesDescending,
    /// Sort lines numerically ascending in the active buffer or selection.
    SortLinesNumeric,
    /// Remove duplicate lines in the active buffer or selection.
    DeduplicateLines,
    /// Remove empty lines in the active buffer or selection.
    RemoveEmptyLines,
    /// Reverse line order in the active buffer or selection.
    ReverseLines,
    /// Join selected lines (or current + next line) into a single line (`Ctrl+Alt+J`).
    JoinLines,
    /// Word-wrap lines to 80 columns in the active buffer or selection.
    WrapLines80,
    /// Trim trailing whitespace across the active buffer or selection (`Ctrl+K X`).
    TrimTrailingWhitespace,
    /// Collapse consecutive spaces/tabs into a single space.
    CollapseWhitespace,
    /// Prepend sequential line numbers (`1. `, `2. `, ...).
    NumberLines,
    /// Toggle Markdown bullet prefix (`- `) on lines.
    ToggleBulletLines,
    /// Toggle Markdown blockquote prefix (`> `) on lines.
    ToggleQuoteLines,
    /// Convert straight quotes to typographic smart curly quotes.
    SmartQuotes,
    /// Convert typographic curly quotes back to straight ASCII quotes.
    StraightenQuotes,
    /// Convert text to a URL-friendly slug (`hello-world`).
    SlugifyText,
    /// Convert selection or buffer to Smart AP/Chicago Title Case (`Ctrl+Shift+Alt+T`).
    TransformTitleCase,
    /// Convert selection or buffer to UPPERCASE (`Ctrl+Shift+Alt+U`).
    TransformUppercase,
    /// Convert selection or buffer to lowercase (`Ctrl+Shift+Alt+L`).
    TransformLowercase,
    /// Convert selection or buffer to Sentence case.
    TransformSentenceCase,
    /// Convert selection or buffer to camelCase.
    TransformCamelCase,
    /// Convert selection or buffer to PascalCase.
    TransformPascalCase,
    /// Convert selection or buffer to snake_case.
    TransformSnakeCase,
    /// Convert selection or buffer to kebab-case.
    TransformKebabCase,
    /// Convert selection or buffer to CONSTANT_CASE.
    TransformConstantCase,
    /// Invert character case in selection or buffer.
    TransformInvertCase,
    /// Format active buffer or selection as pretty JSON (zero-dep Notepad++ tool).
    FormatJsonBuffer,
    /// Minify active buffer or selection JSON.
    MinifyJsonBuffer,
    /// Base64-encode selection or buffer.
    Base64EncodeText,
    /// Base64-decode selection or buffer.
    Base64DecodeText,
    /// URL percent-encode selection or buffer.
    UrlEncodeText,
    /// URL percent-decode selection or buffer.
    UrlDecodeText,
    /// HTML-escape selection or buffer (`<`, `>`, `&`, `"`).
    HtmlEscapeText,
    /// HTML-unescape selection or buffer.
    HtmlUnescapeText,
    /// Compute SHA-256 hash of selection or buffer.
    Sha256HashText,
    /// Inspect active buffer in Hex Inspector view.
    ToggleHexView,
    /// Toggle editor Soft Word Wrap (`Alt+Z`).
    ToggleWordWrap,
    /// Toggle rendering visible whitespace characters (`Ctrl+Alt+W` / `Ctrl+K R`).
    ToggleRenderWhitespace,
    /// Toggle gutter line numbers (`Ctrl+Alt+L` / `Ctrl+K I`).
    ToggleLineNumbers,
    /// Toggle offline live spell checking (`F7`).
    ToggleSpellCheck,
    /// Jump to and select the next spelling issue (`Shift+F7`).
    NextSpellIssue,
    /// Jump to the next editor diagnostic (Typst or Spell Check, `F8`).
    NextDiagnostic,
    /// Jump to the previous editor diagnostic (`Shift+F8`).
    PrevDiagnostic,
    /// Open Go to Line / Column modal (`Ctrl+G`).
    OpenGoToLine,
    /// Open the editor right-click context menu at the caret (`Shift+F10`).
    OpenContextMenu,
    /// Save the active buffer to a new disk path via Save As dialog (`Ctrl+Shift+S`).
    SaveFileAs,
    /// Save all modified disk-backed tabs atomically (`Ctrl+K A`).
    SaveAllFiles,
    /// Close all non-pinned tabs in the active Workspace (`Ctrl+Shift+W`).
    CloseAllTabs,
    /// Fold all collapsible blocks in the active editor (`Ctrl+K 0`).
    FoldAll,
    /// Unfold all folded blocks in the active editor (`Ctrl+K J`).
    UnfoldAll,
    /// Fold recursively at the caret (`Ctrl+K [`).
    FoldRecursive,
    /// Unfold recursively at the caret (`Ctrl+K ]`).
    UnfoldRecursive,
    /// Copy the active file's full path (or tab title) to the clipboard (`Ctrl+K L`).
    CopyFilePath,
    /// Close the opened folder and reset the Explorer sidebar (`Ctrl+K F`).
    CloseFolder,
    /// Cycle active tab syntax highlighting language mode (`Ctrl+K M`).
    ChangeLanguageMode,
    /// Navigate back in tab history (`Alt+Left`).
    NavigateBack,
    /// Navigate forward in tab history (`Alt+Right`).
    NavigateForward,
    /// Focus Explorer panel (`Ctrl+Shift+E`).
    FocusExplorer,
    /// Open inline Find in File bar (`Ctrl+F`).
    OpenFindInFile,
    /// Open inline Find & Replace in File bar (`Ctrl+H` / `Alt+Cmd+F`).
    OpenReplaceInFile,
    /// Jump to the next match of the active Find query (`F3`).
    FindNextMatch,
    /// Jump to the previous match of the active Find query (`Shift+F3`).
    FindPrevMatch,
    /// Focus Workspace Search in Files sidebar (`Ctrl+Shift+F`).
    FocusSearch,
    /// Focus Outline & Prose panel (`Ctrl+Shift+O`).
    FocusOutline,
    /// Focus LSP, Mason & Debugger panel (`Ctrl+Shift+X`).
    FocusDiagnostics,
    /// Focus Typst Studio panel (`Ctrl+Shift+Y`).
    FocusTypstStudio,
    /// Focus Buffer Notes panel (`Ctrl+Shift+N`).
    FocusBufferNotes,
    /// Focus Source Control & Multi-Forge panel (`Ctrl+Shift+G`).
    FocusSourceControl,
    /// Run built-in Command Chain: Typst Studio Focus.
    RunChainTypstFocus,
    /// Run built-in Command Chain: Air-Gapped Deep Work.
    RunChainAirGapped,
    /// Open split-preview Fuzzy Picker on workspace files (`Alt+P`).
    OpenFuzzyPickerFiles,
    /// Open split-preview Fuzzy Picker on live workspace grep (`Alt+Shift+P`).
    OpenFuzzyPickerGrep,
    /// Open split-preview Fuzzy Picker on open buffers.
    OpenFuzzyPickerBuffers,
    /// Open split-preview Fuzzy Picker on document symbols.
    OpenFuzzyPickerSymbols,
    /// Open split-preview Fuzzy Picker on Git changed files.
    OpenFuzzyPickerGit,
    /// Open `grug-far`-style Workspace Search & Replace modal (`Ctrl+Shift+R`).
    OpenWorkspaceReplace,
    /// Toggle unified Problems, TODOs & References bottom drawer (`Ctrl+Alt+T`).
    ToggleTroubleDrawer,
    /// Start `flash.nvim`-style label-jump navigation (`Alt+J`).
    StartFlashJump,
    /// Toggle Zen / Focus paragraph dimming (`Alt+Shift+Z`).
    ToggleFocusDimMode,
    /// Toggle universal auto-pairs (`mini.pairs`).
    ToggleAutoPairs,
    /// Surround selection with parentheses `(...)` (`mini.surround`).
    SurroundSelectionParens,
    /// Surround selection with double quotes `"..."` (`mini.surround`).
    SurroundSelectionQuotes,
    /// Surround selection with square brackets `[...]` (`mini.surround`).
    SurroundSelectionBrackets,
    /// Toggle active-line Git blame display (`Ctrl+Alt+B`).
    ToggleGitBlameInline,
    /// Toggle `mini.animate` smooth cursor trail, scroll, panel resize, and modal motion (`Ctrl+Alt+A`).
    ToggleMiniAnimate,
    /// Cycle `mini.animate` cursor animation style (`Comet` -> `Path Line` -> `Glow Pulse`).
    CycleCursorAnimationStyle,
    /// Open the interactive Insert Date, Time & ISO Week Number picker/customizer (`Alt+Shift+D`).
    OpenInsertDateTimeModal,
    /// Immediately insert the current date & time using the user's saved default format (`Ctrl+Shift+Alt+D`).
    QuickInsertDateTime,
    /// Insert or wrap a Markdown `[text](url)` or Typst `#link("url")[text]` link (`Alt+Shift+K`).
    DocInsertLink,
    /// Toggle display math block (`$$...$$` in Markdown, `$ ... $` in Typst, `Alt+Shift+E`).
    DocToggleDisplayMath,
    /// Toggle triple-backtick fenced code block (`Alt+Shift+O`).
    DocToggleCodeBlock,
    /// Toggle blockquote (`> ` in Markdown, `#quote[...]` in Typst, `Alt+Shift+Q`).
    DocToggleBlockquote,
    /// Toggle task checkbox (`- [ ] ` <-> `- [x] `, `Alt+Shift+T`).
    DocToggleTaskCheckbox,
    /// Insert a horizontal rule (`---` in Markdown, `#line(length: 100%)` in Typst, `Alt+Shift+R`).
    DocInsertHorizontalRule,
    /// Set or toggle Heading Level 1 (`# ` / `= `, `Ctrl+Alt+1`).
    DocHeading1,
    /// Set or toggle Heading Level 2 (`## ` / `== `, `Ctrl+Alt+2`).
    DocHeading2,
    /// Set or toggle Heading Level 3 (`### ` / `=== `, `Ctrl+Alt+3`).
    DocHeading3,
    /// Set or toggle Heading Level 4 (`#### ` / `==== `, `Ctrl+Alt+4`).
    DocHeading4,
    /// Set or toggle Heading Level 5 (`##### ` / `===== `, `Ctrl+Alt+5`).
    DocHeading5,
    /// Set or toggle Heading Level 6 (`###### ` / `====== `, `Ctrl+Alt+6`).
    DocHeading6,
    /// Toggle Sticky Scroll pinned scope/heading headers (`Alt+Shift+G`).
    ToggleStickyScroll,
    /// Toggle automatic highlight of matching word/selection under cursor (`highlight-selected`).
    ToggleAutoHighlightWord,
    /// Toggle Rainbow Bracket Pair Colorization & active pair glow.
    ToggleRainbowBrackets,
    /// Toggle Inline Expandable Git Diff Hunk peek (`Alt+F3`).
    ToggleInlineDiffHunk,
    /// Open Interactive Side-by-Side Split Diff (`Ctrl+Alt+V`).
    OpenSplitDiff,
    /// Open Automatic Local History & Unified Git File Timeline (`Alt+Shift+Y`).
    OpenFileTimeline,
    /// Toggle GPU Minimap & Overview Ruler (`Alt+Shift+N`).
    ToggleMinimap,
    /// Toggle Universal Inline Color Swatches (`atom-pigments`).
    TogglePigments,
    /// Open Workspace Project Color Palette modal (`Alt+Shift+V`).
    OpenProjectColorPalette,
    /// Open Zed-style Editable Multibuffer across search, Git diffs & diagnostics (`Ctrl+Alt+G`).
    OpenMultibuffer,
    /// Open VS Code-style Inline Peek Definition overlay (`Alt+F12`).
    PeekDefinition,
    /// Open Workspace Tasks (`tasks.json`) & Auto-Detected Runnables modal (`Ctrl+Alt+R`).
    OpenTasksRunner,
}

/// Static descriptor for a Quick Command entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// Identifier dispatched when selected.
    pub id: CommandId,
    /// User-facing command title.
    pub title: &'static str,
    /// Category badge shown in Quick Commands.
    pub category: &'static str,
    /// Human-readable default shortcut (VS Code mode).
    pub shortcut: &'static str,
}

/// Complete built-in command catalog exposed through Quick Commands (`F2`).
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: CommandId::NewBufferNote,
        title: "New Persistent Buffer Note",
        category: "Notes",
        shortcut: "Ctrl+N",
    },
    CommandSpec {
        id: CommandId::ToggleStartPage,
        title: "Toggle Start Page / Dashboard",
        category: "Workbench",
        shortcut: "Ctrl+Shift+H",
    },
    CommandSpec {
        id: CommandId::NewWorkspace,
        title: "Create New Workspace",
        category: "Workspaces",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::HibernateWorkspaces,
        title: "Hibernate Background Workspaces",
        category: "Workspaces",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::AutoStackByLanguage,
        title: "Auto-Stack Tabs by Language",
        category: "Tabs",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CycleStackDisplayMode,
        title: "Cycle Tab Stack Mode (Two-Level / Accordion / Compact)",
        category: "Tabs",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleTabVisualStyle,
        title: "Toggle Tab Style (Pill / Attached)",
        category: "Tabs",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CycleTileLayout,
        title: "Cycle Tab Tiling (Single / Vertical / Horizontal / Grid)",
        category: "Tiling",
        shortcut: "Ctrl+\\",
    },
    CommandSpec {
        id: CommandId::Untile,
        title: "Untile Active Workspace (Single Pane)",
        category: "Tiling",
        shortcut: "Ctrl+K U",
    },
    CommandSpec {
        id: CommandId::SaveActiveFile,
        title: "Save Active File to Disk",
        category: "File",
        shortcut: "Ctrl+S",
    },
    CommandSpec {
        id: CommandId::OpenFileFromDisk,
        title: "Open File from Disk...",
        category: "File",
        shortcut: "Ctrl+O",
    },
    CommandSpec {
        id: CommandId::OpenFolderFromDisk,
        title: "Open Folder in Sidebar...",
        category: "File",
        shortcut: "Ctrl+K O",
    },
    CommandSpec {
        id: CommandId::OpenScratchHomeFolder,
        title: "Open Scratch / Home Folder in Explorer",
        category: "File",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ChooseScratchHomeFolder,
        title: "Set Scratch / Home Directory...",
        category: "Settings",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::NewScratchFile,
        title: "New Scratch File in Home Folder",
        category: "Notes",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::NextTab,
        title: "Switch to Next Tab",
        category: "Tabs",
        shortcut: "Ctrl+PageDown",
    },
    CommandSpec {
        id: CommandId::PreviousTab,
        title: "Switch to Previous Tab",
        category: "Tabs",
        shortcut: "Ctrl+PageUp",
    },
    CommandSpec {
        id: CommandId::TogglePinActiveTab,
        title: "Pin / Unpin Active Tab",
        category: "Tabs",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CloneActiveTab,
        title: "Clone Active Tab",
        category: "Tabs",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CloseActiveTab,
        title: "Close Active Tab",
        category: "Tabs",
        shortcut: "Ctrl+W",
    },
    CommandSpec {
        id: CommandId::RestoreLastClosed,
        title: "Restore Last Closed Tab or Stack",
        category: "Trash",
        shortcut: "Ctrl+Shift+T",
    },
    CommandSpec {
        id: CommandId::CycleMruTab,
        title: "Switch to Most Recently Used Tab",
        category: "Tabs",
        shortcut: "Ctrl+Tab",
    },
    CommandSpec {
        id: CommandId::CycleInputProfile,
        title: "Switch Input Mode (VS Code / Vim-LazyVim / Hybrid)",
        category: "Modal",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleTerminalDrawer,
        title: "Toggle Integrated Terminal Drawer",
        category: "Terminal",
        shortcut: "Ctrl+`",
    },
    CommandSpec {
        id: CommandId::ToggleSidePanel,
        title: "Toggle Primary Side Bar",
        category: "View",
        shortcut: "Ctrl+B",
    },
    CommandSpec {
        id: CommandId::TogglePanelFloating,
        title: "Toggle Floating / Docked Side Panel",
        category: "View",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleWordCountSummary,
        title: "Document Word Count & Readability Summary",
        category: "Document",
        shortcut: "Ctrl+Shift+C",
    },
    CommandSpec {
        id: CommandId::ToggleBreakMode,
        title: "Break / Zen Mode (Pause Everything)",
        category: "Focus",
        shortcut: "Ctrl+K Z",
    },
    CommandSpec {
        id: CommandId::ToggleOfflineMode,
        title: "Toggle Air-Gapped Offline Mode",
        category: "Privacy",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleScreenCaptureProtection,
        title: "Privacy: Toggle Prevent Screenshots & Screen Recording (Privacy Shield)",
        category: "Privacy",
        shortcut: "Ctrl+Shift+Alt+P",
    },
    CommandSpec {
        id: CommandId::ToggleAppearance,
        title: "Toggle Light / Dark Appearance",
        category: "Theme",
        shortcut: "Ctrl+Alt+D",
    },
    CommandSpec {
        id: CommandId::CycleThemeFamily,
        title: "Cycle OKLCH Theme Family",
        category: "Theme",
        shortcut: "Ctrl+K Ctrl+T",
    },
    CommandSpec {
        id: CommandId::CycleSidebarIconStyle,
        title: "Cycle Left Sidebar Icon Style (4 Designs)",
        category: "Theme",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SaveSessionSnapshot,
        title: "Save Current Session Snapshot",
        category: "Sessions",
        shortcut: "Ctrl+K S",
    },
    CommandSpec {
        id: CommandId::OpenPreviewToSide,
        title: "Open Preview to the Side (Typst / Markdown)",
        category: "Preview",
        shortcut: "Ctrl+K V",
    },
    CommandSpec {
        id: CommandId::CloseActivePreviewTab,
        title: "Close Active Preview Tab",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenTypstSample,
        title: "Open Typst Paper & Live Preview (paper.typ)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CompileTypstNow,
        title: "Typst: Recompile Live Preview",
        category: "Typst",
        shortcut: "F5",
    },
    CommandSpec {
        id: CommandId::ToggleTypstPreviewDarkMode,
        title: "Typst: Toggle Preview Dark Mode",
        category: "Typst",
        shortcut: "Ctrl+K D",
    },
    CommandSpec {
        id: CommandId::ToggleTypstAssist,
        title: "Typst: Autocomplete & Command Documentation",
        category: "Typst",
        shortcut: "Ctrl+Space",
    },
    CommandSpec {
        id: CommandId::FormatTypstDocument,
        title: "Typst: Format Document (Tinymist / typstyle)",
        category: "Typst",
        shortcut: "Alt+Shift+F",
    },
    CommandSpec {
        id: CommandId::ToggleTypstPinMain,
        title: "Typst: Pin / Unpin Main File (tinymist.pinMain)",
        category: "Typst",
        shortcut: "Ctrl+K P",
    },
    CommandSpec {
        id: CommandId::ExportTypstPdf,
        title: "Typst: Export PDF (tinymist.exportPdf)",
        category: "Typst",
        shortcut: "Ctrl+K E",
    },
    CommandSpec {
        id: CommandId::ExportTypstSvg,
        title: "Typst: Export SVG (tinymist.exportSvg)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ExportTypstPng,
        title: "Typst: Export PNG (tinymist.exportPng)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ExportTypstHtml,
        title: "Typst: Export HTML (tinymist.exportHtml)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ClearTypstCache,
        title: "Typst: Clear Compiler Cache (tinymist.clearCache)",
        category: "Typst",
        shortcut: "Ctrl+K C",
    },
    CommandSpec {
        id: CommandId::IncreaseTypstIconSize,
        title: "Typst: Increase Icon & Math Symbol Size",
        category: "Typst",
        shortcut: "Ctrl+Alt+]",
    },
    CommandSpec {
        id: CommandId::DecreaseTypstIconSize,
        title: "Typst: Decrease Icon & Math Symbol Size",
        category: "Typst",
        shortcut: "Ctrl+Alt+[",
    },
    CommandSpec {
        id: CommandId::ResetTypstIconSize,
        title: "Toolbar & Typst: Reset Icon Size (20px)",
        category: "Typst",
        shortcut: "Ctrl+Alt+0",
    },
    CommandSpec {
        id: CommandId::TypstPreviewZoomIn,
        title: "Typst: Zoom In Preview",
        category: "Typst",
        shortcut: "Ctrl+=",
    },
    CommandSpec {
        id: CommandId::TypstPreviewZoomOut,
        title: "Typst: Zoom Out Preview",
        category: "Typst",
        shortcut: "Ctrl+-",
    },
    CommandSpec {
        id: CommandId::TypstPreviewZoomReset,
        title: "Typst: Reset Preview Zoom (100%)",
        category: "Typst",
        shortcut: "Ctrl+0",
    },
    CommandSpec {
        id: CommandId::TypstToggleBold,
        title: "Format: Toggle Bold (Markdown **...** / Typst *...*)",
        category: "Format",
        shortcut: "Ctrl+B / Alt+Shift+B",
    },
    CommandSpec {
        id: CommandId::TypstToggleItalic,
        title: "Format: Toggle Italic (Markdown *...* / Typst _..._)",
        category: "Format",
        shortcut: "Ctrl+I / Alt+Shift+I",
    },
    CommandSpec {
        id: CommandId::TypstToggleUnderline,
        title: "Format: Toggle Underline (<u> / #underline[])",
        category: "Format",
        shortcut: "Ctrl+U / Alt+Shift+U",
    },
    CommandSpec {
        id: CommandId::TypstToggleHighlight,
        title: "Format: Toggle Highlight (==...== / #highlight[])",
        category: "Format",
        shortcut: "Ctrl+Shift+H / Alt+Shift+H",
    },
    CommandSpec {
        id: CommandId::TypstToggleStrike,
        title: "Format: Toggle Strikethrough (~~...~~ / #strike[])",
        category: "Format",
        shortcut: "Alt+S / Ctrl+Shift+U",
    },
    CommandSpec {
        id: CommandId::TypstToggleSuper,
        title: "Format: Toggle Superscript (<sup> / #super[])",
        category: "Format",
        shortcut: "Alt+Shift+=",
    },
    CommandSpec {
        id: CommandId::TypstToggleSub,
        title: "Format: Toggle Subscript (<sub> / #sub[])",
        category: "Format",
        shortcut: "Alt+Shift+-",
    },
    CommandSpec {
        id: CommandId::TypstToggleInlineCode,
        title: "Format: Toggle Inline Code (`code`)",
        category: "Format",
        shortcut: "Ctrl+E / Alt+Shift+C",
    },
    CommandSpec {
        id: CommandId::TypstToggleInlineMath,
        title: "Format: Toggle Inline Math ($expr$)",
        category: "Format",
        shortcut: "Ctrl+M / Alt+Shift+M",
    },
    CommandSpec {
        id: CommandId::TypstHeadingUp,
        title: "Format: Increase Heading Level (Markdown # / Typst =)",
        category: "Format",
        shortcut: "Ctrl+Shift+] / Alt+Shift+]",
    },
    CommandSpec {
        id: CommandId::TypstHeadingDown,
        title: "Format: Decrease Heading Level (Markdown # / Typst =)",
        category: "Format",
        shortcut: "Ctrl+Shift+[ / Alt+Shift+[",
    },
    CommandSpec {
        id: CommandId::TypstCycleList,
        title: "Format: Cycle List Marker (Bullet / Numbered / Task / None)",
        category: "Format",
        shortcut: "Alt+Shift+L",
    },
    CommandSpec {
        id: CommandId::TypstInsertPagebreak,
        title: "Typst: Insert Pagebreak (#pagebreak())",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstInsertMath,
        title: "Format: Insert / Wrap Inline Math ($...$)",
        category: "Format",
        shortcut: "Alt+Shift+M",
    },
    CommandSpec {
        id: CommandId::TypstInsertMatrix,
        title: "Typst: Insert Matrix Snippet (mat(...))",
        category: "Typst",
        shortcut: "Ctrl+Alt+M",
    },
    CommandSpec {
        id: CommandId::TypstToggleMathConceal,
        title: "Typst: Toggle Inline Math Concealing",
        category: "Typst",
        shortcut: "Ctrl+Alt+S",
    },
    CommandSpec {
        id: CommandId::TypstPasteClipboardImage,
        title: "Typst: Paste Clipboard Image to Assets (#image(...))",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstPreviewFitWidth,
        title: "Typst Preview: Fit Width",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstPreviewFitPage,
        title: "Typst Preview: Fit Whole Page",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstPreviewPopOut,
        title: "Typst Preview: Pop Out Window",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstPresentMode,
        title: "Typst Preview: Toggle Presentation / Slide Mode",
        category: "Preview",
        shortcut: "Shift+F5",
    },
    CommandSpec {
        id: CommandId::TypstPreviewSearchToggle,
        title: "Typst Preview: Toggle Rendered Text Search",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstPreviewModeCycle,
        title: "Typst Preview: Cycle Layout Mode (Document / Continuous / Slide)",
        category: "Preview",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstGoToDefinition,
        title: "Typst LSP: Go to Definition",
        category: "Typst",
        shortcut: "F12",
    },
    CommandSpec {
        id: CommandId::TypstCodeActions,
        title: "Typst LSP: Code Actions & Quick Fixes",
        category: "Typst",
        shortcut: "Ctrl+.",
    },
    CommandSpec {
        id: CommandId::TypstRenameSymbol,
        title: "Typst LSP: Rename Symbol",
        category: "Typst",
        shortcut: "Shift+F2",
    },
    CommandSpec {
        id: CommandId::TypstFindReferences,
        title: "Typst LSP: Find All References",
        category: "Typst",
        shortcut: "Shift+F12",
    },
    CommandSpec {
        id: CommandId::TypstSignatureHelp,
        title: "Typst LSP: Show Signature Help",
        category: "Typst",
        shortcut: "Ctrl+Shift+Space",
    },
    CommandSpec {
        id: CommandId::TypstShowHover,
        title: "Typst LSP: Show Interactive Hover",
        category: "Typst",
        shortcut: "Ctrl+K I",
    },
    CommandSpec {
        id: CommandId::TypstPickColor,
        title: "Typst: Pick Color at Cursor (rgb / luma / oklch)",
        category: "Typst",
        shortcut: "Ctrl+Alt+C",
    },
    CommandSpec {
        id: CommandId::TypstToggleHtmlPreview,
        title: "Typst: Toggle Live HTML Preview Mode",
        category: "Typst",
        shortcut: "Ctrl+Alt+H",
    },
    CommandSpec {
        id: CommandId::TypstProfileDocument,
        title: "Typst: Profile Document Compilation (Speedscope Flamegraph)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstOpenExportModal,
        title: "Typst: Open Export Options Modal (PDF/UA, PDF/A, SVG, PNG, HTML)",
        category: "Typst",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstAddReviewComment,
        title: "Typst Review: Add Comment at Cursor",
        category: "Review",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TypstSaveSnapshot,
        title: "Typst Review: Save Document Revision Snapshot",
        category: "Review",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleSmoothScrolling,
        title: "View: Toggle Smooth Scrolling",
        category: "View",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleRememberLastSession,
        title: "Session: Toggle Remember Last Workspace & Document",
        category: "Workspaces",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenMarkdownSample,
        title: "Open Markdown Guide & NSH Live Preview (guide.md)",
        category: "Markdown",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::CycleMarkdownViewMode,
        title: "Cycle Markdown View (Split / Preview Only / Source)",
        category: "Markdown",
        shortcut: "Ctrl+Shift+M",
    },
    CommandSpec {
        id: CommandId::ToggleSettingsModal,
        title: "Open Settings (Typst & Tinymist Binary Paths)",
        category: "Settings",
        shortcut: "Ctrl+,",
    },
    CommandSpec {
        id: CommandId::FocusExplorer,
        title: "Focus Explorer Panel",
        category: "Panels",
        shortcut: "Ctrl+Shift+E",
    },
    CommandSpec {
        id: CommandId::OpenFindInFile,
        title: "Find in File",
        category: "Search",
        shortcut: "Ctrl+F",
    },
    CommandSpec {
        id: CommandId::OpenReplaceInFile,
        title: "Find and Replace in File",
        category: "Search",
        shortcut: "Ctrl+H",
    },
    CommandSpec {
        id: CommandId::FindNextMatch,
        title: "Find Next Match",
        category: "Search",
        shortcut: "F3",
    },
    CommandSpec {
        id: CommandId::FindPrevMatch,
        title: "Find Previous Match",
        category: "Search",
        shortcut: "Shift+F3",
    },
    CommandSpec {
        id: CommandId::FocusSearch,
        title: "Search in Files (Workspace Sidebar)",
        category: "Search",
        shortcut: "Ctrl+Shift+F",
    },
    CommandSpec {
        id: CommandId::FocusOutline,
        title: "Focus Outline & Prose Panel",
        category: "Panels",
        shortcut: "Ctrl+Shift+O",
    },
    CommandSpec {
        id: CommandId::FocusDiagnostics,
        title: "Focus Run, LSP & Debugger Panel",
        category: "Panels",
        shortcut: "Ctrl+Shift+D",
    },
    CommandSpec {
        id: CommandId::FocusTypstStudio,
        title: "Focus Typst Studio (Tinymist)",
        category: "Typst",
        shortcut: "Ctrl+Shift+X",
    },
    CommandSpec {
        id: CommandId::FocusBufferNotes,
        title: "Focus Buffer Notes Panel",
        category: "Notes",
        shortcut: "Ctrl+Shift+N",
    },
    CommandSpec {
        id: CommandId::FocusSourceControl,
        title: "Focus Source Control & Forges",
        category: "Git",
        shortcut: "Ctrl+Shift+G",
    },
    CommandSpec {
        id: CommandId::OpenRustSample,
        title: "Open Sample: Rust (main.rs)",
        category: "Sample",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenPythonSample,
        title: "Open Sample: Python (script.py)",
        category: "Sample",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenOilDirectory,
        title: "Edit Workspace Directory as Buffer (oil.nvim)",
        category: "Explorer",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SortLinesAscending,
        title: "Sort Lines Ascending (A → Z)",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SortLinesDescending,
        title: "Sort Lines Descending (Z → A)",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SortLinesNumeric,
        title: "Sort Lines Numerically",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::DeduplicateLines,
        title: "Remove Duplicate Lines",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::RemoveEmptyLines,
        title: "Remove Empty Lines",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ReverseLines,
        title: "Reverse Line Order",
        category: "Line Ops",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::JoinLines,
        title: "Join Lines",
        category: "Line Ops",
        shortcut: "Ctrl+Alt+J",
    },
    CommandSpec {
        id: CommandId::WrapLines80,
        title: "Wrap Lines at 80 Columns",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TrimTrailingWhitespace,
        title: "Trim Trailing Whitespace",
        category: "Line Ops",
        shortcut: "Ctrl+K X",
    },
    CommandSpec {
        id: CommandId::CollapseWhitespace,
        title: "Collapse Multiple Spaces",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::NumberLines,
        title: "Number Lines (1. 2. 3.)",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleBulletLines,
        title: "Toggle Bullet List (- )",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleQuoteLines,
        title: "Toggle Blockquote (> )",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SmartQuotes,
        title: "Convert to Smart Curly Quotes",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::StraightenQuotes,
        title: "Straighten Curly Quotes",
        category: "Writing",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SlugifyText,
        title: "Slugify Text (url-friendly)",
        category: "Transform",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformTitleCase,
        title: "Transform to Title Case (Smart AP/Chicago)",
        category: "Case",
        shortcut: "Ctrl+Shift+Alt+T",
    },
    CommandSpec {
        id: CommandId::TransformUppercase,
        title: "Transform to UPPERCASE",
        category: "Case",
        shortcut: "Ctrl+Shift+Alt+U",
    },
    CommandSpec {
        id: CommandId::TransformLowercase,
        title: "Transform to lowercase",
        category: "Case",
        shortcut: "Ctrl+Shift+Alt+L",
    },
    CommandSpec {
        id: CommandId::TransformSentenceCase,
        title: "Transform to Sentence case",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformCamelCase,
        title: "Transform to camelCase",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformPascalCase,
        title: "Transform to PascalCase",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformSnakeCase,
        title: "Transform to snake_case",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformKebabCase,
        title: "Transform to kebab-case",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformConstantCase,
        title: "Transform to CONSTANT_CASE",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::TransformInvertCase,
        title: "Invert Case",
        category: "Case",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::FormatJsonBuffer,
        title: "Format JSON (Pretty)",
        category: "Transform",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::MinifyJsonBuffer,
        title: "Minify JSON",
        category: "Transform",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::Base64EncodeText,
        title: "Base64 Encode",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::Base64DecodeText,
        title: "Base64 Decode",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::UrlEncodeText,
        title: "URL Encode",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::UrlDecodeText,
        title: "URL Decode",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::HtmlEscapeText,
        title: "HTML Escape",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::HtmlUnescapeText,
        title: "HTML Unescape",
        category: "Encode",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::Sha256HashText,
        title: "Compute SHA-256 Hash",
        category: "Hash",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleWordWrap,
        title: "View: Toggle Word Wrap",
        category: "View",
        shortcut: "Alt+Z",
    },
    CommandSpec {
        id: CommandId::ToggleRenderWhitespace,
        title: "View: Toggle Render Whitespace",
        category: "View",
        shortcut: "Ctrl+Alt+W",
    },
    CommandSpec {
        id: CommandId::ToggleLineNumbers,
        title: "View: Toggle Line Numbers",
        category: "View",
        shortcut: "Ctrl+Alt+L",
    },
    CommandSpec {
        id: CommandId::ToggleSpellCheck,
        title: "Writing: Toggle Offline Spell Check",
        category: "Writing",
        shortcut: "F7",
    },
    CommandSpec {
        id: CommandId::NextSpellIssue,
        title: "Writing: Jump to Next Spelling Issue",
        category: "Writing",
        shortcut: "Shift+F7",
    },
    CommandSpec {
        id: CommandId::NextDiagnostic,
        title: "Go to Next Problem / Diagnostic",
        category: "Navigation",
        shortcut: "F8",
    },
    CommandSpec {
        id: CommandId::PrevDiagnostic,
        title: "Go to Previous Problem / Diagnostic",
        category: "Navigation",
        shortcut: "Shift+F8",
    },
    CommandSpec {
        id: CommandId::OpenGoToLine,
        title: "Go to Line / Column...",
        category: "Navigation",
        shortcut: "Ctrl+G",
    },
    CommandSpec {
        id: CommandId::OpenContextMenu,
        title: "Open Editor Context Menu",
        category: "Edit",
        shortcut: "Shift+F10",
    },
    CommandSpec {
        id: CommandId::SaveFileAs,
        title: "File: Save As...",
        category: "File",
        shortcut: "Ctrl+Shift+S",
    },
    CommandSpec {
        id: CommandId::SaveAllFiles,
        title: "File: Save All Modified Files",
        category: "File",
        shortcut: "Ctrl+K A",
    },
    CommandSpec {
        id: CommandId::CloseAllTabs,
        title: "Close All Tabs in Workspace",
        category: "Tabs",
        shortcut: "Ctrl+Shift+W",
    },
    CommandSpec {
        id: CommandId::FoldAll,
        title: "Fold All Regions",
        category: "Folding",
        shortcut: "Ctrl+K 0",
    },
    CommandSpec {
        id: CommandId::UnfoldAll,
        title: "Unfold All Regions",
        category: "Folding",
        shortcut: "Ctrl+K J",
    },
    CommandSpec {
        id: CommandId::FoldRecursive,
        title: "Fold Recursively at Cursor",
        category: "Folding",
        shortcut: "Ctrl+K [",
    },
    CommandSpec {
        id: CommandId::UnfoldRecursive,
        title: "Unfold Recursively at Cursor",
        category: "Folding",
        shortcut: "Ctrl+K ]",
    },
    CommandSpec {
        id: CommandId::CopyFilePath,
        title: "Copy Path of Active File",
        category: "File",
        shortcut: "Ctrl+K L",
    },
    CommandSpec {
        id: CommandId::CloseFolder,
        title: "Close Workspace Folder",
        category: "File",
        shortcut: "Ctrl+K F",
    },
    CommandSpec {
        id: CommandId::ChangeLanguageMode,
        title: "Change Language Mode",
        category: "Editor",
        shortcut: "Ctrl+K M",
    },
    CommandSpec {
        id: CommandId::NavigateBack,
        title: "Navigate Back in Tab History",
        category: "Navigation",
        shortcut: "Alt+Left",
    },
    CommandSpec {
        id: CommandId::NavigateForward,
        title: "Navigate Forward in Tab History",
        category: "Navigation",
        shortcut: "Alt+Right",
    },
    CommandSpec {
        id: CommandId::ToggleHexView,
        title: "Toggle Hex Inspector View",
        category: "Inspector",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::RunChainTypstFocus,
        title: "Command Chain: Typst Studio Focus",
        category: "Chain",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::RunChainAirGapped,
        title: "Command Chain: Air-Gapped Deep Work",
        category: "Chain",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleQuickCommands,
        title: "Quick Commands",
        category: "Workbench",
        shortcut: "F2",
    },
    CommandSpec {
        id: CommandId::ToggleTabList,
        title: "Open Tab List Dropdown (Search Open & Closed Tabs)",
        category: "Workbench",
        shortcut: "Ctrl+Shift+A",
    },
    CommandSpec {
        id: CommandId::OpenFuzzyPickerFiles,
        title: "Fuzzy Picker: Find Files",
        category: "Picker",
        shortcut: "Alt+P",
    },
    CommandSpec {
        id: CommandId::OpenFuzzyPickerGrep,
        title: "Fuzzy Picker: Live Grep Workspace",
        category: "Picker",
        shortcut: "Alt+Shift+P",
    },
    CommandSpec {
        id: CommandId::OpenFuzzyPickerBuffers,
        title: "Fuzzy Picker: Open Buffers",
        category: "Picker",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenFuzzyPickerSymbols,
        title: "Fuzzy Picker: Document Symbols",
        category: "Picker",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenFuzzyPickerGit,
        title: "Fuzzy Picker: Git Changed Files",
        category: "Picker",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenWorkspaceReplace,
        title: "Workspace Search & Replace (grug-far)",
        category: "Search",
        shortcut: "Ctrl+Shift+R",
    },
    CommandSpec {
        id: CommandId::ToggleTroubleDrawer,
        title: "Toggle Problems, TODOs & References Drawer (Trouble)",
        category: "Diagnostics",
        shortcut: "Ctrl+Alt+T",
    },
    CommandSpec {
        id: CommandId::StartFlashJump,
        title: "Flash Jump: Label Navigation",
        category: "Navigation",
        shortcut: "Alt+J",
    },
    CommandSpec {
        id: CommandId::ToggleFocusDimMode,
        title: "Toggle Zen Focus Paragraph Dimming",
        category: "View",
        shortcut: "Alt+Shift+Z",
    },
    CommandSpec {
        id: CommandId::ToggleAutoPairs,
        title: "Toggle Universal Auto-Pairs",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SurroundSelectionParens,
        title: "Surround Selection with Parentheses (...)",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SurroundSelectionQuotes,
        title: "Surround Selection with Double Quotes \"...\"",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::SurroundSelectionBrackets,
        title: "Surround Selection with Square Brackets [...]",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleGitBlameInline,
        title: "Toggle Active-Line Git Blame",
        category: "Git",
        shortcut: "Ctrl+Alt+B",
    },
    CommandSpec {
        id: CommandId::ToggleMiniAnimate,
        title: "Toggle Mini Animate (Smooth Cursor, Panels & Modals)",
        category: "View",
        shortcut: "Ctrl+Alt+A",
    },
    CommandSpec {
        id: CommandId::CycleCursorAnimationStyle,
        title: "Mini Animate: Cycle Cursor Style (Comet / Path Line / Glow)",
        category: "View",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenInsertDateTimeModal,
        title: "Insert Date, Time & Week Number (Presets & Customizer...)",
        category: "Insert",
        shortcut: "Alt+Shift+D",
    },
    CommandSpec {
        id: CommandId::QuickInsertDateTime,
        title: "Quick Insert Date & Time (Default Format)",
        category: "Insert",
        shortcut: "Ctrl+Shift+Alt+D",
    },
    CommandSpec {
        id: CommandId::DocInsertLink,
        title: "Format: Insert / Wrap Link ([text](url) / #link)",
        category: "Format",
        shortcut: "Alt+Shift+K",
    },
    CommandSpec {
        id: CommandId::DocToggleDisplayMath,
        title: "Format: Toggle Display Math Block ($$...$$ / $ ... $)",
        category: "Format",
        shortcut: "Alt+Shift+E",
    },
    CommandSpec {
        id: CommandId::DocToggleCodeBlock,
        title: "Format: Toggle Fenced Code Block (```...```)",
        category: "Format",
        shortcut: "Alt+Shift+O",
    },
    CommandSpec {
        id: CommandId::DocToggleBlockquote,
        title: "Format: Toggle Blockquote (> / #quote[])",
        category: "Format",
        shortcut: "Alt+Shift+Q",
    },
    CommandSpec {
        id: CommandId::DocToggleTaskCheckbox,
        title: "Format: Toggle Task Checkbox (- [ ] / - [x])",
        category: "Format",
        shortcut: "Alt+C / Alt+Shift+T",
    },
    CommandSpec {
        id: CommandId::DocInsertHorizontalRule,
        title: "Format: Insert Horizontal Rule (--- / #line)",
        category: "Format",
        shortcut: "Alt+Shift+R",
    },
    CommandSpec {
        id: CommandId::DocHeading1,
        title: "Format: Toggle Heading 1 (# / =)",
        category: "Format",
        shortcut: "Ctrl+Alt+1",
    },
    CommandSpec {
        id: CommandId::DocHeading2,
        title: "Format: Toggle Heading 2 (## / ==)",
        category: "Format",
        shortcut: "Ctrl+Alt+2",
    },
    CommandSpec {
        id: CommandId::DocHeading3,
        title: "Format: Toggle Heading 3 (### / ===)",
        category: "Format",
        shortcut: "Ctrl+Alt+3",
    },
    CommandSpec {
        id: CommandId::DocHeading4,
        title: "Format: Toggle Heading 4 (#### / ====)",
        category: "Format",
        shortcut: "Ctrl+Alt+4",
    },
    CommandSpec {
        id: CommandId::DocHeading5,
        title: "Format: Toggle Heading 5 (##### / =====)",
        category: "Format",
        shortcut: "Ctrl+Alt+5",
    },
    CommandSpec {
        id: CommandId::DocHeading6,
        title: "Format: Toggle Heading 6 (###### / ======)",
        category: "Format",
        shortcut: "Ctrl+Alt+6",
    },
    CommandSpec {
        id: CommandId::ToggleStickyScroll,
        title: "View: Toggle Sticky Scroll (Code Scopes & Headings)",
        category: "View",
        shortcut: "Alt+Shift+G",
    },
    CommandSpec {
        id: CommandId::ToggleAutoHighlightWord,
        title: "Editor: Toggle Auto-Highlight Matching Word",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleRainbowBrackets,
        title: "Editor: Toggle Rainbow Bracket Pair Colorization",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::ToggleInlineDiffHunk,
        title: "Git: Peek Inline Diff Hunk (Stage / Revert)",
        category: "Git",
        shortcut: "Alt+F3",
    },
    CommandSpec {
        id: CommandId::OpenSplitDiff,
        title: "Diff: Open Side-by-Side Split Diff (Git / Disk / Tabs / Clipboard)",
        category: "Diff",
        shortcut: "Ctrl+Alt+V",
    },
    CommandSpec {
        id: CommandId::OpenFileTimeline,
        title: "Timeline: Open Local History & Git File Timeline",
        category: "Timeline",
        shortcut: "Alt+Shift+Y",
    },
    CommandSpec {
        id: CommandId::ToggleMinimap,
        title: "View: Toggle GPU Minimap & Overview Ruler",
        category: "View",
        shortcut: "Alt+Shift+N",
    },
    CommandSpec {
        id: CommandId::TogglePigments,
        title: "Editor: Toggle Universal Inline Color Swatches (Pigments)",
        category: "Editor",
        shortcut: "",
    },
    CommandSpec {
        id: CommandId::OpenProjectColorPalette,
        title: "Colors: Show Project Color Palette (Pigments)",
        category: "Colors",
        shortcut: "Alt+Shift+V",
    },
    CommandSpec {
        id: CommandId::OpenMultibuffer,
        title: "Multibuffer: Open Editable Multi-File View (Search / Git / Diagnostics)",
        category: "Navigation",
        shortcut: "Ctrl+Alt+G",
    },
    CommandSpec {
        id: CommandId::PeekDefinition,
        title: "Peek: Inline Peek Definition",
        category: "Navigation",
        shortcut: "Alt+F12",
    },
    CommandSpec {
        id: CommandId::OpenTasksRunner,
        title: "Tasks: Run Workspace Task or Cursor Runnable (tasks.json)",
        category: "Tasks",
        shortcut: "Ctrl+Alt+R",
    },
];

/// Inline evaluation result for Quick Commands (`=` math, `emmet:` expansion, `sym:` Typst symbol).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickEval {
    /// Short badge label (`Math`, `Emmet`, `Typst Symbol`).
    pub badge: &'static str,
    /// Computed result string.
    pub output: String,
}

/// Evaluates Quick Commands special prefixes:
/// - `= <expr>` -> inline arithmetic calculator
/// - `emmet: <abbr>` -> native pure-Rust Emmet HTML expander
/// - `sym: <query>` -> Typst 103-symbol catalog search
#[must_use]
pub fn eval_quick_input(input: &str) -> Option<QuickEval> {
    let trimmed = input.trim();
    if let Some(res) = eval_inline_calc(trimmed) {
        return Some(QuickEval {
            badge: "Math",
            output: res,
        });
    }
    if let Some(abbr) = trimmed.strip_prefix("emmet:").map(str::trim)
        && !abbr.is_empty()
        && let Some(html) = ecclesia_ext::expand_emmet(abbr)
    {
        return Some(QuickEval {
            badge: "Emmet",
            output: html,
        });
    }
    if let Some(sym_q) = trimmed.strip_prefix("sym:").map(str::trim)
        && !sym_q.is_empty()
    {
        let hits = ecclesia_typst::search_symbols(sym_q, 1);
        if let Some(first) = hits.first() {
            return Some(QuickEval {
                badge: "Typst Symbol",
                output: format!(
                    "{}  →  {}  ({})",
                    first.unicode, first.typst_name, first.description
                ),
            });
        }
    }
    None
}

/// Parses a VS Code-style Go-to-Line query (`"42"`, `":42"`, `"42:10"`, `"42,10"`) into
/// zero-based `(line, column)` coordinates.
#[must_use]
pub fn parse_go_to_line_query(input: &str) -> Option<(u32, u32)> {
    let trimmed = input.trim().trim_start_matches(':').trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((line_part, col_part)) = trimmed.split_once(':').or_else(|| trimmed.split_once(','))
    {
        let line_1 = line_part.trim().parse::<u32>().ok()?;
        let col_1 = col_part.trim().parse::<u32>().unwrap_or(1);
        Some((line_1.saturating_sub(1), col_1.saturating_sub(1)))
    } else {
        let line_1 = trimmed.parse::<u32>().ok()?;
        Some((line_1.saturating_sub(1), 0))
    }
}

const MAX_CALC_DEPTH: usize = 64;

/// Evaluates an inline calculator expression prefixed with `=` (e.g., `= 1920 * 9 / 16`).
#[must_use]
pub fn eval_inline_calc(input: &str) -> Option<String> {
    let expr = input.trim().strip_prefix('=')?.trim();
    if expr.is_empty() {
        return None;
    }
    let mut rest = expr.as_bytes();
    let val = parse_add_sub(&mut rest, 0)?;
    skip_ws(&mut rest);
    if !rest.is_empty() || !val.is_finite() {
        return None;
    }
    const MAX_SAFE_INT: f64 = 9_007_199_254_740_991.0; // 2^53 - 1
    if (val - val.round()).abs() < 1e-9 && val.abs() <= MAX_SAFE_INT {
        Some(format!("{}", val.round() as i64))
    } else if val.abs() >= 1e15 {
        Some(format!("{val:.4e}"))
    } else {
        Some(
            format!("{val:.4}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned(),
        )
    }
}

fn skip_ws(s: &mut &[u8]) {
    while let Some(&b) = s.first() {
        if b.is_ascii_whitespace() {
            *s = &s[1..];
        } else {
            break;
        }
    }
}

fn parse_add_sub(s: &mut &[u8], depth: usize) -> Option<f64> {
    if depth > MAX_CALC_DEPTH {
        return None;
    }
    let mut lhs = parse_mul_div(s, depth + 1)?;
    loop {
        skip_ws(s);
        match s.first().copied() {
            Some(b'+') => {
                *s = &s[1..];
                lhs += parse_mul_div(s, depth + 1)?;
            }
            Some(b'-') => {
                *s = &s[1..];
                lhs -= parse_mul_div(s, depth + 1)?;
            }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_mul_div(s: &mut &[u8], depth: usize) -> Option<f64> {
    if depth > MAX_CALC_DEPTH {
        return None;
    }
    let mut lhs = parse_atom(s, depth + 1)?;
    loop {
        skip_ws(s);
        match s.first().copied() {
            Some(b'*') => {
                *s = &s[1..];
                lhs *= parse_atom(s, depth + 1)?;
            }
            Some(b'/') => {
                *s = &s[1..];
                let rhs = parse_atom(s, depth + 1)?;
                if rhs == 0.0 {
                    return None;
                }
                lhs /= rhs;
            }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_atom(s: &mut &[u8], depth: usize) -> Option<f64> {
    if depth > MAX_CALC_DEPTH {
        return None;
    }
    skip_ws(s);
    if s.first() == Some(&b'(') {
        *s = &s[1..];
        let val = parse_add_sub(s, depth + 1)?;
        skip_ws(s);
        if s.first() == Some(&b')') {
            *s = &s[1..];
            return Some(val);
        }
        return None;
    }
    if s.first() == Some(&b'-') {
        *s = &s[1..];
        return Some(-parse_atom(s, depth + 1)?);
    }
    let start = *s;
    let mut len = 0;
    while len < start.len() && (start[len].is_ascii_digit() || start[len] == b'.') {
        len += 1;
    }
    if len == 0 {
        return None;
    }
    let num_str = std::str::from_utf8(&start[..len]).ok()?;
    *s = &start[len..];
    num_str.parse::<f64>().ok()
}

/// Subsequence fuzzy filter for Quick Commands, returning matches sorted by relevance.
#[must_use]
pub fn filter_commands(query: &str) -> Vec<CommandSpec> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return COMMANDS.to_vec();
    }
    let mut scored: Vec<(i32, CommandSpec)> = COMMANDS
        .iter()
        .copied()
        .filter_map(|cmd| {
            let hay = format!("{} {}", cmd.category, cmd.title).to_ascii_lowercase();
            fuzzy_score(&hay, &q).map(|score| (score, cmd))
        })
        .collect();
    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
    scored.into_iter().map(|(_, c)| c).collect()
}

fn fuzzy_score(haystack: &str, needle: &str) -> Option<i32> {
    let mut score = 0_i32;
    let mut hay_iter = haystack.chars().enumerate();
    let mut last_idx: Option<usize> = None;
    for nc in needle.chars() {
        let (idx, _) = hay_iter.find(|&(_, hc)| hc == nc)?;
        score += 10;
        if let Some(prev) = last_idx
            && idx == prev + 1
        {
            score += 15;
        }
        last_idx = Some(idx);
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_calculator_evaluates_expressions() {
        assert_eq!(eval_inline_calc("= 1920 * 9 / 16").as_deref(), Some("1080"));
        assert_eq!(eval_inline_calc("= (2 + 3) * 4").as_deref(), Some("20"));
        assert_eq!(eval_inline_calc("= 1 / 0"), None);
    }

    #[test]
    fn quick_eval_handles_emmet_and_typst_symbols() {
        let emmet = eval_quick_input("emmet: ul>li*2").expect("emmet");
        assert_eq!(emmet.badge, "Emmet");
        assert!(emmet.output.contains("<li></li>"));

        let sym = eval_quick_input("sym: alpha").expect("typst sym");
        assert_eq!(sym.badge, "Typst Symbol");
        assert!(sym.output.contains("alpha"));
    }

    #[test]
    fn fuzzy_filter_ranks_matching_commands() {
        let matches = filter_commands("break");
        assert_eq!(matches[0].id, CommandId::ToggleBreakMode);
    }

    #[test]
    fn catalog_has_unique_ids_and_titles_including_typst_parity_commands() {
        use std::collections::HashSet;

        let mut seen_ids = HashSet::new();
        let mut seen_titles = HashSet::new();
        for spec in COMMANDS {
            assert!(
                seen_ids.insert(spec.id),
                "duplicate CommandId in COMMANDS: {:?}",
                spec.id
            );
            assert!(
                !spec.title.trim().is_empty(),
                "empty title for {:?}",
                spec.id
            );
            assert!(
                seen_titles.insert(spec.title),
                "duplicate title in COMMANDS: {:?}",
                spec.title
            );
        }

        let expected = [
            CommandId::TypstToggleBold,
            CommandId::TypstToggleItalic,
            CommandId::TypstToggleUnderline,
            CommandId::TypstToggleHighlight,
            CommandId::TypstToggleStrike,
            CommandId::TypstToggleSuper,
            CommandId::TypstToggleSub,
            CommandId::TypstToggleInlineCode,
            CommandId::TypstToggleInlineMath,
            CommandId::TypstHeadingUp,
            CommandId::TypstHeadingDown,
            CommandId::TypstCycleList,
            CommandId::TypstInsertPagebreak,
            CommandId::TypstInsertMath,
            CommandId::TypstInsertMatrix,
            CommandId::TypstToggleMathConceal,
            CommandId::TypstPasteClipboardImage,
            CommandId::TypstPreviewFitWidth,
            CommandId::TypstPreviewFitPage,
            CommandId::TypstPreviewPopOut,
            CommandId::TypstPresentMode,
            CommandId::TypstPreviewSearchToggle,
            CommandId::TypstPreviewModeCycle,
            CommandId::TypstGoToDefinition,
            CommandId::TypstCodeActions,
            CommandId::TypstRenameSymbol,
            CommandId::TypstFindReferences,
            CommandId::TypstSignatureHelp,
            CommandId::TypstShowHover,
            CommandId::TypstPickColor,
            CommandId::TypstToggleHtmlPreview,
            CommandId::TypstProfileDocument,
            CommandId::TypstOpenExportModal,
            CommandId::TypstAddReviewComment,
            CommandId::TypstSaveSnapshot,
            CommandId::ToggleSmoothScrolling,
            CommandId::ToggleRememberLastSession,
            CommandId::OpenFuzzyPickerFiles,
            CommandId::OpenFuzzyPickerGrep,
            CommandId::OpenFuzzyPickerBuffers,
            CommandId::OpenFuzzyPickerSymbols,
            CommandId::OpenFuzzyPickerGit,
            CommandId::OpenWorkspaceReplace,
            CommandId::ToggleTroubleDrawer,
            CommandId::StartFlashJump,
            CommandId::ToggleFocusDimMode,
            CommandId::ToggleAutoPairs,
            CommandId::SurroundSelectionParens,
            CommandId::SurroundSelectionQuotes,
            CommandId::SurroundSelectionBrackets,
            CommandId::ToggleGitBlameInline,
            CommandId::ToggleMiniAnimate,
            CommandId::CycleCursorAnimationStyle,
            CommandId::OpenInsertDateTimeModal,
            CommandId::QuickInsertDateTime,
            CommandId::ToggleScreenCaptureProtection,
        ];
        for id in expected {
            assert!(seen_ids.contains(&id), "missing {id:?} in COMMANDS");
        }
    }
}
