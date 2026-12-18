//! Vivaldi-inspired workbench state model: Workspaces, Colored Tab Stacks (Two-Level,
//! Accordion, Compact), Tab Tiling, Recently Closed Trash, Command Chains, Saved Sessions,
//! Mouse/Rocker Gestures, and all 10 Side Panels.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// Unique identifier for an open editor or note tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TabId(pub u64);

/// Unique identifier for a colored tab stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StackId(pub u64);

/// Unique identifier for a Vivaldi-style Workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceId(pub u64);

/// Built-in 10 side panels mounted on the thin vertical icon rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SidePanel {
    /// 1. File Explorer & Worktree (with `oil.nvim` editable directory mode).
    Explorer,
    /// 2. Window & Workspaces tree (Workspaces -> Pinned -> Stacks -> Tabs -> Trash).
    Workspaces,
    /// 3. Persistent Buffer Notes (SQLite WAL + FTS5 + Global/Workspace + AES-256-GCM lock).
    BufferNotes,
    /// 4. Search, Replace & Notepad++ Power Tools (Line/Column/Transforms/5-Color Marks/Hex).
    Search,
    /// 5. Source Control, Git Graph, 3-Way Merge & Multi-Forge (GitHub/GitLab/Gitea/Bitbucket).
    SourceControl,
    /// 6. Typst & Tinymist Studio (Live Preview, Symbols/Detypify, Packages, Export, Outline).
    TypstStudio,
    /// 7. Outline, Symbols, Breadcrumbs, Code Folds & Prose Readability Analytics.
    Outline,
    /// 8. LSP 3.18 Diagnostics, `:Mason` Toolchains & DAP Debugger Breakpoints/Launch.
    Diagnostics,
    /// 9. Sessions, Command Chains, Input Profiles, Security Trust & Vault.
    Sessions,
    /// 10. Integrated Terminal (VT100/OSC 133) & `NetGate`-guarded Web/Docs Inspector.
    Terminal,
}

impl SidePanel {
    /// All 10 side panels in rail order.
    pub const ALL: [Self; 10] = [
        Self::Explorer,
        Self::Workspaces,
        Self::BufferNotes,
        Self::Search,
        Self::SourceControl,
        Self::TypstStudio,
        Self::Outline,
        Self::Diagnostics,
        Self::Sessions,
        Self::Terminal,
    ];

    /// Short uppercase section header for the drawer.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Explorer => "EXPLORER",
            Self::Workspaces => "WORKSPACES & WINDOWS",
            Self::BufferNotes => "BUFFER NOTES",
            Self::Search => "SEARCH IN FILES",
            Self::SourceControl => "SOURCE CONTROL & FORGES",
            Self::TypstStudio => "TYPST STUDIO (TINYMIST)",
            Self::Outline => "OUTLINE & PROSE",
            Self::Diagnostics => "LSP, MASON & DEBUGGER",
            Self::Sessions => "SESSIONS, CHAINS & SECURITY",
            Self::Terminal => "TERMINAL & NETWORK",
        }
    }

    /// Concise tooltip label for the icon rail.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Explorer",
            Self::Workspaces => "Workspaces",
            Self::BufferNotes => "Buffer Notes",
            Self::Search => "Search in Files",
            Self::SourceControl => "Source Control",
            Self::TypstStudio => "Typst Studio",
            Self::Outline => "Outline & Prose",
            Self::Diagnostics => "LSP & Debugger",
            Self::Sessions => "Sessions & Chains",
            Self::Terminal => "Terminal & Net",
        }
    }
}

/// Docked vs Floating (auto-close on outside click) side panel behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PanelBehavior {
    /// Pushes the editor canvas aside cleanly.
    #[default]
    Docked,
    /// Floats over the editor canvas with subtle shadow and auto-closes on focus loss.
    Floating,
}

/// Tab bar placement edge (Vivaldi signature feature).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TabBarPosition {
    /// Integrated top title bar strip (default).
    #[default]
    Top,
    /// Vertical tree strip on the left.
    Left,
    /// Vertical tree strip on the right.
    Right,
    /// Bottom strip above the status bar.
    Bottom,
}

/// Visual tab style (detached rounded pills vs flush attached tabs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TabVisualStyle {
    /// Detached rounded pills.
    #[default]
    Vivaldi,
    /// Flush attached tabs fused with the editor top edge.
    Chrome,
}

impl TabVisualStyle {
    /// User-facing short display label for this tab style.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Vivaldi => "Pill",
            Self::Chrome => "Attached",
        }
    }
}

/// How Colored Tab Stacks render in the tab strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StackDisplayMode {
    /// Secondary sub-row beneath the primary strip for the active stack (default).
    #[default]
    TwoLevel,
    /// Inline collapsible group chip with colored underline.
    Accordion,
    /// Single compact pill with segmented tab pips.
    Compact,
}

/// Tab tiling layout inside the active workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TileLayout {
    /// Single full-width editor canvas.
    #[default]
    Single,
    /// Side-by-side vertical split (ideal for code + Typst live preview or diffs).
    Vertical,
    /// Top/bottom horizontal split.
    Horizontal,
    /// 2x2 grid tiling for up to 4 simultaneous buffers.
    Grid,
}

impl TileLayout {
    /// Human-readable short status label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::Vertical => "Tile Vertical",
            Self::Horizontal => "Tile Horizontal",
            Self::Grid => "Tile Grid",
        }
    }

    /// Cycles through tiling modes (`Single -> Vertical -> Horizontal -> Grid -> Single`).
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Single => Self::Vertical,
            Self::Vertical => Self::Horizontal,
            Self::Horizontal => Self::Grid,
            Self::Grid => Self::Single,
        }
    }
}

/// OKLCH-calibrated stack badge colors matching `DESIGN.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StackColor {
    /// Cobalt blue.
    Blue,
    /// Deep teal.
    Teal,
    /// Emerald green.
    Emerald,
    /// Warm amber.
    Amber,
    /// Crimson rose.
    Rose,
    /// Royal violet.
    Violet,
    /// Slate indigo.
    Indigo,
    /// Neutral slate.
    Slate,
}

impl StackColor {
    /// All available stack colors.
    pub const ALL: [Self; 8] = [
        Self::Blue,
        Self::Teal,
        Self::Emerald,
        Self::Amber,
        Self::Rose,
        Self::Violet,
        Self::Indigo,
        Self::Slate,
    ];

    /// Display name for the Edit Stack dialog.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Teal => "Teal",
            Self::Emerald => "Emerald",
            Self::Amber => "Amber",
            Self::Rose => "Rose",
            Self::Violet => "Violet",
            Self::Indigo => "Indigo",
            Self::Slate => "Slate",
        }
    }

    /// sRGB hex value used for stack pills and underlines.
    #[must_use]
    pub const fn hex(self) -> u32 {
        match self {
            Self::Blue => 0x3B82F6,
            Self::Teal => 0x14B8A6,
            Self::Emerald => 0x10B981,
            Self::Amber => 0xF59E0B,
            Self::Rose => 0xF43F5E,
            Self::Violet => 0x8B5CF6,
            Self::Indigo => 0x6366F1,
            Self::Slate => 0x64748B,
        }
    }
}

/// Kind of content backing a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabKind {
    /// Disk-backed source file (or sample file before first save).
    File {
        /// Optional path on disk.
        path: Option<String>,
    },
    /// Persistent Notepad++-style Buffer Note backed by `ecclesia-notes`.
    BufferNote {
        /// UUID string in `ecclesia-notes::NotesStore`.
        note_id: String,
        /// Whether this note is Global or scoped to its Workspace.
        global: bool,
    },
    /// Native Typst Live Preview paired with a source tab.
    TypstPreview {
        /// Source tab ID being live-previewed.
        source_tab: TabId,
    },
    /// Hex binary inspector tab.
    HexInspector,
    /// `oil.nvim` editable directory buffer.
    DirectoryBuffer {
        /// Directory path being edited as text.
        dir_path: String,
    },
}

/// A single open buffer tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorTab {
    /// Stable tab identifier.
    pub id: TabId,
    /// Workspace owning this tab.
    pub workspace_id: WorkspaceId,
    /// Optional colored tab stack membership.
    pub stack_id: Option<StackId>,
    /// Display title shown in the tab strip.
    pub title: String,
    /// Highlighting language alias (e.g. `"rust"`, `"typst"`, `"python"`, `"markdown"`).
    pub language: String,
    /// Buffer text content (unloaded to `None` when hibernated and backed by disk/notes).
    pub content: String,
    /// Kind of tab backing.
    pub kind: TabKind,
    /// Pinned tabs stay compact at the start of the strip and resist accidental close.
    pub pinned: bool,
    /// Unsaved edits dot indicator.
    pub dirty: bool,
    /// Hibernated tabs release caches until re-focused.
    pub hibernated: bool,
    /// Optional per-tab accent color swatch (`EcclesiaPDF` "Change Tab Color" parity).
    #[serde(default)]
    pub tab_color: Option<StackColor>,
}

/// A colored group of related tabs (Vivaldi Tab Stack).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabStack {
    /// Stable stack identifier.
    pub id: StackId,
    /// Workspace owning this stack.
    pub workspace_id: WorkspaceId,
    /// User-facing stack label.
    pub name: String,
    /// Accent color for badge & underline.
    pub color: StackColor,
    /// Whether collapsed in Accordion mode.
    pub collapsed: bool,
}

/// Automatic workspace routing rule (e.g. `*.typ` -> `Typst Papers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRule {
    /// File extension or path substring trigger (e.g. `".typ"` or `"/docs/"`).
    pub pattern: String,
    /// Target workspace to open matching files in.
    pub target_workspace: WorkspaceId,
}

/// A Vivaldi-style Workspace isolating tabs, stacks, tiling, and optional identity/accent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Stable workspace identifier.
    pub id: WorkspaceId,
    /// Display name shown in the Workspace Switcher pill.
    pub name: String,
    /// Short icon badge text or symbol name.
    pub badge: String,
    /// Optional custom emoji/symbol icon chosen in Edit Workspace (`None` uses deterministic Phosphor SVG).
    #[serde(default)]
    pub custom_icon: Option<String>,
    /// Optional accent color for this workspace.
    pub color: StackColor,
    /// Active tiling layout inside this workspace.
    pub tile_layout: TileLayout,
    /// Currently tiled tab IDs (when `tile_layout != TileLayout::Single`).
    pub tiled_tabs: Vec<TabId>,
    /// Active tab within this workspace.
    pub active_tab: Option<TabId>,
    /// Whether this workspace is hibernated (strictly `true` for every non-active workspace).
    pub hibernated: bool,
    /// Optional Forge/Git identity profile name bound to this workspace.
    pub identity_profile: Option<String>,
}

/// Entry stored in the Recently Closed Trash so tabs and entire stacks can be restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClosedItem {
    /// A single closed tab.
    SingleTab(EditorTab),
    /// An entire closed tab stack with all its tabs.
    Stack {
        /// Stack metadata.
        stack: TabStack,
        /// Tabs that belonged to the stack in order.
        tabs: Vec<EditorTab>,
    },
}

/// A composable Vivaldi Command Chain executing multiple commands sequentially.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandChain {
    /// Unique chain identifier.
    pub id: String,
    /// Display title shown in Quick Commands (`F2`) and Sessions panel.
    pub name: String,
    /// Ordered command keys to execute (e.g. `"open_typst"`, `"tile_vertical"`).
    pub steps: Vec<String>,
    /// Short explanation of what the chain automates.
    pub description: String,
}

/// Named snapshot of all Workspaces, Stacks, Tabs, and Tiling layouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSession {
    /// Session name (e.g. `"Paper Writing + Rust Core"`).
    pub name: String,
    /// Timestamp string (local or ISO-8601).
    pub created_at: String,
    /// Captured workspaces.
    pub workspaces: Vec<Workspace>,
    /// Captured tab stacks.
    pub stacks: Vec<TabStack>,
    /// Captured tabs.
    pub tabs: Vec<EditorTab>,
    /// Active workspace at save time.
    pub active_workspace: WorkspaceId,
}

/// Mouse stroke direction for Vivaldi-style Mouse Gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GestureDirection {
    /// Pointer moved upward.
    Up,
    /// Pointer moved downward.
    Down,
    /// Pointer moved left.
    Left,
    /// Pointer moved right.
    Right,
}

/// Recognized mouse or rocker gesture action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GestureAction {
    /// Close active tab (`Down -> Right`).
    CloseTab,
    /// Switch to previous tab (`Left`).
    PreviousTab,
    /// Switch to next tab (`Right`).
    NextTab,
    /// Create new Buffer Note (`Up`).
    NewBufferNote,
    /// Toggle side panel (`Down`).
    ToggleSidePanel,
    /// Reopen last closed tab (`Up -> Left`).
    ReopenClosedTab,
    /// Toggle Break Mode (`Down -> Up`).
    ToggleBreakMode,
}

/// Recognizes a Vivaldi-style mouse gesture sequence from cardinal directions.
#[must_use]
pub fn recognize_mouse_gesture(trail: &[GestureDirection]) -> Option<GestureAction> {
    use GestureDirection::{Down, Left, Right, Up};
    match trail {
        [Down, Right] => Some(GestureAction::CloseTab),
        [Left] => Some(GestureAction::PreviousTab),
        [Right] => Some(GestureAction::NextTab),
        [Up] => Some(GestureAction::NewBufferNote),
        [Down] => Some(GestureAction::ToggleSidePanel),
        [Up, Left] => Some(GestureAction::ReopenClosedTab),
        [Down, Up] => Some(GestureAction::ToggleBreakMode),
        _ => None,
    }
}

/// Complete reactive workbench state for an Ecclesia Editor window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchState {
    next_id: u64,
    /// All workspaces in display order (`Default Workspace` is always first).
    pub workspaces: Vec<Workspace>,
    /// Currently active workspace.
    pub active_workspace: WorkspaceId,
    /// All tab stacks across workspaces.
    pub stacks: Vec<TabStack>,
    /// All open tabs across workspaces.
    pub tabs: Vec<EditorTab>,
    /// MRU tab activation history (most recent at the back).
    pub mru_history: Vec<TabId>,
    /// Recently closed tabs & stacks (newest at the back).
    pub closed_trash: Vec<ClosedItem>,
    /// Workspace auto-routing rules.
    pub rules: Vec<WorkspaceRule>,
    /// User-defined and built-in Command Chains.
    pub command_chains: Vec<CommandChain>,
    /// Named saved sessions.
    pub saved_sessions: Vec<SavedSession>,
    /// Tab bar placement edge.
    pub tab_bar_position: TabBarPosition,
    /// Visual tab style (Vivaldi vs Chrome).
    pub tab_style: TabVisualStyle,
    /// Stack display mode (Two-Level default, Accordion, Compact).
    pub stack_display_mode: StackDisplayMode,
    /// Docked vs Floating side panel behavior.
    pub panel_behavior: PanelBehavior,
}

impl WorkbenchState {
    /// Creates a batteries-included starter workbench with `Default Workspace`, `Typst Studio`,
    /// a colored stack, sample buffers, and built-in Command Chains.
    #[must_use]
    pub fn starter(rust_sample: &str, typst_sample: &str, python_sample: &str) -> Self {
        let default_ws = WorkspaceId(1);
        let writing_ws = WorkspaceId(2);
        let core_stack = StackId(10);

        let rust_tab = TabId(100);
        let py_tab = TabId(101);
        let typst_tab = TabId(102);

        let workspaces = vec![
            Workspace {
                id: default_ws,
                name: "Default Workspace".to_owned(),
                badge: "CORE".to_owned(),
                custom_icon: None,
                color: StackColor::Blue,
                tile_layout: TileLayout::Single,
                tiled_tabs: Vec::new(),
                active_tab: Some(rust_tab),
                hibernated: false,
                identity_profile: Some("personal-github".to_owned()),
            },
            Workspace {
                id: writing_ws,
                name: "Typst Papers".to_owned(),
                badge: "TYP".to_owned(),
                custom_icon: None,
                color: StackColor::Teal,
                tile_layout: TileLayout::Vertical,
                tiled_tabs: vec![typst_tab],
                active_tab: Some(typst_tab),
                hibernated: false,
                identity_profile: Some("academic-gitlab".to_owned()),
            },
        ];

        let stacks = vec![TabStack {
            id: core_stack,
            workspace_id: default_ws,
            name: "Core Engine".to_owned(),
            color: StackColor::Indigo,
            collapsed: false,
        }];

        let tabs = vec![
            EditorTab {
                id: rust_tab,
                workspace_id: default_ws,
                stack_id: Some(core_stack),
                title: "main.rs".to_owned(),
                language: "rust".to_owned(),
                content: rust_sample.to_owned(),
                kind: TabKind::File { path: None },
                pinned: false,
                dirty: false,
                hibernated: false,
                tab_color: None,
            },
            EditorTab {
                id: py_tab,
                workspace_id: default_ws,
                stack_id: Some(core_stack),
                title: "script.py".to_owned(),
                language: "python".to_owned(),
                content: python_sample.to_owned(),
                kind: TabKind::File { path: None },
                pinned: false,
                dirty: false,
                hibernated: false,
                tab_color: None,
            },
            EditorTab {
                id: typst_tab,
                workspace_id: writing_ws,
                stack_id: None,
                title: "paper.typ".to_owned(),
                language: "typst".to_owned(),
                content: typst_sample.to_owned(),
                kind: TabKind::File { path: None },
                pinned: true,
                dirty: false,
                hibernated: false,
                tab_color: None,
            },
        ];

        let rules = vec![WorkspaceRule {
            pattern: ".typ".to_owned(),
            target_workspace: writing_ws,
        }];

        let command_chains = vec![
            CommandChain {
                id: "typst-studio-focus".to_owned(),
                name: "Typst Studio Focus".to_owned(),
                steps: vec![
                    "open_typst".to_owned(),
                    "tile_vertical".to_owned(),
                    "panel_typst".to_owned(),
                ],
                description: "Opens Typst document, tiles live preview side-by-side, and focuses Typst Studio.".to_owned(),
            },
            CommandChain {
                id: "air-gapped-deep-work".to_owned(),
                name: "Air-Gapped Deep Work".to_owned(),
                steps: vec!["enable_offline".to_owned(), "close_side_panel".to_owned()],
                description: "Enables Air-Gapped Offline Mode and hides chrome drawers for distraction-free writing.".to_owned(),
            },
        ];

        let mut state = Self {
            next_id: 200,
            workspaces,
            active_workspace: default_ws,
            stacks,
            tabs,
            mru_history: vec![py_tab, typst_tab, rust_tab],
            closed_trash: Vec::new(),
            rules,
            command_chains,
            saved_sessions: Vec::new(),
            tab_bar_position: TabBarPosition::Top,
            tab_style: TabVisualStyle::Vivaldi,
            stack_display_mode: StackDisplayMode::TwoLevel,
            panel_behavior: PanelBehavior::Docked,
        };
        state.enforce_strict_workspace_hibernation();
        state
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Returns the currently active [`Workspace`].
    #[must_use]
    pub fn current_workspace(&self) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_workspace)
    }

    /// Returns `true` when `id` is the single currently active workspace.
    #[must_use]
    pub fn is_workspace_active(&self, id: WorkspaceId) -> bool {
        self.active_workspace == id
    }

    /// Returns `true` when `tab_id` exists and belongs to the currently active workspace.
    #[must_use]
    pub fn is_tab_in_active_workspace(&self, tab_id: TabId) -> bool {
        self.tabs
            .iter()
            .any(|t| t.id == tab_id && t.workspace_id == self.active_workspace)
    }

    /// Collects all [`TabId`]s belonging to the currently active workspace.
    #[must_use]
    pub fn active_workspace_tab_ids(&self) -> HashSet<TabId> {
        self.tabs
            .iter()
            .filter(|t| t.workspace_id == self.active_workspace)
            .map(|t| t.id)
            .collect()
    }

    /// Returns `true` when at least one tab in the currently active workspace is a Typst document.
    #[must_use]
    pub fn active_workspace_has_typst(&self) -> bool {
        self.tabs.iter().any(|t| {
            t.workspace_id == self.active_workspace
                && crate::preview_tabs::is_typst_document(&t.language, &t.title)
        })
    }

    /// Returns `true` iff every non-active workspace and every tab outside `active_workspace`
    /// is hibernated, while `active_workspace` and all of its tabs are awake.
    #[must_use]
    pub fn is_strictly_hibernated(&self) -> bool {
        let active = self.active_workspace;
        let ws_ok = self
            .workspaces
            .iter()
            .all(|w| (w.id == active && !w.hibernated) || (w.id != active && w.hibernated));
        let tabs_ok = self.tabs.iter().all(|t| {
            (t.workspace_id == active && !t.hibernated)
                || (t.workspace_id != active && t.hibernated)
        });
        ws_ok && tabs_ok
    }

    /// Enforces the strict single-active-workspace hibernation invariant:
    /// - Only `self.active_workspace` and its tabs remain awake (`hibernated = false`).
    /// - Every other workspace and EVERY tab outside `self.active_workspace` (including pinned
    ///   tabs) is marked `hibernated = true` so inactive workspaces have 0 activity.
    ///
    /// Returns the number of tabs that transitioned from awake to hibernated.
    pub fn enforce_strict_workspace_hibernation(&mut self) -> usize {
        let active = self.active_workspace;
        let mut newly_hibernated_tabs = 0;
        for ws in &mut self.workspaces {
            ws.hibernated = ws.id != active;
        }
        for tab in &mut self.tabs {
            let should_hibernate = tab.workspace_id != active;
            if should_hibernate && !tab.hibernated {
                newly_hibernated_tabs += 1;
            }
            tab.hibernated = should_hibernate;
        }
        newly_hibernated_tabs
    }

    /// Returns all tabs belonging to `workspace_id`, with pinned tabs ordered first.
    #[must_use]
    pub fn workspace_tabs(&self, workspace_id: WorkspaceId) -> Vec<&EditorTab> {
        let mut pinned: Vec<&EditorTab> = self
            .tabs
            .iter()
            .filter(|t| t.workspace_id == workspace_id && t.pinned)
            .collect();
        let unpinned: Vec<&EditorTab> = self
            .tabs
            .iter()
            .filter(|t| t.workspace_id == workspace_id && !t.pinned)
            .collect();
        pinned.extend(unpinned);
        pinned
    }

    /// Counts open tabs in `workspace_id`.
    #[must_use]
    pub fn workspace_tab_count(&self, workspace_id: WorkspaceId) -> usize {
        self.tabs
            .iter()
            .filter(|t| t.workspace_id == workspace_id)
            .count()
    }

    /// Returns the active [`EditorTab`] in the current workspace, falling back to its first tab.
    #[must_use]
    pub fn active_tab(&self) -> Option<&EditorTab> {
        let active_id = self.current_workspace().and_then(|w| w.active_tab);
        active_id
            .and_then(|id| self.tabs.iter().find(|t| t.id == id))
            .or_else(|| {
                self.tabs
                    .iter()
                    .find(|t| t.workspace_id == self.active_workspace)
            })
    }

    /// Returns a mutable reference to the active [`EditorTab`].
    pub fn active_tab_mut(&mut self) -> Option<&mut EditorTab> {
        let active_id = self.active_tab().map(|t| t.id)?;
        self.tabs.iter_mut().find(|t| t.id == active_id)
    }

    /// Resolves which workspace should own a newly opened file using [`WorkspaceRule`]s.
    #[must_use]
    pub fn route_workspace_for_title(&self, title: &str) -> WorkspaceId {
        for rule in &self.rules {
            if title.contains(&rule.pattern)
                && self
                    .workspaces
                    .iter()
                    .any(|w| w.id == rule.target_workspace)
            {
                return rule.target_workspace;
            }
        }
        self.active_workspace
    }

    /// Creates a new named Workspace and switches to it.
    pub fn create_workspace(&mut self, name: impl Into<String>, color: StackColor) -> WorkspaceId {
        let id = WorkspaceId(self.alloc_id());
        let name = name.into();
        let badge = workspace_badge_from_name(&name);
        self.workspaces.push(Workspace {
            id,
            name,
            badge,
            custom_icon: None,
            color,
            tile_layout: TileLayout::Single,
            tiled_tabs: Vec::new(),
            active_tab: None,
            hibernated: false,
            identity_profile: None,
        });
        self.active_workspace = id;
        self.enforce_strict_workspace_hibernation();
        id
    }

    /// Reorders `self.workspaces` vertically by `steps` slots (clamped to `0..len`),
    /// returning `true` when workspace `id` actually changed position.
    pub fn step_workspace_by(&mut self, id: WorkspaceId, steps: isize) -> bool {
        if steps == 0 || self.workspaces.len() <= 1 {
            return false;
        }
        let Some(from) = self.workspaces.iter().position(|w| w.id == id) else {
            return false;
        };
        let max_idx = (self.workspaces.len() - 1) as isize;
        let to = (from as isize + steps).clamp(0, max_idx) as usize;
        if to == from {
            return false;
        }
        let ws = self.workspaces.remove(from);
        self.workspaces.insert(to, ws);
        true
    }

    /// Shifts workspace `id` earlier (`-1`) or later (`+1`) in the workspace list.
    pub fn shift_workspace(&mut self, id: WorkspaceId, delta: isize) -> bool {
        self.step_workspace_by(id, delta)
    }

    /// Updates a workspace's display name, optional custom emoji icon, and accent color.
    ///
    /// If `name` is empty or whitespace-only, preserves the existing non-empty name
    /// (falling back to `"Workspace"`).
    pub fn restyle_workspace(
        &mut self,
        id: WorkspaceId,
        name: String,
        custom_icon: Option<String>,
        color: StackColor,
    ) {
        let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == id) else {
            return;
        };
        if !name.trim().is_empty() {
            ws.name = name;
        } else if ws.name.trim().is_empty() {
            ws.name = "Workspace".to_owned();
        }
        ws.badge = workspace_badge_from_name(&ws.name);
        ws.custom_icon = custom_icon.filter(|s| !s.trim().is_empty());
        ws.color = color;
    }

    /// Returns the workspace adjacent to `id`: the one immediately before `id`, or the one
    /// immediately after `id` when `id` is first in the list. Returns `None` when fewer than
    /// two workspaces exist or `id` is not found.
    #[must_use]
    pub fn neighbour_workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        if self.workspaces.len() <= 1 {
            return None;
        }
        let idx = self.workspaces.iter().position(|w| w.id == id)?;
        if idx > 0 {
            self.workspaces.get(idx - 1)
        } else {
            self.workspaces.get(1)
        }
    }

    /// Deletes workspace `id` (requiring at least two workspaces in the workbench).
    ///
    /// When `move_tabs_to_neighbour` is `true`, reassigns all tabs and stacks owned by `id` to
    /// its neighbour workspace (populating `neighbour.active_tab` if unset). Otherwise, pushes
    /// closed tabs into [`Self::closed_trash`] (re-homed to the neighbour so later restoration
    /// lands in a valid workspace) and drops `id`'s tabs and stacks. If `id` was active, switches
    /// [`Self::active_workspace`] to the neighbour and returns `Some(self.active_workspace)`.
    pub fn delete_workspace(
        &mut self,
        id: WorkspaceId,
        move_tabs_to_neighbour: bool,
    ) -> Option<WorkspaceId> {
        if self.workspaces.len() <= 1 {
            return None;
        }
        let neighbour_id = self.neighbour_workspace(id)?.id;
        let deleted_active = self
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .and_then(|w| w.active_tab);

        if move_tabs_to_neighbour {
            let first_moved = self
                .tabs
                .iter()
                .find(|t| t.workspace_id == id)
                .map(|t| t.id);
            let wake = self.active_workspace == id || self.active_workspace == neighbour_id;
            for tab in &mut self.tabs {
                if tab.workspace_id == id {
                    tab.workspace_id = neighbour_id;
                    if wake {
                        tab.hibernated = false;
                    }
                }
            }
            for stack in &mut self.stacks {
                if stack.workspace_id == id {
                    stack.workspace_id = neighbour_id;
                }
            }
            let fallback_tab = deleted_active.or(first_moved);
            if let Some(neighbour) = self.workspaces.iter_mut().find(|w| w.id == neighbour_id)
                && neighbour.active_tab.is_none()
            {
                neighbour.active_tab = fallback_tab;
            }
        } else {
            let mut closed_tabs = Vec::new();
            self.tabs.retain(|t| {
                if t.workspace_id == id {
                    let mut moved_to_trash = t.clone();
                    moved_to_trash.workspace_id = neighbour_id;
                    moved_to_trash.stack_id = None;
                    moved_to_trash.pinned = false;
                    closed_tabs.push(moved_to_trash);
                    false
                } else {
                    true
                }
            });
            for closed in closed_tabs {
                self.mru_history.retain(|&tid| tid != closed.id);
                self.closed_trash.push(ClosedItem::SingleTab(closed));
            }
            self.stacks.retain(|s| s.workspace_id != id);
        }

        self.rules.retain(|r| r.target_workspace != id);
        self.workspaces.retain(|w| w.id != id);
        if self.active_workspace == id {
            self.switch_workspace(neighbour_id);
        } else {
            self.enforce_strict_workspace_hibernation();
        }
        Some(self.active_workspace)
    }

    /// Switches active workspace, waking it and strictly hibernating every other workspace.
    pub fn switch_workspace(&mut self, id: WorkspaceId) {
        if self.workspaces.iter().any(|w| w.id == id) {
            self.active_workspace = id;
            self.enforce_strict_workspace_hibernation();
        }
    }

    /// Hibernates every non-active workspace and all of its tabs (including pinned tabs)
    /// so only the active workspace stays awake.
    pub fn hibernate_background_workspaces(&mut self) -> usize {
        self.enforce_strict_workspace_hibernation()
    }

    /// Opens a new tab in the active (or rule-routed) workspace and focuses it.
    pub fn open_tab(
        &mut self,
        title: impl Into<String>,
        language: impl Into<String>,
        content: impl Into<String>,
        kind: TabKind,
        use_rules: bool,
    ) -> TabId {
        let title = title.into();
        let ws_id = if use_rules {
            self.route_workspace_for_title(&title)
        } else {
            self.active_workspace
        };
        let id = TabId(self.alloc_id());
        self.tabs.push(EditorTab {
            id,
            workspace_id: ws_id,
            stack_id: None,
            title,
            language: language.into(),
            content: content.into(),
            kind,
            pinned: false,
            dirty: false,
            hibernated: false,
            tab_color: None,
        });
        self.activate_tab(id);
        id
    }

    /// Focuses `tab_id`, switching workspaces and waking the tab if needed.
    pub fn activate_tab(&mut self, tab_id: TabId) {
        let Some(ws_id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.workspace_id)
        else {
            return;
        };
        self.active_workspace = ws_id;
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == ws_id) {
            ws.active_tab = Some(tab_id);
        }
        self.enforce_strict_workspace_hibernation();
        self.mru_history.retain(|&id| id != tab_id);
        self.mru_history.push(tab_id);
    }

    /// Cycles to the most recently used tab other than the active tab.
    pub fn cycle_mru_tab(&mut self) -> Option<TabId> {
        if self.mru_history.len() < 2 {
            return None;
        }
        let target = self.mru_history[self.mru_history.len() - 2];
        self.activate_tab(target);
        Some(target)
    }

    /// Toggles pin state on `tab_id`.
    pub fn toggle_pin(&mut self, tab_id: TabId) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.pinned = !tab.pinned;
        }
    }

    /// Clones `tab_id` into a new tab right alongside it.
    pub fn clone_tab(&mut self, tab_id: TabId) -> Option<TabId> {
        let orig = self.tabs.iter().find(|t| t.id == tab_id)?.clone();
        let new_id = TabId(self.alloc_id());
        let mut copy = orig;
        copy.id = new_id;
        copy.title = format!("{} (copy)", copy.title);
        copy.pinned = false;
        self.tabs.push(copy);
        self.activate_tab(new_id);
        Some(new_id)
    }

    /// Looks up an open [`EditorTab`] by `tab_id`.
    #[must_use]
    pub fn tab_by_id(&self, tab_id: TabId) -> Option<&EditorTab> {
        self.tabs.iter().find(|t| t.id == tab_id)
    }

    /// Sets or clears the per-tab accent color swatch on `tab_id`.
    pub fn set_tab_color(&mut self, tab_id: TabId, color: Option<StackColor>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.tab_color = color;
        }
    }

    /// Returns `true` when at least one other unpinned tab exists in `tab_id`'s workspace.
    #[must_use]
    pub fn can_close_others(&self, tab_id: TabId) -> bool {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return false;
        };
        self.tabs
            .iter()
            .any(|t| t.workspace_id == ws_id && t.id != tab_id && !t.pinned)
    }

    /// Closes every unpinned tab in `tab_id`'s workspace except `tab_id`, activates `tab_id`,
    /// and returns the closed [`TabId`]s.
    pub fn close_other_tabs(&mut self, tab_id: TabId) -> Vec<TabId> {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return Vec::new();
        };
        let to_close: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|t| t.workspace_id == ws_id && t.id != tab_id && !t.pinned)
            .map(|t| t.id)
            .collect();
        let mut closed = Vec::with_capacity(to_close.len());
        for cid in to_close {
            if self.close_tab(cid) {
                closed.push(cid);
            }
        }
        self.activate_tab(tab_id);
        closed
    }

    /// Returns `true` when at least one unpinned tab appears to the right of `tab_id` in strip order.
    #[must_use]
    pub fn can_close_right(&self, tab_id: TabId) -> bool {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return false;
        };
        let ordered = self.workspace_tabs(ws_id);
        let Some(idx) = ordered.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        ordered[idx + 1..].iter().any(|t| !t.pinned)
    }

    /// Closes all unpinned tabs to the right of `tab_id` in visual strip order.
    pub fn close_tabs_to_right(&mut self, tab_id: TabId) -> Vec<TabId> {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return Vec::new();
        };
        let to_close: Vec<TabId> = {
            let ordered = self.workspace_tabs(ws_id);
            let Some(idx) = ordered.iter().position(|t| t.id == tab_id) else {
                return Vec::new();
            };
            ordered[idx + 1..]
                .iter()
                .filter(|t| !t.pinned)
                .map(|t| t.id)
                .collect()
        };
        let mut closed = Vec::with_capacity(to_close.len());
        for cid in to_close {
            if self.close_tab(cid) {
                closed.push(cid);
            }
        }
        closed
    }

    /// Returns `true` when at least one unpinned tab appears to the left of `tab_id` in strip order.
    #[must_use]
    pub fn can_close_left(&self, tab_id: TabId) -> bool {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return false;
        };
        let ordered = self.workspace_tabs(ws_id);
        let Some(idx) = ordered.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        ordered[..idx].iter().any(|t| !t.pinned)
    }

    /// Closes all unpinned tabs to the left of `tab_id` in visual strip order.
    pub fn close_tabs_to_left(&mut self, tab_id: TabId) -> Vec<TabId> {
        let Some(ws_id) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return Vec::new();
        };
        let to_close: Vec<TabId> = {
            let ordered = self.workspace_tabs(ws_id);
            let Some(idx) = ordered.iter().position(|t| t.id == tab_id) else {
                return Vec::new();
            };
            ordered[..idx]
                .iter()
                .filter(|t| !t.pinned)
                .map(|t| t.id)
                .collect()
        };
        let mut closed = Vec::with_capacity(to_close.len());
        for cid in to_close {
            if self.close_tab(cid) {
                closed.push(cid);
            }
        }
        closed
    }

    /// Closes all unpinned tabs in `ws_id` and returns their [`TabId`]s.
    pub fn close_all_unpinned_in_workspace(&mut self, ws_id: WorkspaceId) -> Vec<TabId> {
        let to_close: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|t| t.workspace_id == ws_id && !t.pinned)
            .map(|t| t.id)
            .collect();
        let mut closed = Vec::with_capacity(to_close.len());
        for cid in to_close {
            if self.close_tab(cid) {
                closed.push(cid);
            }
        }
        closed
    }

    /// Moves `tab_id` into existing workspace `target_ws`, detaching it from any old stack/tile
    /// slot and focusing it inside `target_ws` (`EcclesiaPDF` "Move to Workspace" parity).
    pub fn move_tab_to_workspace(&mut self, tab_id: TabId, target_ws: WorkspaceId) -> bool {
        if !self.workspaces.iter().any(|w| w.id == target_ws) {
            return false;
        }
        let Some(old_ws) = self.tab_by_id(tab_id).map(|t| t.workspace_id) else {
            return false;
        };
        if old_ws == target_ws {
            return false;
        }
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.workspace_id = target_ws;
            tab.stack_id = None;
            tab.hibernated = false;
        }
        let fallback_old = self
            .tabs
            .iter()
            .find(|t| t.workspace_id == old_ws)
            .map(|t| t.id);
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == old_ws) {
            ws.tiled_tabs.retain(|&id| id != tab_id);
            if ws.active_tab == Some(tab_id) {
                ws.active_tab = fallback_old;
            }
        }
        if let Some(dest) = self.workspaces.iter_mut().find(|w| w.id == target_ws) {
            dest.active_tab = Some(tab_id);
        }
        self.enforce_strict_workspace_hibernation();
        true
    }

    /// Creates a new Workspace, moves `tab_id` into it, and switches to that new Workspace.
    pub fn move_tab_to_new_workspace(&mut self, tab_id: TabId) -> Option<WorkspaceId> {
        self.tab_by_id(tab_id)?;
        let n = self.workspaces.len() + 1;
        let color = StackColor::ALL[(n - 1) % StackColor::ALL.len()];
        let prev_ws = self.active_workspace;
        let new_ws = self.create_workspace(format!("Workspace {n}"), color);
        self.active_workspace = prev_ws;
        let _ = self.move_tab_to_workspace(tab_id, new_ws);
        self.switch_workspace(new_ws);
        Some(new_ws)
    }

    /// Closes a tab (unless pinned) and pushes it to the Recently Closed Trash.
    pub fn close_tab(&mut self, tab_id: TabId) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        if self.tabs[pos].pinned {
            return false;
        }
        let removed = self.tabs.remove(pos);
        let ws_id = removed.workspace_id;
        self.mru_history.retain(|&id| id != tab_id);
        self.closed_trash.push(ClosedItem::SingleTab(removed));

        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == ws_id) {
            ws.tiled_tabs.retain(|&id| id != tab_id);
            if ws.active_tab == Some(tab_id) {
                ws.active_tab = self
                    .tabs
                    .iter()
                    .find(|t| t.workspace_id == ws_id)
                    .map(|t| t.id);
            }
        }
        true
    }

    /// Closes an entire colored stack and records it as a single restorable Trash entry.
    pub fn close_stack(&mut self, stack_id: StackId) -> bool {
        let Some(stack_pos) = self.stacks.iter().position(|s| s.id == stack_id) else {
            return false;
        };
        let has_pinned = self
            .tabs
            .iter()
            .any(|t| t.stack_id == Some(stack_id) && t.pinned);
        let stack = if has_pinned {
            self.stacks[stack_pos].clone()
        } else {
            self.stacks.remove(stack_pos)
        };
        let ws_id = stack.workspace_id;
        let mut removed_tabs = Vec::new();
        self.tabs.retain(|t| {
            if t.stack_id == Some(stack_id) && !t.pinned {
                removed_tabs.push(t.clone());
                false
            } else {
                true
            }
        });
        for t in &removed_tabs {
            self.mru_history.retain(|&id| id != t.id);
        }
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == ws_id) {
            ws.tiled_tabs
                .retain(|id| !removed_tabs.iter().any(|t| t.id == *id));
            if ws
                .active_tab
                .is_some_and(|aid| removed_tabs.iter().any(|t| t.id == aid))
            {
                ws.active_tab = self
                    .tabs
                    .iter()
                    .find(|t| t.workspace_id == ws_id)
                    .map(|t| t.id);
            }
        }
        if !removed_tabs.is_empty() {
            self.closed_trash.push(ClosedItem::Stack {
                stack,
                tabs: removed_tabs,
            });
        }
        true
    }

    /// Restores the most recently closed tab or stack from Trash.
    pub fn restore_last_closed(&mut self) -> bool {
        let Some(last_idx) = self.closed_trash.len().checked_sub(1) else {
            return false;
        };
        self.restore_closed_at(last_idx)
    }

    /// Restores a specific entry by `index` in `closed_trash` and activates it.
    pub fn restore_closed_at(&mut self, index: usize) -> bool {
        if index >= self.closed_trash.len() {
            return false;
        }
        let item = self.closed_trash.remove(index);
        match item {
            ClosedItem::SingleTab(tab) => {
                let id = tab.id;
                let ws_id = tab.workspace_id;
                if self.workspaces.iter().any(|w| w.id == ws_id) {
                    self.active_workspace = ws_id;
                }
                self.tabs.push(tab);
                self.activate_tab(id);
                true
            }
            ClosedItem::Stack { stack, tabs } => {
                let ws_id = stack.workspace_id;
                if self.workspaces.iter().any(|w| w.id == ws_id) {
                    self.active_workspace = ws_id;
                }
                self.stacks.push(stack);
                let last_id = tabs.last().map(|t| t.id);
                self.tabs.extend(tabs);
                if let Some(id) = last_id {
                    self.activate_tab(id);
                } else {
                    self.enforce_strict_workspace_hibernation();
                }
                true
            }
        }
    }

    /// Creates a new Colored Tab Stack in the active workspace from `tab_ids`.
    pub fn create_stack(
        &mut self,
        name: impl Into<String>,
        color: StackColor,
        tab_ids: &[TabId],
    ) -> StackId {
        let id = StackId(self.alloc_id());
        let ws = self.active_workspace;
        self.stacks.push(TabStack {
            id,
            workspace_id: ws,
            name: name.into(),
            color,
            collapsed: false,
        });
        for tab in &mut self.tabs {
            if tab_ids.contains(&tab.id) && tab.workspace_id == ws {
                tab.stack_id = Some(id);
            }
        }
        id
    }

    /// Automatically groups unstacked tabs in the active workspace by programming language.
    pub fn stack_active_workspace_by_language(&mut self) -> usize {
        let ws = self.active_workspace;
        let mut by_lang: HashMap<String, Vec<TabId>> = HashMap::new();
        for tab in &self.tabs {
            if tab.workspace_id == ws && tab.stack_id.is_none() {
                by_lang
                    .entry(tab.language.clone())
                    .or_default()
                    .push(tab.id);
            }
        }
        let mut created = 0;
        let mut color_idx = self.stacks.len();
        for (lang, ids) in by_lang {
            if ids.len() >= 2 {
                let color = StackColor::ALL[color_idx % StackColor::ALL.len()];
                color_idx += 1;
                self.create_stack(lang.to_ascii_uppercase(), color, &ids);
                created += 1;
            }
        }
        created
    }

    /// Sets the tiling layout for the active workspace and populates tiled tabs automatically.
    pub fn set_tile_layout(&mut self, layout: TileLayout) {
        let ws_id = self.active_workspace;
        let candidate_tabs: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|t| t.workspace_id == ws_id)
            .map(|t| t.id)
            .take(4)
            .collect();
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == ws_id) {
            ws.tile_layout = layout;
            ws.tiled_tabs = if layout == TileLayout::Single {
                Vec::new()
            } else {
                candidate_tabs
            };
        }
    }

    /// Saves a named session snapshot of the entire workbench.
    pub fn save_session(&mut self, name: impl Into<String>, created_at: impl Into<String>) {
        self.saved_sessions.push(SavedSession {
            name: name.into(),
            created_at: created_at.into(),
            workspaces: self.workspaces.clone(),
            stacks: self.stacks.clone(),
            tabs: self.tabs.clone(),
            active_workspace: self.active_workspace,
        });
    }

    /// Restores a previously saved session by index.
    pub fn restore_session(&mut self, index: usize) -> bool {
        let Some(session) = self.saved_sessions.get(index).cloned() else {
            return false;
        };
        self.workspaces = session.workspaces;
        self.stacks = session.stacks;
        self.tabs = session.tabs;
        self.active_workspace = session.active_workspace;
        self.mru_history = self.tabs.iter().map(|t| t.id).collect();
        let max_id = self
            .workspaces
            .iter()
            .map(|w| w.id.0)
            .chain(self.stacks.iter().map(|s| s.id.0))
            .chain(self.tabs.iter().map(|t| t.id.0))
            .max()
            .unwrap_or(self.next_id);
        self.next_id = self.next_id.max(max_id.saturating_add(1));
        self.enforce_strict_workspace_hibernation();
        true
    }
}

fn workspace_badge_from_name(name: &str) -> String {
    let badge: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(3)
        .collect::<String>()
        .to_ascii_uppercase();
    if badge.is_empty() {
        "WS".to_owned()
    } else {
        badge
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_reordering_restyle_neighbour_and_deletion_work() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let ws3 = wb.create_workspace("Research", StackColor::Violet);
        assert_eq!(
            wb.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            vec![ws1, ws2, ws3]
        );
        assert!(wb.workspaces.iter().all(|w| w.custom_icon.is_none()));

        // Neighbour resolution: index 0 picks index 1, otherwise picks index - 1.
        assert_eq!(wb.neighbour_workspace(ws1).map(|w| w.id), Some(ws2));
        assert_eq!(wb.neighbour_workspace(ws2).map(|w| w.id), Some(ws1));
        assert_eq!(wb.neighbour_workspace(ws3).map(|w| w.id), Some(ws2));

        // Vertical step & shift clamping.
        assert!(!wb.step_workspace_by(ws1, -2));
        assert!(wb.step_workspace_by(ws1, 2));
        assert_eq!(
            wb.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            vec![ws2, ws3, ws1]
        );
        assert!(wb.shift_workspace(ws1, -1));
        assert_eq!(
            wb.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            vec![ws2, ws1, ws3]
        );

        // Restyle preserves non-empty name on blank input and updates icon + color.
        wb.restyle_workspace(
            ws3,
            "   ".to_owned(),
            Some("🔬".to_owned()),
            StackColor::Emerald,
        );
        let styled = wb.workspaces.iter().find(|w| w.id == ws3).expect("ws3");
        assert_eq!(styled.name, "Research");
        assert_eq!(styled.custom_icon.as_deref(), Some("🔬"));
        assert_eq!(styled.color, StackColor::Emerald);

        wb.restyle_workspace(ws3, "Lab Notes".to_owned(), None, StackColor::Amber);
        let styled = wb.workspaces.iter().find(|w| w.id == ws3).expect("ws3");
        assert_eq!(styled.name, "Lab Notes");
        assert_eq!(styled.badge, "LAB");
        assert_eq!(styled.custom_icon, None);
        assert_eq!(styled.color, StackColor::Amber);

        // Delete active workspace moving its tab to neighbour.
        let lab_tab = wb.open_tab(
            "exp.py",
            "python",
            "x = 1",
            TabKind::File { path: None },
            false,
        );
        assert_eq!(wb.active_workspace, ws3);
        let next_active = wb.delete_workspace(ws3, true);
        assert_eq!(next_active, Some(ws1));
        assert_eq!(wb.active_workspace, ws1);
        assert_eq!(
            wb.tabs
                .iter()
                .find(|t| t.id == lab_tab)
                .map(|t| t.workspace_id),
            Some(ws1)
        );

        // Delete remaining second workspace closing its tabs into Trash.
        let trash_before = wb.closed_trash.len();
        let next_after_close = wb.delete_workspace(ws2, false);
        assert_eq!(next_after_close, Some(ws1));
        assert_eq!(wb.workspaces.len(), 1);
        assert!(wb.closed_trash.len() > trash_before);

        // Cannot delete the last remaining workspace.
        assert_eq!(wb.delete_workspace(ws1, false), None);
        assert_eq!(wb.neighbour_workspace(ws1), None);
    }

    #[test]
    fn workspace_routing_and_hibernation_work() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        assert_eq!(wb.workspaces.len(), 2);
        // On startup, only Default Workspace (1) is awake; Typst Papers (2) and its pinned tab
        // are strictly hibernated automatically.
        assert!(wb.is_strictly_hibernated());
        assert!(!wb.workspaces[0].hibernated);
        assert!(wb.workspaces[1].hibernated);
        assert!(
            wb.tabs
                .iter()
                .filter(|t| t.workspace_id == WorkspaceId(2))
                .all(|t| t.hibernated),
            "all tabs (including pinned) in inactive workspaces must start hibernated"
        );

        // Rule routes `.typ` files to Typst Papers workspace automatically and strictly
        // hibernates Default Workspace (1) and all of its tabs immediately.
        let routed = wb.open_tab(
            "thesis.typ",
            "typst",
            "= Thesis",
            TabKind::File { path: None },
            true,
        );
        assert_eq!(wb.active_workspace, WorkspaceId(2));
        assert_eq!(wb.active_tab().map(|t| t.id), Some(routed));
        assert!(wb.is_strictly_hibernated());
        assert!(wb.workspaces[0].hibernated);
        assert!(!wb.workspaces[1].hibernated);
        assert!(
            wb.tabs
                .iter()
                .filter(|t| t.workspace_id == WorkspaceId(1))
                .all(|t| t.hibernated)
        );
        assert!(
            wb.tabs
                .iter()
                .filter(|t| t.workspace_id == WorkspaceId(2))
                .all(|t| !t.hibernated)
        );

        // Explicit hibernate pass is idempotent since background workspaces are already asleep.
        let slept = wb.hibernate_background_workspaces();
        assert_eq!(slept, 0);
        assert!(wb.is_strictly_hibernated());
    }

    #[test]
    fn strict_hibernation_invariant_holds_across_every_workspace_transition() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        assert!(wb.is_strictly_hibernated());

        // Creating a 3rd workspace automatically hibernates both ws1 and ws2.
        let ws3 = wb.create_workspace("Research", StackColor::Emerald);
        assert_eq!(wb.active_workspace, ws3);
        assert!(wb.is_strictly_hibernated());
        let research_tab = wb.open_tab(
            "draft.md",
            "markdown",
            "# Draft",
            TabKind::File { path: None },
            false,
        );
        assert!(wb.is_strictly_hibernated());

        // Moving a tab into an inactive workspace immediately hibernates that tab.
        assert!(wb.move_tab_to_workspace(research_tab, ws1));
        assert_eq!(wb.active_workspace, ws3);
        assert!(wb.tab_by_id(research_tab).expect("moved tab").hibernated);
        assert!(wb.is_strictly_hibernated());

        // Switching to ws1 wakes ws1 (including the moved tab) and hibernates ws2 and ws3.
        wb.switch_workspace(ws1);
        assert!(wb.is_strictly_hibernated());
        assert!(!wb.tab_by_id(research_tab).expect("woken tab").hibernated);
        assert!(
            wb.workspaces
                .iter()
                .find(|w| w.id == ws2)
                .unwrap()
                .hibernated
        );
        assert!(
            wb.workspaces
                .iter()
                .find(|w| w.id == ws3)
                .unwrap()
                .hibernated
        );

        // Saving and restoring a session enforces strict hibernation too.
        wb.save_session("StrictCheck", "2026-12-17");
        wb.switch_workspace(ws2);
        assert!(wb.is_strictly_hibernated());
        assert!(wb.restore_session(0));
        assert_eq!(wb.active_workspace, ws1);
        assert!(wb.is_strictly_hibernated());

        // Deleting the active workspace wakes its neighbour and keeps every other workspace asleep.
        wb.delete_workspace(ws1, true);
        assert!(wb.is_strictly_hibernated());
    }

    #[test]
    fn close_and_restore_tab_and_stack_from_trash() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        let initial_tabs = wb.tabs.len();
        assert!(wb.close_stack(StackId(10)));
        assert_eq!(wb.tabs.len(), initial_tabs - 2);
        assert_eq!(wb.closed_trash.len(), 1);

        assert!(wb.restore_last_closed());
        assert_eq!(wb.tabs.len(), initial_tabs);
        assert!(wb.closed_trash.is_empty());
    }

    #[test]
    fn recognizes_mouse_gestures_and_saves_sessions() {
        assert_eq!(
            recognize_mouse_gesture(&[GestureDirection::Down, GestureDirection::Right]),
            Some(GestureAction::CloseTab)
        );
        assert_eq!(
            recognize_mouse_gesture(&[GestureDirection::Up, GestureDirection::Left]),
            Some(GestureAction::ReopenClosedTab)
        );

        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        wb.save_session("Baseline", "2026-11-28 22:20");
        wb.create_workspace("Scratch", StackColor::Rose);
        assert_eq!(wb.workspaces.len(), 3);
        assert!(wb.restore_session(0));
        assert_eq!(wb.workspaces.len(), 2);
    }

    #[test]
    fn tab_context_menu_close_others_left_right_color_and_move_workspace_work() {
        let mut wb = WorkbenchState::starter("fn main() {}", "= Title", "print(1)");
        // Default Workspace starts with TabId(100) ("main.rs") and TabId(101) ("script.py").
        let t3 = wb.open_tab(
            "notes.md",
            "markdown",
            "# Notes",
            TabKind::File { path: None },
            false,
        );
        let t4 = wb.open_tab(
            "extra.rs",
            "rust",
            "pub fn f() {}",
            TabKind::File { path: None },
            false,
        );
        // Strip order in Default Workspace: [100, 101, t3, t4]
        assert!(wb.can_close_left(t3));
        assert!(wb.can_close_right(t3));
        assert!(wb.can_close_others(t3));

        wb.set_tab_color(t3, Some(StackColor::Emerald));
        assert_eq!(
            wb.tab_by_id(t3).and_then(|t| t.tab_color),
            Some(StackColor::Emerald)
        );

        let closed_right = wb.close_tabs_to_right(t3);
        assert_eq!(closed_right, vec![t4]);
        assert!(!wb.can_close_right(t3));

        let closed_left = wb.close_tabs_to_left(TabId(101));
        assert_eq!(closed_left, vec![TabId(100)]);

        let closed_others = wb.close_other_tabs(t3);
        assert_eq!(closed_others, vec![TabId(101)]);
        assert!(!wb.can_close_others(t3));

        // Move t3 to WorkspaceId(2) ("Typst Papers"), then to a brand-new workspace.
        assert!(wb.move_tab_to_workspace(t3, WorkspaceId(2)));
        assert_eq!(
            wb.tab_by_id(t3).map(|t| t.workspace_id),
            Some(WorkspaceId(2))
        );
        let new_ws = wb
            .move_tab_to_new_workspace(t3)
            .expect("create new workspace");
        assert_eq!(wb.active_workspace, new_ws);
        assert_eq!(wb.tab_by_id(t3).map(|t| t.workspace_id), Some(new_ws));
    }
}
