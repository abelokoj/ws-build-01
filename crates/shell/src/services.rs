//! Live runtime backend service registry wiring all 18 Ecclesia engine crates into the NSH shell.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ecclesia_dap::BreakpointStore;
use ecclesia_ext::{AiSlotConfig, AiSlotGate, EnterpriseAiPolicy};
use ecclesia_forge::{ForgeInstance, ForgeKind, IdentityProfile, parse_git_remote_url};
use ecclesia_git::{ConventionalCommit, compute_gutter_hunks};
use ecclesia_lsp::{FormatterPipeline, MultiServerHub, ToolchainRegistry};
use ecclesia_modal::{ModalEngine, WhichKeyTree};
use ecclesia_net::{NetGate, NetworkMode};
use ecclesia_notes::{NewNoteParams, NoteScope, NotesStore};
use ecclesia_remote::{RemoteTarget, check_remote_allowed};
use ecclesia_search::{BookmarkSet, MacroRecorder, SpellChecker, StyleTokenManager};
use ecclesia_security::{
    EnterprisePolicy, TrustAuditReport, TrustDecision, WorkspaceTrustStore, scan_workspace_risks,
};
use ecclesia_terminal::{ShellProfile, TerminalBuffer, detect_available_profiles};
use ecclesia_typst::{
    BibEntry, CompilerDriverKind, DetectedTool, ExportFormat, ExportOptions, ExportTarget,
    FormatterMode, HoverPeriscopeMode, InProcessTypstSession, LintWhen, LspCodeAction,
    LspCompletionItem, LspFoldingRange, LspHoverInfo, LspInlayHint, LspLocation, LspSemanticToken,
    LspSignatureHelp, LspSignatureInformation, LspSignatureParameter, LspTextEdit,
    OwnedTypstSnippet, PdfStandard, ProjectResolutionMode, ProjectResolutionState,
    ReviewCommentStore, SemanticTokensMode, SnapshotHistoryStore, SubprocessTypstBackend,
    TinymistConfig, TinymistLockDatabase, TinymistLspClient, TinymistSyncSession,
    TypstCompilerBackend as _, TypstWatchSession, build_compile_args_with_options,
    detect_tinymist_binary, detect_typst_binary, export_speedscope_json,
    list_available_typst_fonts, list_in_process_typst_fonts, load_workspace_typst_snippets,
    lookup_typst_doc, parse_bibtex_entries, parse_hayagriva_entries,
};
use ecclesia_ui::app_icons::AppIconStyle;
use ecclesia_ui::icons::ToolbarIconStyle;
use ecclesia_ui::rail_icons::RailIconPack;
use nsh_core::prelude::*;

use crate::settings::{UserSettings, default_scratch_home_dir, is_app_install_directory};
use crate::typst_studio::TypstExportAction;

#[derive(Clone)]
struct ServiceCell(Rc<RefCell<ShellServices>>);

impl PartialEq for ServiceCell {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// `Copy` reactive scope handle to [`ShellServices`] owned by the current NSH window.
#[derive(Clone, Copy)]
pub struct ServiceHandle(Signal<ServiceCell>);

impl ServiceHandle {
    /// Stores `services` in the active NSH reactive scope.
    #[must_use]
    pub fn new(services: ShellServices) -> Self {
        Self(signal(ServiceCell(Rc::new(RefCell::new(services)))))
    }

    /// Runs a read-only closure with a shared borrow of [`ShellServices`].
    pub fn with<R>(&self, f: impl FnOnce(Ref<'_, ShellServices>) -> R) -> R {
        self.0.with_untracked(|cell| f(cell.0.borrow()))
    }

    /// Runs a mutating closure with an exclusive borrow of [`ShellServices`].
    pub fn with_mut<R>(&self, f: impl FnOnce(RefMut<'_, ShellServices>) -> R) -> R {
        self.0.with_untracked(|cell| f(cell.0.borrow_mut()))
    }
}

/// Persistent Buffer Note summary projected to the reactive UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSummaryItem {
    /// UUID string of the note in SQLite WAL storage.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Language ID (default `markdown`).
    pub language: String,
    /// Scope badge (`Global` or `Workspace`).
    pub scope_label: String,
    /// Whether the note is encrypted at rest (`ECLN` AES-256-GCM).
    pub encrypted: bool,
    /// Current text content.
    pub content: String,
}

/// A single row in the expandable Explorer workspace folder tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderTreeRow {
    /// Entry file or directory name.
    pub name: String,
    /// Absolute or workspace-rooted path on disk.
    pub path: PathBuf,
    /// `true` when this entry is a directory.
    pub is_dir: bool,
    /// Nesting depth (`0` for direct children of `workspace_root`).
    pub depth: usize,
    /// Whether this directory row is currently expanded.
    pub expanded: bool,
}

/// Summary of background resources torn down when hibernating inactive workspaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorkspaceHibernationReport {
    /// Active `typst watch` subprocess sessions stopped and removed.
    pub stopped_typst_watches: usize,
    /// Previously hibernated `typst watch` handles stopped and removed.
    pub stopped_hibernated_watches: usize,
    /// Bidirectional `tinymist preview` SyncTeX sessions stopped and removed.
    pub stopped_tinymist_syncs: usize,
    /// In-process Typst 0.15.1 compiler sessions dropped to reclaim RAM.
    pub dropped_in_process_typst: usize,
    /// Whether the background `tinymist lsp` child process was terminated because the newly active
    /// workspace contains no Typst documents.
    pub stopped_tinymist_lsp: bool,
}

impl WorkspaceHibernationReport {
    /// Total number of background processes, watchers, and compiler sessions stopped or dropped.
    #[must_use]
    pub const fn total_stopped(self) -> usize {
        self.stopped_typst_watches
            + self.stopped_hibernated_watches
            + self.stopped_tinymist_syncs
            + self.dropped_in_process_typst
            + if self.stopped_tinymist_lsp { 1 } else { 0 }
    }
}

/// Snapshot of any backend sessions still present for tabs outside the active workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InactiveWorkspaceActivity {
    /// Count of `typst_watches` entries outside `active_tab_ids`.
    pub inactive_typst_watches: usize,
    /// Count of `hibernated_typst_watches` entries outside `active_tab_ids`.
    pub inactive_hibernated_watches: usize,
    /// Count of `tinymist_syncs` entries outside `active_tab_ids`.
    pub inactive_tinymist_syncs: usize,
    /// Count of `in_process_typst` compiler worlds outside `active_tab_ids`.
    pub inactive_in_process_typst: usize,
    /// Whether the legacy single `typst_watch` handle is still alive.
    pub legacy_watch_running: bool,
}

impl InactiveWorkspaceActivity {
    /// Total count of background handles belonging to hibernated workspaces.
    #[must_use]
    pub const fn total_inactive(self) -> usize {
        self.inactive_typst_watches
            + self.inactive_hibernated_watches
            + self.inactive_tinymist_syncs
            + self.inactive_in_process_typst
            + if self.legacy_watch_running { 1 } else { 0 }
    }

    /// Returns `true` when hibernated workspaces hold strictly 0 live handles or processes.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.total_inactive() == 0
    }
}

/// Complete collection of live backend engines owned by an Ecclesia Editor window.
pub struct ShellServices {
    /// Centralized network policy & activity log (`ecclesia-net`).
    pub net_gate: NetGate,
    /// Persistent SQLite WAL + FTS5 + Zstd + CRC32C Buffer Notes store (`ecclesia-notes`).
    pub notes_store: Option<NotesStore>,
    /// Native 11-state modal engine (`ecclesia-modal`, defaults to Standard).
    pub modal: ModalEngine,
    /// Leader-key hint tree (`ecclesia-modal`).
    pub which_key: WhichKeyTree,
    /// 5-Color Style Tokens manager (`ecclesia-search`).
    pub style_tokens: StyleTokenManager,
    /// Line bookmarks set (`ecclesia-search`).
    pub bookmarks: BookmarkSet,
    /// Macro recorder (`ecclesia-search`).
    pub macro_rec: MacroRecorder,
    /// Pure-Rust offline spell checker & workspace custom dictionary (`ecclesia-search`).
    pub spell_checker: SpellChecker,
    /// LSP 3.17/3.18 multi-server hub (`ecclesia-lsp`).
    pub lsp_hub: MultiServerHub,
    /// Built-in 36-toolchain registry (`ecclesia-lsp`).
    pub toolchains: ToolchainRegistry,
    /// Formatter pipeline (`ecclesia-lsp`).
    pub formatters: FormatterPipeline,
    /// DAP breakpoints & logpoints store (`ecclesia-dap`).
    pub breakpoints: BreakpointStore,
    /// Integrated VT100/TrueColor + OSC 133 terminal buffer (`ecclesia-terminal`).
    pub terminal: TerminalBuffer,
    /// Auto-detected OS shell profiles (`ecclesia-terminal`).
    pub shell_profiles: Vec<ShellProfile>,
    /// Native Typst/Tinymist configuration (`ecclesia-typst`).
    pub tinymist: TinymistConfig,
    /// Persistent user settings (including custom `typst` and `tinymist` binary paths).
    pub user_settings: UserSettings,
    /// Whether the `typst` binary alone has been probed (fast path for instant preview).
    pub typst_binary_probed: bool,
    /// Whether `typst` / `tinymist` binaries have been lazily probed yet (avoids startup spawns).
    pub typst_toolchain_probed: bool,
    /// Detected system or user-configured `typst` executable.
    pub detected_typst: Option<DetectedTool>,
    /// Detected system or user-configured `tinymist` executable.
    pub detected_tinymist: Option<DetectedTool>,
    /// Live bidirectional JSON-RPC `tinymist lsp` client.
    pub tinymist_lsp: Option<Arc<TinymistLspClient>>,
    /// Persistent warm `typst watch` incremental preview session (sub-40ms edits).
    pub typst_watch: Option<Arc<TypstWatchSession>>,
    /// Per-tab warm `typst watch` sessions keyed by `TabId.0` for instant tabbed preview switching.
    /// At most ONE session keeps a live `typst.exe` process running; inactive tabs are hibernated
    /// so their `typst.exe` RAM drops to `0 MB` while their rendered PNGs remain on disk (`0 ms`).
    pub typst_watches: HashMap<u64, Arc<TypstWatchSession>>,
    /// Hibernated previous watch sessions kept briefly until a tab's restarted watcher publishes
    /// its first revision (preventing missing PNG paths during re-warm).
    pub hibernated_typst_watches: HashMap<u64, Arc<TypstWatchSession>>,
    /// Per-tab bidirectional `tinymist preview` WebSocket SyncTeX sessions keyed by `TabId.0`.
    /// Capped to strictly 1 active session at a time to prevent multi-process RAM bloat.
    pub tinymist_syncs: HashMap<u64, Arc<TinymistSyncSession>>,
    /// Per-tab native in-process Typst 0.15.1 compiler + `typst-ide` sessions keyed by `TabId.0`
    /// (zero external `typst.exe` subprocesses; unlocks clickable links, zoom-exact rendering,
    /// live HTML preview, and offline evaluated hover tooltips).
    pub in_process_typst: HashMap<u64, Arc<InProcessTypstSession>>,
    /// Active Typst document URI opened inside [`Self::tinymist_lsp`].
    pub typst_doc_uri: String,
    /// Monotonic LSP `didChange` version for the active Typst document.
    pub typst_doc_version: i32,
    /// Currently pinned main Typst entry file (`tinymist.pinMain`).
    pub pinned_main: Option<PathBuf>,
    /// Local inline review comments store (`.ecclesia/review_comments.json`).
    pub review_comments: ReviewCommentStore,
    /// Local per-file document snapshot history store (`.ecclesia/snapshot_history.json`).
    pub snapshot_history: SnapshotHistoryStore,
    /// Workspace-defined custom Typst snippets loaded from workspace snippet folders.
    pub user_typst_snippets: Vec<OwnedTypstSnippet>,
    /// Parsed `tinymist.lock` multi-file project graph when present in `workspace_root`.
    pub tinymist_lock: Option<TinymistLockDatabase>,
    /// Workspace Trust (Restricted Mode) database (`ecclesia-security`).
    pub trust_store: WorkspaceTrustStore,
    /// Workspace security risk scan snapshot (`ecclesia-security`).
    pub trust_audit: TrustAuditReport,
    /// Enterprise policy (`ecclesia-security`).
    pub policy: EnterprisePolicy,
    /// Strictly disabled-by-default AI slot gate (`ecclesia-ext`).
    pub ai_slot: AiSlotGate,
    /// Multi-Forge configured identities (`ecclesia-forge`).
    pub identities: Vec<IdentityProfile>,
    /// Sample / configured Remote Dev targets (`ecclesia-remote`).
    pub remote_targets: Vec<RemoteTarget>,
    /// Current workspace root directory on disk.
    pub workspace_root: PathBuf,
    /// User-configurable Scratch / Home directory where scratch files and persistent Buffer Notes live.
    pub scratch_home_dir: PathBuf,
    /// When `true` (desktop app), read/write OS-global `settings.json` in addition to workspace
    /// `.ecclesia/settings.json` so appearance, font size, and editor settings persist everywhere.
    pub use_global_settings: bool,
}

impl ShellServices {
    /// Initializes all backend engines cleanly with zero network traffic on startup.
    #[must_use]
    pub fn initialize(workspace_root: PathBuf, initial_offline: bool) -> Self {
        Self::initialize_with_global_settings(workspace_root, initial_offline, false)
    }

    /// Initializes all backend engines with optional OS-global `settings.json` persistence.
    #[must_use]
    pub fn initialize_with_global_settings(
        workspace_root: PathBuf,
        initial_offline: bool,
        use_global_settings: bool,
    ) -> Self {
        let mode = if initial_offline {
            NetworkMode::Offline
        } else {
            NetworkMode::Online
        };
        let net_gate = NetGate::new(mode);

        let user_settings = UserSettings::load_effective(&workspace_root, use_global_settings);
        let scratch_home_dir = if use_global_settings {
            let dir = user_settings.resolved_scratch_home_dir();
            let _ = std::fs::create_dir_all(&dir);
            dir
        } else {
            workspace_root.clone()
        };

        // Persistent Buffer Notes store under `<scratch_home_dir>/.ecclesia/notes` (or temp fallback).
        let notes_dir = scratch_home_dir.join(".ecclesia").join("notes");
        let notes_store = NotesStore::open_in_dir(&notes_dir)
            .or_else(|_| {
                let fallback = std::env::temp_dir().join("ecclesia_editor_notes_runtime");
                NotesStore::open_in_dir(&fallback)
            })
            .ok();

        let modal = ModalEngine::new();

        let mut terminal = TerminalBuffer::new(16, 88);
        let banner = format!(
            "\x1b[32mecclesia\x1b[0m \x1b[36m{}\x1b[0m\r\nReady. Run any command below or open Workspace Tasks (Ctrl+Alt+R).\r\n",
            workspace_root.display()
        );
        terminal.feed_bytes(banner.as_bytes());

        let shell_profiles = detect_available_profiles();

        let mut trust_store = WorkspaceTrustStore::new();
        trust_store.set_decision(&workspace_root, None, TrustDecision::Trusted, 1_730_000_000);
        let trust_audit = scan_workspace_risks(&workspace_root);

        let identities = vec![IdentityProfile {
            profile_id: "default".to_owned(),
            forge_account_id: "local".to_owned(),
            forge_host: "github.com".to_owned(),
            git_user_name: "Local User".to_owned(),
            git_user_email: "user@localhost".to_owned(),
            signing_key: None,
            ssh_identity_file: None,
        }];

        let remote_targets = Vec::new();

        let ai_slot = AiSlotGate::new(
            AiSlotConfig::Disabled,
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );

        let spell_checker = SpellChecker::load_for_workspace(&workspace_root);
        let review_comments = ReviewCommentStore::load(&workspace_root).unwrap_or_default();
        let snapshot_history = SnapshotHistoryStore::load(&workspace_root).unwrap_or_default();
        let user_typst_snippets = load_workspace_typst_snippets(&workspace_root);
        let tinymist_lock = load_tinymist_lock(&workspace_root);
        let tinymist = TinymistConfig::default();
        // Keep startup RAM & latency minimal: defer probing external `typst`/`tinymist` binaries
        // and spawning `tinymist lsp` until the user actually opens a `.typ` tab, Typst Studio, or Settings.
        let detected_typst = None;
        let detected_tinymist = None;
        let tinymist_lsp = None;
        let typst_doc_uri = TinymistLspClient::path_to_file_uri(&workspace_root.join("paper.typ"));

        let mut svc = Self {
            net_gate,
            notes_store,
            modal,
            which_key: WhichKeyTree::default(),
            style_tokens: StyleTokenManager::new(),
            bookmarks: BookmarkSet::new(),
            macro_rec: MacroRecorder::new(),
            spell_checker,
            lsp_hub: MultiServerHub::new(),
            toolchains: ToolchainRegistry::builtin(),
            formatters: FormatterPipeline::with_defaults(),
            breakpoints: BreakpointStore::new(),
            terminal,
            shell_profiles,
            tinymist,
            user_settings,
            typst_binary_probed: false,
            typst_toolchain_probed: false,
            detected_typst,
            detected_tinymist,
            tinymist_lsp,
            typst_watch: None,
            typst_watches: HashMap::new(),
            hibernated_typst_watches: HashMap::new(),
            tinymist_syncs: HashMap::new(),
            in_process_typst: HashMap::new(),
            typst_doc_uri,
            typst_doc_version: 0,
            pinned_main: None,
            review_comments,
            snapshot_history,
            user_typst_snippets,
            tinymist_lock,
            trust_store,
            trust_audit,
            policy: EnterprisePolicy::default(),
            ai_slot,
            identities,
            remote_targets,
            workspace_root,
            scratch_home_dir,
            use_global_settings,
        };

        // Ensure at least one starter persistent Buffer Note exists so users immediately see
        // indestructible notes in action.
        svc.ensure_starter_note();
        svc
    }

    fn ensure_starter_note(&mut self) {
        let Some(store) = self.notes_store.as_mut() else {
            return;
        };
        if let Ok(existing) = store.list_by_scope(&NoteScope::Global)
            && existing.is_empty()
        {
            let _ = store.create_note(
                NewNoteParams::global(
                    "Scratch Note 1",
                    "# Scratch Note 1\n\nPersistent buffer note backed by SQLite WAL + FTS5 + CRC32C journal.\nNever lost on crash or restart | zero nagging save dialogs.\n",
                ),
                None,
            );
        }
    }

    /// Lists or FTS5-searches persistent Buffer Notes from `ecclesia-notes`.
    #[must_use]
    pub fn query_notes(&self, query: &str) -> Vec<NoteSummaryItem> {
        let Some(store) = self.notes_store.as_ref() else {
            return Vec::new();
        };
        let q = query.trim();
        let records = if q.is_empty() {
            store.list_by_scope(&NoteScope::Global).unwrap_or_default()
        } else {
            let hits = store.search_notes_fts(q).unwrap_or_default();
            hits.into_iter()
                .filter_map(|h| store.get_note(h.buffer_id).ok())
                .collect()
        };

        records
            .into_iter()
            .map(|r| {
                let content = store
                    .load_note_content(r.id, None)
                    .unwrap_or_else(|_| String::new());
                let scope_label = match r.scope {
                    NoteScope::Global => "Global".to_owned(),
                    NoteScope::Workspace(_) => "Workspace".to_owned(),
                };
                NoteSummaryItem {
                    id: r.id.to_string(),
                    title: r.title,
                    language: r.language_id,
                    scope_label,
                    encrypted: r.is_encrypted,
                    content,
                }
            })
            .collect()
    }

    /// Creates a new persistent Buffer Note immediately persisted to SQLite WAL.
    pub fn create_persistent_note(&mut self, title: &str, body: &str) -> Option<NoteSummaryItem> {
        let store = self.notes_store.as_mut()?;
        let rec = store
            .create_note(NewNoteParams::global(title, body), None)
            .ok()?;
        Some(NoteSummaryItem {
            id: rec.id.to_string(),
            title: rec.title,
            language: rec.language_id,
            scope_label: "Global".to_owned(),
            encrypted: rec.is_encrypted,
            content: body.to_owned(),
        })
    }

    /// Loads a single active (non-trashed) persistent Buffer Note by UUID string.
    #[must_use]
    pub fn get_persistent_note(&self, note_id_str: &str) -> Option<NoteSummaryItem> {
        let store = self.notes_store.as_ref()?;
        let uuid = uuid::Uuid::parse_str(note_id_str.trim()).ok()?;
        let rec = store.get_note(uuid).ok()?;
        if rec.deleted_at_ms.is_some() {
            return None;
        }
        let content = store
            .load_note_content(rec.id, None)
            .unwrap_or_else(|_| String::new());
        let scope_label = match rec.scope {
            NoteScope::Global => "Global".to_owned(),
            NoteScope::Workspace(_) => "Workspace".to_owned(),
        };
        Some(NoteSummaryItem {
            id: rec.id.to_string(),
            title: rec.title,
            language: rec.language_id,
            scope_label,
            encrypted: rec.is_encrypted,
            content,
        })
    }

    /// Renames a persistent Buffer Note in SQLite + FTS5 and returns the updated summary.
    ///
    /// # Errors
    ///
    /// Returns an error if the title is blank, the note store is unavailable, or the note ID is invalid.
    pub fn rename_persistent_note(
        &mut self,
        note_id_str: &str,
        new_title: &str,
    ) -> Result<NoteSummaryItem, String> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err("Note title cannot be empty".to_owned());
        }
        let store = self
            .notes_store
            .as_mut()
            .ok_or_else(|| "Notes database is unavailable".to_owned())?;
        let uuid = uuid::Uuid::parse_str(note_id_str.trim())
            .map_err(|_| "Invalid buffer note identifier".to_owned())?;
        let rec = store
            .update_note_metadata(uuid, Some(trimmed), None, None, None, None)
            .map_err(|err| format!("Failed to rename note: {err}"))?;
        let content = store
            .load_note_content(rec.id, None)
            .unwrap_or_else(|_| String::new());
        let scope_label = match rec.scope {
            NoteScope::Global => "Global".to_owned(),
            NoteScope::Workspace(_) => "Workspace".to_owned(),
        };
        Ok(NoteSummaryItem {
            id: rec.id.to_string(),
            title: rec.title,
            language: rec.language_id,
            scope_label,
            encrypted: rec.is_encrypted,
            content,
        })
    }

    /// Soft-deletes a persistent Buffer Note into the Notes Trash.
    ///
    /// # Errors
    ///
    /// Returns an error if the store is unavailable or deletion fails.
    pub fn delete_persistent_note(&mut self, note_id_str: &str) -> Result<(), String> {
        let store = self
            .notes_store
            .as_mut()
            .ok_or_else(|| "Notes database is unavailable".to_owned())?;
        let uuid = uuid::Uuid::parse_str(note_id_str.trim())
            .map_err(|_| "Invalid buffer note identifier".to_owned())?;
        store
            .soft_delete_to_trash(uuid)
            .map(|_| ())
            .map_err(|err| format!("Failed to delete note: {err}"))
    }

    /// Persists live edits of a Global or Workspace-scoped Buffer Note back to `ecclesia-notes` in O(1).
    pub fn save_persistent_note_content(&mut self, note_id_str: &str, content: &str) {
        let Some(store) = self.notes_store.as_mut() else {
            return;
        };
        if let Ok(uuid) = uuid::Uuid::parse_str(note_id_str) {
            let _ = store.update_note_content(uuid, content, None, None);
        }
    }

    /// Returns the display name of the currently open workspace folder.
    #[must_use]
    pub fn workspace_folder_name(&self) -> String {
        self.workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map_or_else(
                || self.workspace_root.display().to_string(),
                ToOwned::to_owned,
            )
    }

    /// Switches the active workspace root directory (e.g. via folder drag-and-drop or `Ctrl+K O`)
    /// and refreshes Workspace Trust & Typst watch roots. Returns the folder display name.
    pub fn open_workspace_folder(&mut self, dir: PathBuf) -> String {
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.workspace_root = canonical.clone();
        self.trust_store
            .set_decision(&canonical, None, TrustDecision::Trusted, 1_730_000_000);
        self.trust_audit = scan_workspace_risks(&canonical);
        self.spell_checker = SpellChecker::load_for_workspace(&canonical);
        self.review_comments = ReviewCommentStore::load(&canonical).unwrap_or_default();
        self.snapshot_history = SnapshotHistoryStore::load(&canonical).unwrap_or_default();
        self.user_typst_snippets = load_workspace_typst_snippets(&canonical);
        self.tinymist_lock = load_tinymist_lock(&canonical);
        self.typst_watch = None;
        for (_, w) in self.typst_watches.drain() {
            w.stop();
        }
        for (_, s) in self.tinymist_syncs.drain() {
            s.stop();
        }
        self.typst_watches.clear();
        self.typst_doc_uri = TinymistLspClient::path_to_file_uri(&canonical.join("paper.typ"));
        self.workspace_folder_name()
    }

    /// Switches the user's Scratch / Home directory where scratch files and persistent Buffer
    /// Notes are stored, persisting the setting and reopening `NotesStore` inside that folder.
    ///
    /// # Errors
    ///
    /// Returns an error if `dir` is an application installation directory or cannot be created.
    pub fn set_scratch_home_dir(&mut self, dir: PathBuf) -> Result<PathBuf, String> {
        if is_app_install_directory(&dir) {
            return Err(
                "Cannot use the application installation directory as Scratch / Home folder"
                    .to_owned(),
            );
        }
        std::fs::create_dir_all(&dir)
            .map_err(|err| format!("Failed to create scratch folder: {err}"))?;
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.scratch_home_dir = canonical.clone();
        self.user_settings.scratch_home_dir = canonical.display().to_string();
        self.persist_user_settings();

        let notes_dir = canonical.join(".ecclesia").join("notes");
        if let Ok(store) = NotesStore::open_in_dir(&notes_dir) {
            self.notes_store = Some(store);
            self.ensure_starter_note();
        }
        Ok(canonical)
    }

    /// Resets the Scratch / Home directory back to the OS default (`<Documents>/Ecclesia`).
    ///
    /// # Errors
    ///
    /// Returns an error if the default folder cannot be created.
    pub fn reset_scratch_home_dir(&mut self) -> Result<PathBuf, String> {
        let default_dir = default_scratch_home_dir();
        std::fs::create_dir_all(&default_dir)
            .map_err(|err| format!("Failed to create default scratch folder: {err}"))?;
        let canonical = std::fs::canonicalize(&default_dir).unwrap_or(default_dir);
        self.scratch_home_dir = canonical.clone();
        self.user_settings.scratch_home_dir.clear();
        self.persist_user_settings();

        let notes_dir = canonical.join(".ecclesia").join("notes");
        if let Ok(store) = NotesStore::open_in_dir(&notes_dir) {
            self.notes_store = Some(store);
            self.ensure_starter_note();
        }
        Ok(canonical)
    }

    /// Returns a flattened expandable folder tree rooted at `workspace_root` (dirs first,
    /// alphabetical, up to depth 8 / 250 rows), hiding OS/installer clutter and (when
    /// `explorer_hide_binaries` is enabled) compiled binary artifacts such as `.exe`/`.dll`/`.dat`.
    #[must_use]
    pub fn list_workspace_tree(&self, expanded: &HashSet<PathBuf>) -> Vec<FolderTreeRow> {
        const MAX_DEPTH: usize = 8;
        const MAX_ROWS: usize = 250;
        let hide_binaries = self.user_settings.explorer_hide_binaries;

        fn walk(
            dir: &Path,
            depth: usize,
            expanded: &HashSet<PathBuf>,
            hide_binaries: bool,
            out: &mut Vec<FolderTreeRow>,
        ) {
            if depth > MAX_DEPTH || out.len() >= MAX_ROWS {
                return;
            }
            let Ok(read_dir) = std::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<(String, PathBuf, bool)> = read_dir
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let path = e.path();
                    let is_dir = path.is_dir();
                    if is_hidden_explorer_entry(&name, is_dir, hide_binaries) {
                        return None;
                    }
                    Some((name, path, is_dir))
                })
                .collect();
            entries.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
                    .then_with(|| a.0.cmp(&b.0))
            });

            for (name, path, is_dir) in entries {
                if out.len() >= MAX_ROWS {
                    break;
                }
                let is_expanded = is_dir && expanded.contains(&path);
                out.push(FolderTreeRow {
                    name,
                    path: path.clone(),
                    is_dir,
                    depth,
                    expanded: is_expanded,
                });
                if is_expanded {
                    walk(&path, depth + 1, expanded, hide_binaries, out);
                }
            }
        }

        let mut rows = Vec::new();
        walk(&self.workspace_root, 0, expanded, hide_binaries, &mut rows);
        rows
    }

    /// Returns a summary of real local files inside `workspace_root` (sorted, up to 24 entries).
    #[must_use]
    pub fn list_workspace_files(&self) -> Vec<(String, PathBuf, bool)> {
        let Ok(read_dir) = std::fs::read_dir(&self.workspace_root) else {
            return Vec::new();
        };
        let mut entries: Vec<(String, PathBuf, bool)> = read_dir
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "target" {
                    return None;
                }
                let path = e.path();
                let is_dir = path.is_dir();
                Some((name, path, is_dir))
            })
            .collect();
        entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        entries.truncate(24);
        entries
    }

    /// Computes live gutter diff hunk counts against a baseline string using `ecclesia-git`.
    #[must_use]
    pub fn count_diff_hunks(&self, baseline: &str, current: &str) -> usize {
        compute_gutter_hunks(baseline, current).len()
    }

    /// Validates a Conventional Commit subject using `ecclesia-git`.
    #[must_use]
    pub fn lint_commit_message(&self, msg: &str) -> String {
        match ConventionalCommit::parse(msg) {
            Some(parsed) => {
                let warnings = parsed.validate();
                if warnings.is_empty() {
                    format!("Valid {}: {}", parsed.kind.as_str(), parsed.subject)
                } else {
                    format!(
                        "Parsed ({}): {} lint hint(s)",
                        parsed.kind.as_str(),
                        warnings.len()
                    )
                }
            }
            None => "Expected Conventional Commit format: type(scope): subject".to_owned(),
        }
    }

    /// Reads real configured Git remotes (`git remote -v`) for `self.workspace_root` and reports
    /// their detected forge host + `NetGate` connectivity status (zero hardcoded sample URLs).
    #[must_use]
    pub fn forge_status_lines(&self) -> Vec<(String, String)> {
        let mut cmd = Command::new("git");
        cmd.args(["remote", "-v"])
            .current_dir(&self.workspace_root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(out) = cmd.output() else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for line in stdout.lines() {
            let mut parts = line.split_whitespace();
            let Some(remote_name) = parts.next() else {
                continue;
            };
            let Some(url) = parts.next() else {
                continue;
            };
            if !seen.insert(format!("{remote_name}|{url}")) {
                continue;
            }
            if let Ok(spec) = parse_git_remote_url(url, &[]) {
                let kind = ForgeKind::detect_from_host(&spec.host);
                let inst = ForgeInstance::from_remote(&spec, None);
                let gate_status = match inst.pull_requests_url(&spec, &self.net_gate) {
                    Ok(_) => "Ready",
                    Err(_) => "Blocked (Offline)",
                };
                rows.push((
                    format!("{remote_name} ({kind:?}: {})", spec.host),
                    gate_status.to_owned(),
                ));
            }
        }
        rows
    }

    /// Checks whether a remote target is permitted under current `NetGate` policy.
    #[must_use]
    pub fn remote_target_status(&self, target: &RemoteTarget) -> &'static str {
        if check_remote_allowed(target, &self.net_gate).is_ok() {
            "Allowed"
        } else {
            "Blocked (Offline)"
        }
    }

    /// Returns whether the current workspace root is trusted (`ecclesia-security`).
    #[must_use]
    pub fn is_workspace_trusted(&self) -> bool {
        self.trust_store.is_trusted(&self.workspace_root, None)
    }

    /// Toggles Workspace Trust between `Trusted` and `Restricted`.
    pub fn toggle_workspace_trust(&mut self) -> bool {
        let next = if self.is_workspace_trusted() {
            TrustDecision::Restricted
        } else {
            TrustDecision::Trusted
        };
        self.trust_store
            .set_decision(&self.workspace_root, None, next, 1_730_000_001);
        self.is_workspace_trusted()
    }

    /// Updates `typst` and `tinymist` binary paths, saves `.ecclesia/settings.json`, re-detects
    /// both tools, drops any old watch session, and restarts the live `tinymist lsp` client.
    pub fn update_typst_toolchain_paths(
        &mut self,
        typst_path: String,
        tinymist_path: String,
    ) -> (Option<DetectedTool>, Option<DetectedTool>, Option<u32>) {
        self.user_settings.typst_binary_path = typst_path;
        self.user_settings.tinymist_binary_path = tinymist_path;
        self.persist_user_settings();

        self.typst_binary_probed = true;
        self.typst_toolchain_probed = true;
        self.detected_typst = detect_typst_binary(self.user_settings.configured_typst_path());
        self.detected_tinymist =
            detect_tinymist_binary(self.user_settings.configured_tinymist_path());

        // Drop old watch sessions so the next compile starts with the newly configured binary.
        self.typst_watch = None;
        for (_, w) in self.typst_watches.drain() {
            w.stop();
        }
        for (_, s) in self.tinymist_syncs.drain() {
            s.stop();
        }
        self.typst_watches.clear();

        // Restart live bidirectional `tinymist lsp` client cleanly.
        self.tinymist_lsp = None;
        self.typst_doc_version = 0;
        self.tinymist_lsp = self.detected_tinymist.as_ref().and_then(|tool| {
            TinymistLspClient::start(
                &tool.path,
                &self.workspace_root,
                &self.tinymist,
                &self.net_gate,
            )
            .ok()
            .map(Arc::new)
        });

        let pid = self
            .tinymist_lsp
            .as_ref()
            .and_then(|lsp| lsp.is_running().then(|| lsp.pid()));
        (
            self.detected_typst.clone(),
            self.detected_tinymist.clone(),
            pid,
        )
    }

    /// Persists [`Self::user_settings`] to `.ecclesia/settings.json` and, when enabled for the
    /// desktop runtime, to the OS-global user settings file so preferences stick across folders.
    pub fn persist_user_settings(&self) {
        let _ = self.user_settings.save(&self.workspace_root);
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Resets [`Self::user_settings`] back to [`UserSettings::default`] (Light Mode, default
    /// font/icon sizes, word wrap, spell check, etc.) and persists immediately.
    pub fn reset_user_settings(&mut self) -> UserSettings {
        self.user_settings = UserSettings::default();
        self.persist_user_settings();
        self.push_lsp_configuration();
        self.user_settings.clone()
    }

    /// Persists the user's Typst preview dark-mode toggle into settings.
    pub fn save_typst_preview_dark_mode(&mut self, dark: bool) {
        self.user_settings.typst_preview_dark_mode = dark;
        self.persist_user_settings();
    }

    /// Persists the user's selected Typst preview background reading theme into settings.
    pub fn save_typst_preview_bg_theme(&mut self, theme_id: &str) {
        self.user_settings.typst_preview_bg_theme = theme_id.to_owned();
        self.persist_user_settings();
    }

    /// Persists the user's selected UI theme family and dark/light appearance.
    pub fn save_theme_preference(&mut self, family_id: &str, dark_mode: bool) {
        self.user_settings.theme_family_id = family_id.to_owned();
        self.user_settings.dark_mode = dark_mode;
        self.persist_user_settings();
    }

    /// Clamps and persists the user's Typst icon & math symbol size into settings.
    pub fn save_typst_icon_size(&mut self, size_px: u16) -> u16 {
        let clamped = size_px.clamp(
            crate::settings::TYPST_ICON_SIZE_MIN,
            crate::settings::TYPST_ICON_SIZE_MAX,
        );
        self.user_settings.typst_icon_size_px = clamped;
        self.persist_user_settings();
        clamped
    }

    /// Updates the in-memory Typst icon & math symbol size and returns a snapshot
    /// `(clamped_px, settings, workspace_root, use_global)` for off-thread debounced
    /// persistence without blocking the UI thread during rapid `Ctrl+=`/`Ctrl+-` zoom.
    pub fn stage_typst_icon_size(&mut self, size_px: u16) -> (u16, UserSettings, PathBuf, bool) {
        let clamped = size_px.clamp(
            crate::settings::TYPST_ICON_SIZE_MIN,
            crate::settings::TYPST_ICON_SIZE_MAX,
        );
        self.user_settings.typst_icon_size_px = clamped;
        (
            clamped,
            self.user_settings.clone(),
            self.workspace_root.clone(),
            self.use_global_settings,
        )
    }

    /// Clamps and persists the user's Home / Start Page icon size (`14..=40` px, default `24`).
    pub fn save_start_page_icon_size(&mut self, size_px: u16) -> u16 {
        let clamped = size_px.clamp(
            crate::settings::START_PAGE_ICON_SIZE_MIN,
            crate::settings::START_PAGE_ICON_SIZE_MAX,
        );
        self.user_settings.start_page_icon_size_px = clamped;
        self.persist_user_settings();
        clamped
    }

    /// Clamps and persists the user's Home / Start Page font size (`11..=26` px, default `16`).
    pub fn save_start_page_font_size(&mut self, size_px: u16) -> u16 {
        let clamped = size_px.clamp(
            crate::settings::START_PAGE_FONT_SIZE_MIN,
            crate::settings::START_PAGE_FONT_SIZE_MAX,
        );
        self.user_settings.start_page_font_size_px = clamped;
        self.persist_user_settings();
        clamped
    }

    /// Updates the in-memory Typst Studio symbol box size (clamped to `42..=128` px) and returns a
    /// snapshot `(clamped_px, settings, workspace_root, use_global)` for off-thread debounced
    /// background persistence without blocking the UI thread.
    pub fn stage_typst_symbol_box_size(
        &mut self,
        size_px: u16,
    ) -> (u16, UserSettings, PathBuf, bool) {
        let clamped = size_px.clamp(
            crate::settings::TYPST_SYMBOL_BOX_SIZE_MIN,
            crate::settings::TYPST_SYMBOL_BOX_SIZE_MAX,
        );
        self.user_settings.typst_symbol_box_size_px = clamped;
        (
            clamped,
            self.user_settings.clone(),
            self.workspace_root.clone(),
            self.use_global_settings,
        )
    }

    /// Persists whether compact Typst command names are shown beneath each math symbol tile in
    /// Typst Studio (Option A vs Option B).
    pub fn save_typst_symbol_show_names(&mut self, show: bool) -> bool {
        self.user_settings.typst_symbol_show_names = show;
        self.persist_user_settings();
        show
    }

    /// Returns the active persisted `settings.json` path (creating it on disk if not yet written)
    /// so the Settings sidebar's "Open settings.json" button always opens the live configuration.
    pub fn ensure_settings_file_path(&self) -> PathBuf {
        let target = if self.use_global_settings {
            UserSettings::global_file_path()
                .unwrap_or_else(|| UserSettings::file_path(&self.workspace_root))
        } else {
            UserSettings::file_path(&self.workspace_root)
        };
        if !target.exists() {
            if self.use_global_settings {
                let _ = self.user_settings.save_global();
            } else {
                let _ = self.user_settings.save(&self.workspace_root);
            }
        }
        target
    }

    /// Persists the user's selected flagship [`AppIconStyle`] to workspace settings (when active
    /// or hermetic) and to OS-global `settings.json` (when `use_global_settings` is enabled so
    /// `ecclesia-app` restores the chosen icon on startup).
    pub fn save_app_icon_style(&mut self, style: AppIconStyle) {
        self.user_settings.app_icon_style = style.id().to_owned();
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Persists the user's selected left-rail [`RailIconPack`] to workspace settings (when active
    /// or hermetic) and to OS-global `settings.json` (when `use_global_settings` is enabled).
    pub fn save_rail_icon_pack(&mut self, pack: RailIconPack) {
        self.user_settings.rail_icon_pack = pack.id().to_owned();
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Persists the user's selected toolbar & panel [`ToolbarIconStyle`] to workspace settings
    /// (when active or hermetic) and to OS-global `settings.json` (when `use_global_settings` is
    /// enabled).
    pub fn save_toolbar_icon_style(&mut self, style: ToolbarIconStyle) {
        self.user_settings.toolbar_icon_style = style.id().to_owned();
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Persists Privacy Shield (`prevent_screen_capture`) to workspace settings (when active or
    /// hermetic) and to OS-global `settings.json` (when `use_global_settings` is enabled so
    /// `ecclesia-app` activates capture protection on startup before first paint).
    pub fn save_prevent_screen_capture(&mut self, enabled: bool) {
        self.user_settings.prevent_screen_capture = enabled;
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Persists whether sidebar, toolbar, and workspace icons dynamically shift colors with the
    /// active theme preset (`sync_icons_with_theme`).
    pub fn save_sync_icons_with_theme(&mut self, enabled: bool) {
        self.user_settings.sync_icons_with_theme = enabled;
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
    }

    /// Persists the overall interface scale percentage (`50..=300`, default `100`) to workspace
    /// and global `settings.json` so it restores immediately on launch.
    pub fn save_ui_zoom_pct(&mut self, zoom_pct: u16) -> u16 {
        let clamped = crate::settings::clamp_ui_zoom_pct(zoom_pct);
        self.user_settings.ui_zoom_pct = clamped;
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
        clamped
    }

    /// Persists the base UI font size in pixels (`10..=24`, default `14`) to workspace and global
    /// `settings.json` so interface text sizing restores immediately on launch.
    pub fn save_ui_font_size_px(&mut self, font_size_px: u16) -> u16 {
        let clamped = crate::settings::clamp_ui_font_size_px(font_size_px);
        self.user_settings.ui_font_size_px = clamped;
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
        clamped
    }

    /// Persists the opened file tab filetype icon size (`12..=32`, default `20` matching the Home
    /// icon) to workspace and global `settings.json`.
    pub fn save_tab_icon_size(&mut self, size_px: u16) -> u16 {
        let clamped = size_px.clamp(
            crate::settings::TAB_ICON_SIZE_MIN,
            crate::settings::TAB_ICON_SIZE_MAX,
        );
        self.user_settings.tab_icon_size_px = clamped;
        if !self.use_global_settings || UserSettings::file_path(&self.workspace_root).exists() {
            let _ = self.user_settings.save(&self.workspace_root);
        }
        if self.use_global_settings {
            let _ = self.user_settings.save_global();
        }
        clamped
    }

    /// Persists editor view & writing preferences (`word_wrap`, `spell_check_enabled`,
    /// `show_whitespaces`, `show_line_numbers`) into settings.
    pub fn save_editor_preferences(
        &mut self,
        word_wrap: bool,
        spell_check_enabled: bool,
        show_whitespaces: bool,
        show_line_numbers: bool,
    ) {
        self.user_settings.word_wrap = word_wrap;
        self.user_settings.spell_check_enabled = spell_check_enabled;
        self.user_settings.show_whitespaces = show_whitespaces;
        self.user_settings.show_line_numbers = show_line_numbers;
        self.persist_user_settings();
    }

    /// Adds `word` to the workspace custom spell-check dictionary (`.ecclesia/dictionary.txt`).
    pub fn add_word_to_dictionary(&mut self, word: &str) {
        self.spell_checker
            .add_word(word, Some(&self.workspace_root));
    }

    /// Ignores `word` in the offline spell checker for the current session.
    pub fn ignore_spelling_word(&mut self, word: &str) {
        self.spell_checker.ignore_word(word);
    }

    /// Fast-path probe for ONLY the `typst` binary without blocking on `tinymist lsp` startup,
    /// keeping the first incremental Typst preview render instantaneous.
    pub fn ensure_typst_binary_fast(&mut self) -> Option<DetectedTool> {
        if !self.typst_binary_probed {
            self.typst_binary_probed = true;
            self.detected_typst = detect_typst_binary(self.user_settings.configured_typst_path());
        }
        self.detected_typst.clone()
    }

    /// Lazily probes `typst` and `tinymist` and starts the background `tinymist lsp` server on
    /// demand, keeping non-Typst workspaces at zero background processes and minimal RAM.
    pub fn ensure_typst_toolchain(
        &mut self,
    ) -> (Option<DetectedTool>, Option<DetectedTool>, Option<u32>) {
        let _ = self.ensure_typst_binary_fast();
        if !self.typst_toolchain_probed {
            self.typst_toolchain_probed = true;
            self.detected_tinymist =
                detect_tinymist_binary(self.user_settings.configured_tinymist_path());
        }
        if self.tinymist_lsp.is_none() {
            self.tinymist_lsp = self.detected_tinymist.as_ref().and_then(|tool| {
                TinymistLspClient::start(
                    &tool.path,
                    &self.workspace_root,
                    &self.tinymist,
                    &self.net_gate,
                )
                .ok()
                .map(Arc::new)
            });
        }
        let pid = self
            .tinymist_lsp
            .as_ref()
            .and_then(|lsp| lsp.is_running().then(|| lsp.pid()));
        (
            self.detected_typst.clone(),
            self.detected_tinymist.clone(),
            pid,
        )
    }

    /// Stops the legacy warm `typst watch` subprocess to reclaim RAM.
    pub fn release_typst_watch(&mut self) {
        if let Some(w) = self.typst_watch.take() {
            w.stop();
        }
    }

    /// Stops and cleans up the warm `typst watch` and `tinymist` SyncTeX sessions for a closed preview tab.
    pub fn release_typst_watch_for_tab(&mut self, tab_id: u64) {
        if let Some(w) = self.typst_watches.remove(&tab_id) {
            w.stop();
        }
        if let Some(h) = self.hibernated_typst_watches.remove(&tab_id) {
            h.stop();
        }
        if let Some(s) = self.tinymist_syncs.remove(&tab_id) {
            s.stop();
        }
        self.in_process_typst.remove(&tab_id);
    }

    /// Drops the previously hibernated disk snapshot for `tab_id` once its freshly woken watcher
    /// has published new pages.
    pub fn drop_hibernated_typst_for_tab(&mut self, tab_id: u64) {
        if let Some(h) = self.hibernated_typst_watches.remove(&tab_id) {
            h.stop();
        }
    }

    /// Hibernates every `typst.exe` watch process and stops every `tinymist.exe` SyncTeX session
    /// EXCEPT `active_tab_id`.
    ///
    /// Hibernated watch sessions terminate their `typst.exe` subprocess immediately (freeing 100%
    /// of its compiler RAM (often 300+ MB on 147-page documents!) while preserving their rendered
    /// PNG files on disk so clicking back to that preview tab displays in `0 ms`.
    pub fn hibernate_other_typst_sessions(&mut self, active_tab_id: Option<u64>) {
        if let Some(w) = self.typst_watch.take() {
            w.stop();
        }
        for (&id, session) in &self.typst_watches {
            if Some(id) != active_tab_id && session.is_running() {
                session.hibernate();
            }
        }
        let stale_sync_ids: Vec<u64> = self
            .tinymist_syncs
            .keys()
            .copied()
            .filter(|&id| Some(id) != active_tab_id)
            .collect();
        for id in stale_sync_ids {
            if let Some(old) = self.tinymist_syncs.remove(&id) {
                old.stop();
            }
        }
    }

    /// Strictly tears down EVERY background compiler, watcher, SyncTeX socket, and in-process
    /// Typst world belonging to any tab outside `active_tab_ids` (all hibernated workspaces),
    /// and stops `tinymist lsp` whenever the active workspace has no Typst tabs.
    ///
    /// Guarantees that every non-active workspace maintains strictly 0 live subprocesses, 0
    /// watcher threads, and 0 cached Typst compiler worlds.
    pub fn hibernate_inactive_workspace_resources(
        &mut self,
        active_tab_ids: &HashSet<u64>,
        active_workspace_has_typst: bool,
    ) -> WorkspaceHibernationReport {
        let mut report = WorkspaceHibernationReport::default();

        if let Some(w) = self.typst_watch.take() {
            w.stop();
            report.stopped_typst_watches += 1;
        }

        let stale_watches: Vec<u64> = self
            .typst_watches
            .keys()
            .copied()
            .filter(|id| !active_tab_ids.contains(id))
            .collect();
        for id in stale_watches {
            if let Some(w) = self.typst_watches.remove(&id) {
                w.stop();
                report.stopped_typst_watches += 1;
            }
        }

        let stale_hibernated: Vec<u64> = self
            .hibernated_typst_watches
            .keys()
            .copied()
            .filter(|id| !active_tab_ids.contains(id))
            .collect();
        for id in stale_hibernated {
            if let Some(h) = self.hibernated_typst_watches.remove(&id) {
                h.stop();
                report.stopped_hibernated_watches += 1;
            }
        }

        let stale_syncs: Vec<u64> = self
            .tinymist_syncs
            .keys()
            .copied()
            .filter(|id| !active_tab_ids.contains(id))
            .collect();
        for id in stale_syncs {
            if let Some(s) = self.tinymist_syncs.remove(&id) {
                s.stop();
                report.stopped_tinymist_syncs += 1;
            }
        }

        let stale_inproc: Vec<u64> = self
            .in_process_typst
            .keys()
            .copied()
            .filter(|id| !active_tab_ids.contains(id))
            .collect();
        for id in stale_inproc {
            if self.in_process_typst.remove(&id).is_some() {
                report.dropped_in_process_typst += 1;
            }
        }

        if !active_workspace_has_typst && self.tinymist_lsp.take().is_some() {
            self.typst_doc_version = 0;
            report.stopped_tinymist_lsp = true;
        }

        report
    }

    /// Inspects whether any background compiler, watch, or SyncTeX handle remains alive for tabs
    /// outside `active_tab_ids` (used for strict zero-activity verification).
    #[must_use]
    pub fn inactive_workspace_activity(
        &self,
        active_tab_ids: &HashSet<u64>,
    ) -> InactiveWorkspaceActivity {
        InactiveWorkspaceActivity {
            inactive_typst_watches: self
                .typst_watches
                .keys()
                .filter(|id| !active_tab_ids.contains(id))
                .count(),
            inactive_hibernated_watches: self
                .hibernated_typst_watches
                .keys()
                .filter(|id| !active_tab_ids.contains(id))
                .count(),
            inactive_tinymist_syncs: self
                .tinymist_syncs
                .keys()
                .filter(|id| !active_tab_ids.contains(id))
                .count(),
            inactive_in_process_typst: self
                .in_process_typst
                .keys()
                .filter(|id| !active_tab_ids.contains(id))
                .count(),
            legacy_watch_running: self.typst_watch.as_ref().is_some_and(|w| w.is_running()),
        }
    }

    /// Stops all active per-tab `typst watch` and `tinymist` SyncTeX sessions.
    pub fn release_all_typst_watches(&mut self) {
        if let Some(w) = self.typst_watch.take() {
            w.stop();
        }
        for (_, w) in self.typst_watches.drain() {
            w.stop();
        }
        for (_, h) in self.hibernated_typst_watches.drain() {
            h.stop();
        }
        for (_, s) in self.tinymist_syncs.drain() {
            s.stop();
        }
        self.in_process_typst.clear();
    }

    /// Gets or creates an isolated native [`InProcessTypstSession`] for `tab_id` (zero subprocesses).
    pub fn in_process_typst_for_tab(&mut self, tab_id: u64) -> Arc<InProcessTypstSession> {
        Arc::clone(
            self.in_process_typst
                .entry(tab_id)
                .or_insert_with(|| Arc::new(InProcessTypstSession::new())),
        )
    }

    /// Returns the existing [`InProcessTypstSession`] for `tab_id`, if already initialized.
    #[must_use]
    pub fn get_in_process_typst_for_tab(&self, tab_id: u64) -> Option<Arc<InProcessTypstSession>> {
        self.in_process_typst.get(&tab_id).cloned()
    }

    /// Resolves the `tinymist` binary path, effective working directory, and `NetGate` needed to
    /// spawn a [`TinymistSyncSession`] off the UI thread via `blocking(...)`.
    pub fn prepare_tinymist_sync_launch(
        &mut self,
        working_dir: Option<&Path>,
    ) -> Option<(PathBuf, PathBuf, NetGate)> {
        if self.detected_tinymist.is_none() {
            self.detected_tinymist =
                detect_tinymist_binary(self.user_settings.configured_tinymist_path());
        }
        let tool = self.detected_tinymist.clone()?;
        let effective_dir = working_dir
            .filter(|d| d.is_dir())
            .unwrap_or(self.workspace_root.as_path())
            .to_path_buf();
        Some((tool.path, effective_dir, self.net_gate.clone()))
    }

    /// Registers an already-connected [`TinymistSyncSession`] for `tab_id`, strictly keeping at
    /// most ONE live `tinymist preview` process across all tabs so background RAM stays minimal.
    pub fn insert_tinymist_sync_for_tab(&mut self, tab_id: u64, session: Arc<TinymistSyncSession>) {
        let others: Vec<u64> = self
            .tinymist_syncs
            .keys()
            .copied()
            .filter(|&k| k != tab_id)
            .collect();
        for evict_id in others {
            if let Some(old) = self.tinymist_syncs.remove(&evict_id) {
                old.stop();
            }
        }
        if let Some(prev) = self.tinymist_syncs.insert(tab_id, session) {
            prev.stop();
        }
    }

    /// Returns the active [`TinymistSyncSession`] for `tab_id`, if connected.
    #[must_use]
    pub fn tinymist_sync_for_tab(&self, tab_id: u64) -> Option<Arc<TinymistSyncSession>> {
        self.tinymist_syncs
            .get(&tab_id)
            .filter(|s| s.is_connected())
            .cloned()
    }

    /// Updates the eager dark-mode PNG flag across all running incremental `typst watch` sessions.
    pub fn set_all_typst_watches_dark_mode(&self, dark: bool) {
        if let Some(w) = self.typst_watch.as_ref() {
            w.set_dark_mode(dark);
        }
        for w in self.typst_watches.values() {
            w.set_dark_mode(dark);
        }
    }

    /// Gets or starts a dedicated persistent warm `typst watch` session for `tab_id`, hibernating
    /// every other tab's `typst.exe` process so at most ONE compiler process ever resides in RAM.
    /// Returns `(session, newly_started)`.
    pub fn get_or_start_typst_watch_for_tab(
        &mut self,
        tab_id: u64,
        source: &str,
        working_dir: Option<&Path>,
        dark_mode: bool,
    ) -> (Option<Arc<TypstWatchSession>>, bool) {
        // Strictly ensure no OTHER tab keeps an idle `typst.exe` or `tinymist.exe` in RAM!
        self.hibernate_other_typst_sessions(Some(tab_id));

        if let Some(existing) = self.typst_watches.get(&tab_id).cloned()
            && existing.is_running()
        {
            existing.set_dark_mode(dark_mode);
            existing.update_source(source);
            self.sync_typst_source_to_lsp(source);
            return (Some(existing), false);
        }
        let Some(typst_tool) = self.ensure_typst_binary_fast() else {
            return (None, false);
        };
        let effective_dir = working_dir
            .filter(|d| d.is_dir())
            .unwrap_or(self.workspace_root.as_path());
        // Keep preview crisp (minimum 144 PPI, default 160 PPI) while direct-file decoding and the
        // 32 MiB NSH image budget keep RAM tiny.
        let ppi = self.user_settings.typst_preview_ppi.max(144);
        let Ok(session) = TypstWatchSession::start_with_dark_mode(
            &typst_tool.path,
            Some(effective_dir),
            source,
            ppi,
            &self.net_gate,
            dark_mode,
        ) else {
            return (None, false);
        };
        let arc = Arc::new(session);
        // If `tab_id` previously had a hibernated session whose PNGs are currently displayed on
        // screen, keep its `tmp_dir` alive in `hibernated_typst_watches` until the fresh watcher
        // publishes its first revision.
        if let Some(prev) = self.typst_watches.insert(tab_id, Arc::clone(&arc)) {
            self.hibernated_typst_watches.insert(tab_id, prev);
        }
        self.sync_typst_source_to_lsp(source);
        (Some(arc), true)
    }

    /// Pushes an edit to an ALREADY-running warm `typst watch` session for `tab_id` (zero spawn,
    /// sub-millisecond channel send for instant incremental recompile).
    pub fn push_edit_to_typst_tab(&mut self, tab_id: u64, source: &str) -> bool {
        if let Some(existing) = self.typst_watches.get(&tab_id)
            && existing.is_running()
        {
            existing.update_source(source);
            if let Some(sync) = self.tinymist_syncs.get(&tab_id)
                && sync.is_connected()
            {
                sync.update_memory_file(source);
            }
            self.sync_typst_source_to_lsp(source);
            return true;
        }
        false
    }

    /// Ensures a persistent warm `typst watch` incremental preview session is running and returns
    /// an [`Arc`] handle to it. Also opens the active document in [`Self::tinymist_lsp`].
    pub fn ensure_typst_watch(&mut self, initial_source: &str) -> Option<Arc<TypstWatchSession>> {
        let _ = self.ensure_typst_toolchain();
        if let Some(existing) = self.typst_watch.as_ref()
            && existing.is_running()
        {
            return Some(Arc::clone(existing));
        }
        let typst_bin = self.detected_typst.as_ref()?.path.clone();
        let ppi = self.user_settings.typst_preview_ppi;
        let session = TypstWatchSession::start(
            &typst_bin,
            Some(&self.workspace_root),
            initial_source,
            ppi,
            &self.net_gate,
        )
        .ok()
        .map(Arc::new)?;
        self.typst_watch = Some(Arc::clone(&session));
        self.sync_typst_source_to_lsp(initial_source);
        Some(session)
    }

    /// Non-blockingly pushes updated Typst source text to BOTH the warm `typst watch` session
    /// (sub-40ms incremental compile) and the live `tinymist lsp` client (`didChange`).
    pub fn push_typst_source(&mut self, source: &str) -> Option<Arc<TypstWatchSession>> {
        let already_running = self
            .typst_watch
            .as_ref()
            .is_some_and(|watch| watch.is_running());
        let session = self.ensure_typst_watch(source);
        if already_running && let Some(ref watch) = session {
            watch.update_source(source);
        }
        self.sync_typst_source_to_lsp(source);
        session
    }

    /// Syncs `source` into the live `tinymist lsp` session (`didOpen` on first sync, then `didChange`).
    pub fn sync_typst_source_to_lsp(&mut self, source: &str) {
        let Some((lsp, uri, version, is_open)) = self.take_typst_lsp_sync_handle() else {
            return;
        };
        if is_open {
            lsp.did_open(&uri, source);
        } else {
            lsp.did_change(&uri, version, source);
        }
    }

    /// Advances the Typst LSP document version in `O(1)` and returns the handle needed to send
    /// `didOpen`/`didChange` off the UI thread inside `blocking(...)`.
    pub fn take_typst_lsp_sync_handle(
        &mut self,
    ) -> Option<(Arc<TinymistLspClient>, String, i32, bool)> {
        let lsp = self.tinymist_lsp.as_ref()?;
        if !lsp.is_running() {
            return None;
        }
        let is_open = if self.typst_doc_version == 0 {
            self.typst_doc_version = 1;
            true
        } else {
            self.typst_doc_version = self.typst_doc_version.saturating_add(1);
            false
        };
        Some((
            Arc::clone(lsp),
            self.typst_doc_uri.clone(),
            self.typst_doc_version,
            is_open,
        ))
    }

    /// Formats `source` using the live `tinymist lsp` (`typstyle` / `typstfmt`) engine.
    pub fn format_typst_source(&mut self, source: &str) -> Result<String, String> {
        let _ = self.ensure_typst_toolchain();
        self.sync_typst_source_to_lsp(source);
        let lsp = self
            .tinymist_lsp
            .as_ref()
            .filter(|l| l.is_running())
            .ok_or_else(|| {
                "Tinymist LSP is not running (set tinymist path in Settings)".to_owned()
            })?;
        lsp.format_document(&self.typst_doc_uri, Duration::from_millis(800))
            .ok_or_else(|| "Document is already formatted".to_owned())
    }

    /// Toggles `tinymist.pinMain` on the active Typst document and returns the newly pinned display name.
    pub fn toggle_pin_main(&mut self, tab_title: &str) -> Option<String> {
        if self.pinned_main.is_some() {
            self.pinned_main = None;
            if let Some(lsp) = self.tinymist_lsp.as_ref() {
                let _ = lsp.pin_main(None);
            }
            None
        } else {
            let candidate = self.workspace_root.join(tab_title);
            self.pinned_main = Some(candidate.clone());
            if let Some(lsp) = self.tinymist_lsp.as_ref() {
                let _ = lsp.pin_main(Some(&candidate));
            }
            Some(tab_title.to_owned())
        }
    }

    /// Clears Tinymist compiler caches (`tinymist.clearCache`) and resets all warm watch sessions.
    pub fn clear_typst_cache(&mut self) -> Result<(), String> {
        self.release_all_typst_watches();
        if let Some(lsp) = self.tinymist_lsp.as_ref()
            && lsp.is_running()
        {
            // Best-effort LSP cache clear (do not fail if tinymist is still warming up fonts).
            let _ = lsp.clear_cache();
        }
        Ok(())
    }

    /// Lists available Typst fonts via `<typst> fonts`.
    #[must_use]
    pub fn query_typst_fonts(&mut self) -> Vec<String> {
        let _ = self.ensure_typst_toolchain();
        let Some(typst) = self.detected_typst.as_ref() else {
            return Vec::new();
        };
        list_available_typst_fonts(&typst.path, Some(&self.workspace_root))
    }

    /// Returns a cloned handle to the live `tinymist lsp` client and active document URI for
    /// background completion/hover queries.
    #[must_use]
    pub fn tinymist_lsp_handle(&self) -> Option<(Arc<TinymistLspClient>, String)> {
        let lsp = self.tinymist_lsp.as_ref().filter(|l| l.is_running())?;
        Some((Arc::clone(lsp), self.typst_doc_uri.clone()))
    }

    /// Queries live `tinymist lsp` completions & hover at the trailing cursor position of `source`.
    #[must_use]
    pub fn query_lsp_assist_sync(
        lsp: &TinymistLspClient,
        uri: &str,
        source: &str,
    ) -> (Vec<LspCompletionItem>, Option<LspHoverInfo>) {
        let line = u32::try_from(source.bytes().filter(|&b| b == b'\n').count()).unwrap_or(0);
        let col_utf16 = source.rsplit('\n').next().map_or(0, |last| {
            u32::try_from(last.encode_utf16().count()).unwrap_or(0)
        });
        let items = lsp.request_completions(uri, line, col_utf16, Duration::from_millis(160));
        let hover = lsp.request_hover(
            uri,
            line,
            col_utf16.saturating_sub(1),
            Duration::from_millis(140),
        );
        (items, hover)
    }

    /// Exports `source` using the real system `typst` / `tinymist` binary into `<workspace_root>/exports/`.
    pub fn export_typst_document(
        &mut self,
        source: &str,
        tab_title: &str,
        action: TypstExportAction,
    ) -> Result<PathBuf, String> {
        let exports_dir = self.workspace_root.join("exports");
        std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
        let stem = Path::new(tab_title)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("document");

        let options = ecclesia_typst::ExportOptions::default();
        let format = action.to_export_format(self.user_settings.typst_preview_ppi, &options);
        let suffix = action.output_filename_suffix(false);
        let out_path = exports_dir.join(format!("{stem}{suffix}"));

        self.export_typst_with_options(source, format, &options, &out_path)
    }

    /// Formats a path relative to `workspace_root` when possible.
    #[must_use]
    pub fn relative_display_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.workspace_root)
            .map_or_else(|_| path.display().to_string(), |p| p.display().to_string())
    }

    /// Reloads `<workspace_root>/tinymist.lock` into [`Self::tinymist_lock`] if present.
    pub fn reload_tinymist_lock(&mut self) {
        self.tinymist_lock = load_tinymist_lock(&self.workspace_root);
    }

    /// Resolves the effective Typst main entry file for `active_file`.
    ///
    /// Precedence matches Tinymist:
    /// 1. Explicitly pinned main file ([`Self::pinned_main`]).
    /// 2. Matching document entry in [`Self::tinymist_lock`] via [`ProjectResolutionState`].
    /// 3. `active_file` itself.
    #[must_use]
    pub fn resolve_typst_entry_for_file(&self, active_file: Option<&Path>) -> Option<PathBuf> {
        let mut state = match &self.tinymist_lock {
            Some(db) => ProjectResolutionState::with_lock_database(
                ProjectResolutionMode::LockDatabase,
                db.clone(),
            ),
            None => ProjectResolutionState::new(self.tinymist.project_resolution),
        };
        if let Some(pinned) = &self.pinned_main {
            let resolved_pinned = if pinned.is_absolute() {
                pinned.clone()
            } else {
                self.workspace_root.join(pinned)
            };
            state.pin_main(resolved_pinned);
        }

        if let Some(active) = active_file {
            let resolved_active = if active.is_absolute() {
                active.to_path_buf()
            } else {
                self.workspace_root.join(active)
            };
            Some(state.effective_main(&resolved_active))
        } else if let Some(pinned) = state.pinned_main() {
            Some(pinned.to_path_buf())
        } else {
            self.tinymist_lock
                .as_ref()
                .and_then(|db| db.entries().first().map(|entry| entry.main.clone()))
        }
    }

    /// Scans `workspace_root` and its immediate subdirectories (bounded to 12 files, `<= 2 MiB`
    /// each) for `.bib`, `.yml`, and `.yaml` bibliography files and parses them via
    /// [`parse_bibtex_entries`] and [`parse_hayagriva_entries`].
    #[must_use]
    pub fn collect_workspace_bib_entries(&self) -> Vec<BibEntry> {
        const MAX_BIB_FILES: usize = 12;
        const MAX_BIB_FILE_BYTES: u64 = 2 * 1024 * 1024;

        let mut candidate_files: Vec<PathBuf> = Vec::new();
        let mut immediate_subdirs: Vec<PathBuf> = Vec::new();

        if let Ok(read_dir) = std::fs::read_dir(&self.workspace_root) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                if path.is_dir() {
                    if !is_skipped_scan_dir(&name) {
                        immediate_subdirs.push(path);
                    }
                } else if is_bib_or_hayagriva_path(&path) {
                    candidate_files.push(path);
                }
            }
        }

        immediate_subdirs.sort();
        for subdir in immediate_subdirs {
            if let Ok(read_dir) = std::fs::read_dir(&subdir) {
                for entry in read_dir.flatten() {
                    let path = entry.path();
                    if path.is_file() && is_bib_or_hayagriva_path(&path) {
                        candidate_files.push(path);
                    }
                }
            }
        }

        candidate_files.sort();

        let mut entries = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();
        let mut scanned_files = 0usize;

        for path in candidate_files {
            if scanned_files >= MAX_BIB_FILES {
                break;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_BIB_FILE_BYTES {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            scanned_files += 1;

            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let parsed = match ext.as_deref() {
                Some("bib") => parse_bibtex_entries(&raw),
                Some("yml" | "yaml") => parse_hayagriva_entries(&raw),
                _ => Vec::new(),
            };
            for item in parsed {
                if seen_keys.insert(item.key.clone()) {
                    entries.push(item);
                }
            }
        }

        entries
    }

    /// Discovers project-local `.ttf`/`.otf`/`.ttc` font files under `workspace_root` (up to
    /// depth 3, bounded to 64 fonts) alongside system & bundled Typst fonts from
    /// [`list_available_typst_fonts`]. Returns `(project_fonts, system_fonts)`.
    #[must_use]
    pub fn list_project_and_system_fonts(&mut self) -> (Vec<String>, Vec<String>) {
        let project_fonts = discover_project_fonts(&self.workspace_root);
        let system_fonts = match self.ensure_typst_binary_fast() {
            Some(typst) => list_available_typst_fonts(&typst.path, Some(&self.workspace_root)),
            None => Vec::new(),
        };
        (project_fonts, system_fonts)
    }

    /// Compiles `source` to `output_path` using [`build_compile_args_with_options`], supporting
    /// `PDF`, `PNG`, `SVG`, `HTML`, `Bundle`, `Markdown`, `LaTeX`, `Docx`, `Text`, `Pdfpc`,
    /// `AnsiHighlight`, and `Query`, while honoring [`Self::net_gate`] Air-Gapped Offline Mode,
    /// [`Self::pinned_main`], and [`Self::workspace_root`].
    pub fn export_typst_with_options(
        &mut self,
        source: &str,
        format: ExportFormat,
        options: &ExportOptions,
        output_path: &Path,
    ) -> Result<PathBuf, String> {
        let _ = self.ensure_typst_toolchain();

        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        let (entry_path, temp_input) = if let Some(pinned) = &self.pinned_main
            && pinned.is_file()
        {
            (pinned.clone(), None)
        } else {
            let tmp_input = self
                .workspace_root
                .join(".ecclesia")
                .join(format!("export_opt_{}.typ", std::process::id()));
            if let Some(parent) = tmp_input.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&tmp_input, source).map_err(|e| e.to_string())?;
            (tmp_input.clone(), Some(tmp_input))
        };

        let mut effective_config = self.tinymist.clone();
        if let Some(lock_entry) = self
            .tinymist_lock
            .as_ref()
            .and_then(|db| db.resolve_for_file(&entry_path))
        {
            if effective_config.root_path.is_none()
                && let Some(root) = &lock_entry.root
            {
                effective_config.root_path = Some(root.clone());
            }
            for font_dir in &lock_entry.font_paths {
                if !effective_config.font_paths.contains(font_dir) {
                    effective_config.font_paths.push(font_dir.clone());
                }
            }
        }
        if effective_config.root_path.is_none() && self.workspace_root.is_dir() {
            effective_config.root_path = Some(self.workspace_root.clone());
        }

        let invocation = match build_compile_args_with_options(
            &effective_config,
            &entry_path,
            &format,
            output_path,
            options,
        ) {
            Ok(inv) => inv,
            Err(err) => {
                if let Some(tmp) = temp_input {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(err.to_string());
            }
        };

        let binary = if let Some(server_override) = &effective_config.server_path {
            server_override.clone()
        } else {
            match invocation.driver {
                CompilerDriverKind::TypstCli => self
                    .detected_typst
                    .as_ref()
                    .or(self.detected_tinymist.as_ref())
                    .map(|t| t.path.clone())
                    .ok_or_else(|| {
                        if let Some(ref tmp) = temp_input {
                            let _ = std::fs::remove_file(tmp);
                        }
                        "System `typst` binary not found (configure in Settings)".to_owned()
                    })?,
                CompilerDriverKind::TinymistCli => self
                    .detected_tinymist
                    .as_ref()
                    .map(|t| t.path.clone())
                    .ok_or_else(|| {
                        if let Some(ref tmp) = temp_input {
                            let _ = std::fs::remove_file(tmp);
                        }
                        "System `tinymist` binary not found (required for this export format/options; configure in Settings)".to_owned()
                    })?,
            }
        };

        let mut cmd = Command::new(&binary);
        cmd.args(&invocation.args).stdin(Stdio::null());
        if self.workspace_root.is_dir() {
            cmd.current_dir(&self.workspace_root);
        }
        configure_background_command(&mut cmd);
        if self.net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
        }

        let output = cmd.output();
        if let Some(tmp) = temp_input {
            let _ = std::fs::remove_file(tmp);
        }

        let output =
            output.map_err(|e| format!("Failed to execute `{}`: {e}", binary.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                format!(
                    "Compiler `{}` exited with status {:?}",
                    binary.display(),
                    output.status.code()
                )
            } else {
                stderr
            });
        }

        if matches!(format, ExportFormat::Query { .. }) {
            std::fs::write(output_path, &output.stdout).map_err(|e| e.to_string())?;
        }

        Ok(output_path.to_path_buf())
    }

    /// Profiles compilation of `source` via `tinymist.getDocumentTrace` (falling back to a timed
    /// [`SubprocessTypstBackend::compile_document`] run serialized with [`export_speedscope_json`]),
    /// writes `<workspace_root>/exports/profile.speedscope.json`, and returns `(path, summary_text)`.
    pub fn profile_typst_document(&mut self, source: &str) -> Result<(PathBuf, String), String> {
        let _ = self.ensure_typst_toolchain();

        let exports_dir = self.workspace_root.join("exports");
        std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
        let profile_path = exports_dir.join("profile.speedscope.json");

        // 1. Prefer live `tinymist.getDocumentTrace` when the LSP is running and returns a valid
        //    Speedscope JSON document.
        if let Some(lsp) = self.tinymist_lsp.clone().filter(|l| l.is_running()) {
            self.sync_typst_source_to_lsp(source);
            if let Some(trace) =
                lsp.request_document_trace(&self.typst_doc_uri, Duration::from_secs(3))
                && !trace.trim().is_empty()
                && serde_json::from_str::<serde_json::Value>(&trace)
                    .ok()
                    .is_some_and(|v| v.get("profiles").is_some() || v.get("$schema").is_some())
            {
                std::fs::write(&profile_path, &trace).map_err(|e| e.to_string())?;
                let summary = format!(
                    "Captured Tinymist trace ({} bytes) -> {}",
                    trace.len(),
                    self.relative_display_path(&profile_path)
                );
                return Ok((profile_path, summary));
            }
        }

        // 2. Fallback: timed compile via `SubprocessTypstBackend::compile_document` +
        //    `export_speedscope_json` from its `profile_samples`.
        let typst_bin = self
            .detected_typst
            .as_ref()
            .map(|t| t.path.clone())
            .ok_or_else(|| "System `typst` binary not found (configure in Settings)".to_owned())?;
        let tinymist_bin = self
            .detected_tinymist
            .as_ref()
            .map(|t| t.path.clone())
            .unwrap_or_else(|| typst_bin.clone());

        let ecclesia_dir = self.workspace_root.join(".ecclesia");
        std::fs::create_dir_all(&ecclesia_dir).map_err(|e| e.to_string())?;
        let tmp_input = ecclesia_dir.join(format!("profile_src_{}.typ", std::process::id()));
        let tmp_pdf = ecclesia_dir.join(format!("profile_out_{}.pdf", std::process::id()));
        std::fs::write(&tmp_input, source).map_err(|e| e.to_string())?;

        let mut effective_config = self.tinymist.clone();
        if effective_config.root_path.is_none() && self.workspace_root.is_dir() {
            effective_config.root_path = Some(self.workspace_root.clone());
        }

        let backend = SubprocessTypstBackend::new(self.net_gate.clone())
            .with_typst_binary(typst_bin)
            .with_tinymist_binary(tinymist_bin);
        let compile_res = backend.compile_document(
            &tmp_input,
            &effective_config,
            &ExportFormat::Pdf(PdfStandard::Pdf17),
            &tmp_pdf,
        );
        let _ = std::fs::remove_file(&tmp_input);
        let _ = std::fs::remove_file(&tmp_pdf);

        let compile_output = compile_res.map_err(|e| e.to_string())?;
        let speedscope_json =
            export_speedscope_json("document.typ", &compile_output.profile_samples)
                .map_err(|e| e.to_string())?;
        std::fs::write(&profile_path, &speedscope_json).map_err(|e| e.to_string())?;

        let summary = format!(
            "Compiled in {} ms ({} sample(s), {} diagnostic(s)) -> {}",
            compile_output.compile_time_ms,
            compile_output.profile_samples.len(),
            compile_output.diagnostics.len(),
            self.relative_display_path(&profile_path)
        );
        Ok((profile_path, summary))
    }

    /// Pushes updated Tinymist LSP configuration (`hoverPeriscope`, `formatterMode`,
    /// `exportTarget`, `lint`, `semanticTokens`) via `workspace/didChangeConfiguration` when the
    /// live [`Self::tinymist_lsp`] server is running.
    pub fn push_lsp_configuration(&self) {
        let Some(lsp) = self.tinymist_lsp.as_ref().filter(|l| l.is_running()) else {
            return;
        };

        let hover_periscope = match &self.tinymist.hover_periscope {
            HoverPeriscopeMode::Disable => serde_json::Value::String("disable".to_owned()),
            HoverPeriscopeMode::Enable => serde_json::Value::String("enable".to_owned()),
            HoverPeriscopeMode::Custom {
                y_above,
                y_below,
                scale,
            } => serde_json::json!({
                "enable": true,
                "yAbove": y_above,
                "yBelow": y_below,
                "scale": scale,
            }),
        };
        let formatter_mode = match self.tinymist.formatter_mode {
            FormatterMode::Disable => "disable",
            FormatterMode::Typstyle => "typstyle",
            FormatterMode::Typstfmt => "typstfmt",
        };
        let export_target = match self.tinymist.export_target {
            ExportTarget::Paged => "paged",
            ExportTarget::Html => "html",
            ExportTarget::Bundle => "bundle",
        };
        let lint_when = match self.tinymist.lint_when {
            LintWhen::OnType => "onType",
            LintWhen::OnSave => "onSave",
        };
        let semantic_tokens = match self.tinymist.semantic_tokens {
            SemanticTokensMode::Enable => "enable",
            SemanticTokensMode::Disable => "disable",
        };

        let settings = serde_json::json!({
            "hoverPeriscope": hover_periscope,
            "formatterMode": formatter_mode,
            "formatterPrintWidth": self.tinymist.formatter_print_width,
            "formatterIndentSize": self.tinymist.formatter_indent_size,
            "formatterProseWrap": self.tinymist.formatter_prose_wrap,
            "exportTarget": export_target,
            "lint": {
                "enabled": self.tinymist.lint_enabled,
                "when": lint_when,
            },
            "semanticTokens": semantic_tokens,
        });
        lsp.update_configuration(settings);
    }

    /// Queries rich hover documentation (including Tinymist Periscope SVG preview URIs) at
    /// 0-based `(line, col)`, falling back to offline built-in Typst command documentation from
    /// `source` if the LSP returns no hover.
    #[must_use]
    pub fn query_lsp_hover_rich(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
        source: &str,
        line: u32,
        col: u32,
    ) -> Option<LspHoverInfo> {
        if lsp.is_running()
            && let Some(hover) = lsp.request_hover(uri, line, col, Duration::from_millis(250))
        {
            return Some(hover);
        }
        extract_typst_hover_fallback(source, line, col)
    }

    /// Queries go-to-definition (`textDocument/definition`) at 0-based `(line, col)`.
    #[must_use]
    pub fn query_lsp_definition(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
        line: u32,
        col: u32,
    ) -> Option<LspLocation> {
        if !lsp.is_running() {
            return None;
        }
        lsp.request_definition(uri, line, col, Duration::from_millis(250))
    }

    /// Queries code actions and quick-fixes (`textDocument/codeAction`) for the given 0-based range.
    #[must_use]
    pub fn query_lsp_code_actions(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
    ) -> Vec<LspCodeAction> {
        if !lsp.is_running() {
            return Vec::new();
        }
        lsp.request_code_actions(
            uri,
            start_line,
            start_col,
            end_line,
            end_col,
            Duration::from_millis(250),
        )
    }

    /// Queries Tinymist's `tinymist.getResources("/package/by-namespace")` endpoint and returns
    /// sorted `(namespace, name, versions)` tuples for installed/cached Typst packages.
    #[must_use]
    pub fn query_lsp_packages(lsp: &Arc<TinymistLspClient>) -> Vec<(String, String, Vec<String>)> {
        if !lsp.is_running() {
            return Vec::new();
        }
        let Some(value) =
            lsp.request_resources("/package/by-namespace", Duration::from_millis(400))
        else {
            return Vec::new();
        };
        parse_lsp_packages_resource(&value)
    }

    /// Persists [`Self::user_settings`] and pushes updated Typst LSP configuration via
    /// [`Self::push_lsp_configuration`].
    pub fn save_typst_experience_settings(&mut self) {
        self.persist_user_settings();
        self.push_lsp_configuration();
    }

    /// Adds an inline review comment anchored to `(start_line, start_col)..(end_line, end_col)`
    /// in `file_key` and persists [`Self::review_comments`] to `.ecclesia/review_comments.json`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_review_comment(
        &mut self,
        file_key: &str,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
        quote: &str,
        body: &str,
    ) {
        let author = self
            .identities
            .first()
            .map_or("Author", |id| id.git_user_name.as_str())
            .to_owned();
        let _ = self.review_comments.add_comment(
            file_key, start_line, start_col, end_line, end_col, quote, author, body,
        );
        let _ = self.review_comments.save(&self.workspace_root);
    }

    /// Records a deduplicated point-in-time document snapshot for `file_key` and persists
    /// [`Self::snapshot_history`] to `.ecclesia/snapshot_history.json`.
    pub fn record_document_snapshot(&mut self, file_key: &str, label: &str, content: &str) {
        if self
            .snapshot_history
            .record_snapshot(file_key, label, content)
            .is_some()
        {
            let _ = self.snapshot_history.save(&self.workspace_root);
        }
    }

    /// Queries Tinymist LSP `textDocument/rename` off the UI thread, falling back cleanly to
    /// whole-word identifier replacement in `source` when Tinymist is unavailable or returns empty.
    #[must_use]
    pub fn query_lsp_rename(
        lsp: Option<&Arc<TinymistLspClient>>,
        uri: &str,
        source: &str,
        line: u32,
        col: u32,
        new_name: &str,
    ) -> Vec<(String, Vec<LspTextEdit>)> {
        if let Some(client) = lsp
            && client.is_running()
        {
            let edits = client.request_rename(uri, line, col, new_name, Duration::from_millis(600));
            if !edits.is_empty() {
                return edits;
            }
        }
        offline_rename_in_source(uri, source, line, col, new_name)
    }

    /// Queries Tinymist LSP `textDocument/references` off the UI thread, falling back cleanly to
    /// whole-word occurrences inside the active `source` buffer when offline.
    #[must_use]
    pub fn query_lsp_references(
        lsp: Option<&Arc<TinymistLspClient>>,
        uri: &str,
        source: &str,
        line: u32,
        col: u32,
    ) -> Vec<LspLocation> {
        if let Some(client) = lsp
            && client.is_running()
        {
            let locs = client.request_references(uri, line, col, Duration::from_millis(600));
            if !locs.is_empty() {
                return locs;
            }
        }
        offline_references_in_source(uri, source, line, col)
    }

    /// Queries Tinymist LSP `textDocument/signatureHelp` off the UI thread, falling back to
    /// Ecclesia's offline Typst catalog signatures when Tinymist is unavailable.
    #[must_use]
    pub fn query_lsp_signature_help(
        lsp: Option<&Arc<TinymistLspClient>>,
        uri: &str,
        source: &str,
        line: u32,
        col: u32,
    ) -> Option<LspSignatureHelp> {
        if let Some(client) = lsp
            && client.is_running()
            && let Some(sig) =
                client.request_signature_help(uri, line, col, Duration::from_millis(350))
            && !sig.signatures.is_empty()
        {
            return Some(sig);
        }
        offline_signature_help_in_source(source, line, col)
    }

    /// Queries Tinymist LSP `textDocument/inlayHint` across `0..=end_line` off the UI thread.
    #[must_use]
    pub fn query_lsp_inlay_hints(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
        end_line: u32,
    ) -> Vec<LspInlayHint> {
        if !lsp.is_running() {
            return Vec::new();
        }
        lsp.request_inlay_hints(uri, 0, end_line, Duration::from_millis(400))
    }

    /// Queries Tinymist LSP `textDocument/semanticTokens/full` off the UI thread.
    #[must_use]
    pub fn query_lsp_semantic_tokens(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
    ) -> Vec<LspSemanticToken> {
        if !lsp.is_running() {
            return Vec::new();
        }
        lsp.request_semantic_tokens(uri, Duration::from_millis(500))
    }

    /// Queries Tinymist LSP `textDocument/foldingRange` off the UI thread.
    #[must_use]
    pub fn query_lsp_folding_ranges(
        lsp: &Arc<TinymistLspClient>,
        uri: &str,
    ) -> Vec<LspFoldingRange> {
        if !lsp.is_running() {
            return Vec::new();
        }
        lsp.request_folding_ranges(uri, Duration::from_millis(400))
    }

    /// Fires `workspace/willRenameFiles` to Tinymist LSP before renaming `old_path -> new_path`
    /// so Tinymist can return updated `#import` / `#include` edits across workspace files.
    #[must_use]
    pub fn request_will_rename_workspace_file(
        &self,
        old_path: &Path,
        new_path: &Path,
    ) -> Vec<(String, Vec<LspTextEdit>)> {
        let Some(lsp) = self.tinymist_lsp.as_ref().filter(|l| l.is_running()) else {
            return Vec::new();
        };
        let old_uri = TinymistLspClient::path_to_file_uri(old_path);
        let new_uri = TinymistLspClient::path_to_file_uri(new_path);
        lsp.request_will_rename_files(&old_uri, &new_uri, Duration::from_millis(450))
    }

    /// Returns all available Typst fonts, prioritizing the zero-subprocess in-process font store
    /// plus project-local `.ttf`/`.otf` files.
    #[must_use]
    pub fn list_all_typst_fonts_in_process(&self) -> Vec<String> {
        let mut combined: BTreeSet<String> = list_in_process_typst_fonts().into_iter().collect();
        for local in discover_project_fonts(&self.workspace_root) {
            combined.insert(local);
        }
        combined.into_iter().collect()
    }
}

fn is_typst_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn line_col_to_byte_in_str(source: &str, line: u32, col_utf16: u32) -> usize {
    let mut cur_line = 0u32;
    let mut line_start = 0usize;
    for (idx, ch) in source.char_indices() {
        if cur_line == line {
            line_start = idx;
            break;
        }
        if ch == '\n' {
            cur_line += 1;
            line_start = idx + 1;
        }
    }
    if cur_line < line {
        return source.len();
    }
    let slice = &source[line_start..];
    let mut u16_acc = 0u32;
    for (off, ch) in slice.char_indices() {
        if ch == '\n' || ch == '\r' || u16_acc >= col_utf16 {
            return line_start + off;
        }
        u16_acc += ch.len_utf16() as u32;
    }
    source.len()
}

fn extract_ident_at_pos(source: &str, line: u32, col_utf16: u32) -> Option<String> {
    let bytes = source.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = line_col_to_byte_in_str(source, line, col_utf16).min(bytes.len());
    if idx == bytes.len() && idx > 0 {
        idx -= 1;
    }
    if !is_typst_ident_byte(bytes[idx]) && idx > 0 && is_typst_ident_byte(bytes[idx - 1]) {
        idx -= 1;
    }
    if !is_typst_ident_byte(bytes[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_typst_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < bytes.len() && is_typst_ident_byte(bytes[end]) {
        end += 1;
    }
    let word = source.get(start..end)?.trim();
    (!word.is_empty()).then(|| word.to_owned())
}

fn find_ident_occurrences_in_source(source: &str, target: &str) -> Vec<(u32, u32, u32)> {
    if target.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (line_idx, line_text) in source.lines().enumerate() {
        let bytes = line_text.as_bytes();
        let mut search_from = 0usize;
        while let Some(rel) = line_text[search_from..].find(target) {
            let start = search_from + rel;
            let end = start + target.len();
            let left_ok = start == 0 || !is_typst_ident_byte(bytes[start - 1]);
            let right_ok = end >= bytes.len() || !is_typst_ident_byte(bytes[end]);
            if left_ok && right_ok {
                let start_col = line_text[..start].encode_utf16().count() as u32;
                let end_col = line_text[..end].encode_utf16().count() as u32;
                out.push((line_idx as u32, start_col, end_col));
            }
            search_from = end;
        }
    }
    out
}

fn offline_rename_in_source(
    uri: &str,
    source: &str,
    line: u32,
    col: u32,
    new_name: &str,
) -> Vec<(String, Vec<LspTextEdit>)> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Some(ident) = extract_ident_at_pos(source, line, col) else {
        return Vec::new();
    };
    let occs = find_ident_occurrences_in_source(source, &ident);
    if occs.is_empty() {
        return Vec::new();
    }
    let edits = occs
        .into_iter()
        .map(|(l, sc, ec)| LspTextEdit {
            start_line: l,
            start_col: sc,
            end_line: l,
            end_col: ec,
            new_text: trimmed.to_owned(),
        })
        .collect();
    vec![(uri.to_owned(), edits)]
}

fn offline_references_in_source(uri: &str, source: &str, line: u32, col: u32) -> Vec<LspLocation> {
    let Some(ident) = extract_ident_at_pos(source, line, col) else {
        return Vec::new();
    };
    find_ident_occurrences_in_source(source, &ident)
        .into_iter()
        .map(|(l, sc, ec)| LspLocation {
            uri: uri.to_owned(),
            start_line: l,
            start_col: sc,
            end_line: l,
            end_col: ec,
        })
        .collect()
}

fn offline_signature_help_in_source(source: &str, line: u32, col: u32) -> Option<LspSignatureHelp> {
    let byte_pos = line_col_to_byte_in_str(source, line, col).min(source.len());
    let prefix = &source[..byte_pos];
    let bytes = prefix.as_bytes();
    // Walk backwards to find the innermost unclosed `(` and count top-level commas.
    let mut depth = 0i32;
    let mut comma_count = 0u32;
    let mut open_paren = None;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    open_paren = Some(i);
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => comma_count += 1,
            b'\n' if depth == 0 && bytes.len().saturating_sub(i) > 240 => break,
            _ => {}
        }
    }
    let paren_idx = open_paren?;
    let mut fn_end = paren_idx;
    while fn_end > 0 && bytes[fn_end - 1].is_ascii_whitespace() {
        fn_end -= 1;
    }
    let mut fn_start = fn_end;
    while fn_start > 0 && (is_typst_ident_byte(bytes[fn_start - 1]) || bytes[fn_start - 1] == b'.')
    {
        fn_start -= 1;
    }
    let fn_name = prefix.get(fn_start..fn_end)?.trim();
    if fn_name.is_empty() {
        return None;
    }
    let doc = lookup_typst_doc(fn_name)?;
    let params = parse_signature_params(doc.signature);
    let active_parameter = if params.is_empty() {
        0
    } else {
        comma_count.min(params.len().saturating_sub(1) as u32)
    };
    Some(LspSignatureHelp {
        signatures: vec![LspSignatureInformation {
            label: doc.signature.to_owned(),
            documentation: Some(doc.summary.to_owned()),
            parameters: params,
            active_parameter: Some(active_parameter),
        }],
        active_signature: 0,
        active_parameter,
    })
}

fn parse_signature_params(sig: &str) -> Vec<LspSignatureParameter> {
    let Some(open) = sig.find('(') else {
        return Vec::new();
    };
    let Some(close) = sig.rfind(')') else {
        return Vec::new();
    };
    if close <= open + 1 {
        return Vec::new();
    }
    sig[open + 1..close]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| LspSignatureParameter {
            label: p.to_owned(),
            documentation: None,
        })
        .collect()
}

fn load_tinymist_lock(workspace_root: &Path) -> Option<TinymistLockDatabase> {
    const MAX_LOCK_BYTES: u64 = 4 * 1024 * 1024;
    let lock_path = workspace_root.join("tinymist.lock");
    let meta = std::fs::metadata(&lock_path).ok()?;
    if !meta.is_file() || meta.len() > MAX_LOCK_BYTES {
        return None;
    }
    let raw = std::fs::read_to_string(&lock_path).ok()?;
    TinymistLockDatabase::parse(&raw, workspace_root).ok()
}

fn is_skipped_scan_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules")
}

fn is_bib_or_hayagriva_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("bib")
                || ext.eq_ignore_ascii_case("yml")
                || ext.eq_ignore_ascii_case("yaml")
        })
}

fn is_font_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
        })
}

fn discover_project_fonts(workspace_root: &Path) -> Vec<String> {
    const MAX_DEPTH: usize = 3;
    const MAX_PROJECT_FONTS: usize = 64;

    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        if depth > MAX_DEPTH || out.len() >= MAX_PROJECT_FONTS {
            return;
        }
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<(String, PathBuf, bool)> = read_dir
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let path = e.path();
                let is_dir = path.is_dir();
                if is_dir && is_skipped_scan_dir(&name) {
                    return None;
                }
                Some((name, path, is_dir))
            })
            .collect();
        entries.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));

        for (_, path, is_dir) in entries {
            if out.len() >= MAX_PROJECT_FONTS {
                break;
            }
            if is_dir {
                if depth < MAX_DEPTH {
                    walk(root, &path, depth + 1, out);
                }
            } else if is_font_file_path(&path) {
                let display = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(display);
            }
        }
    }

    let mut fonts = Vec::new();
    walk(workspace_root, workspace_root, 0, &mut fonts);
    fonts.sort();
    fonts.dedup();
    fonts
}

fn configure_background_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

fn apply_offline_env(cmd: &mut Command) {
    cmd.env("TYPST_OFFLINE", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:0")
        .env("HTTPS_PROXY", "http://127.0.0.1:0")
        .env("ALL_PROXY", "http://127.0.0.1:0")
        .env("http_proxy", "http://127.0.0.1:0")
        .env("https_proxy", "http://127.0.0.1:0")
        .env("all_proxy", "http://127.0.0.1:0")
        .env("NO_PROXY", "")
        .env("no_proxy", "");
}

fn extract_typst_hover_fallback(source: &str, line: u32, col: u32) -> Option<LspHoverInfo> {
    let line_str = source.lines().nth(line as usize)?;
    let target_u16 = col as usize;
    let mut u16_acc = 0usize;
    let mut cursor_byte = line_str.len();
    for (byte_idx, ch) in line_str.char_indices() {
        if u16_acc >= target_u16 {
            cursor_byte = byte_idx;
            break;
        }
        u16_acc += ch.len_utf16();
    }

    let is_ident_byte = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'#');
    let bytes = line_str.as_bytes();
    let mut start = cursor_byte.min(bytes.len());
    let mut end = start;

    if start == bytes.len() && start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }

    if start >= end {
        return None;
    }
    let token = line_str[start..end].trim_matches('.');
    if token.is_empty() {
        return None;
    }

    let entry = lookup_typst_doc(token)?;
    let markdown = format!(
        "```typst\n{}\n```\n\n{}\n\n{}",
        entry.signature, entry.summary, entry.details
    );
    let contents = format!("{}\n\n{}", entry.signature, entry.summary);
    Some(LspHoverInfo {
        contents,
        markdown,
        periscope_svg_uri: None,
        range_start_line: Some(line),
        range_end_line: Some(line),
    })
}

fn parse_lsp_packages_resource(val: &serde_json::Value) -> Vec<(String, String, Vec<String>)> {
    let mut grouped: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();

    let mut insert_pkg = |namespace: &str, name: &str, version: Option<&str>| {
        let ns = namespace.trim();
        let pkg = name.trim();
        if ns.is_empty() || pkg.is_empty() {
            return;
        }
        let versions = grouped.entry((ns.to_owned(), pkg.to_owned())).or_default();
        if let Some(v) = version.map(str::trim).filter(|v| !v.is_empty()) {
            versions.insert(v.to_owned());
        }
    };

    if let Some(obj) = val.as_object() {
        for (namespace, ns_val) in obj {
            if let Some(arr) = ns_val.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        if let Some((name, ver)) = s.split_once(':') {
                            insert_pkg(namespace, name, Some(ver));
                        } else {
                            insert_pkg(namespace, s, None);
                        }
                    } else if let Some(pkg_obj) = item.as_object() {
                        let Some(name) = pkg_obj.get("name").and_then(serde_json::Value::as_str)
                        else {
                            continue;
                        };
                        let effective_ns = pkg_obj
                            .get("namespace")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or(namespace.as_str());
                        if let Some(ver) =
                            pkg_obj.get("version").and_then(serde_json::Value::as_str)
                        {
                            insert_pkg(effective_ns, name, Some(ver));
                        } else if let Some(vers) = pkg_obj
                            .get("versions")
                            .and_then(serde_json::Value::as_array)
                        {
                            if vers.is_empty() {
                                insert_pkg(effective_ns, name, None);
                            }
                            for v in vers {
                                if let Some(vs) = v.as_str() {
                                    insert_pkg(effective_ns, name, Some(vs));
                                }
                            }
                        } else {
                            insert_pkg(effective_ns, name, None);
                        }
                    }
                }
            } else if let Some(pkg_map) = ns_val.as_object() {
                for (name, pkg_val) in pkg_map {
                    if let Some(vers) = pkg_val.as_array() {
                        if vers.is_empty() {
                            insert_pkg(namespace, name, None);
                        }
                        for v in vers {
                            if let Some(vs) = v.as_str() {
                                insert_pkg(namespace, name, Some(vs));
                            } else if let Some(vs) =
                                v.get("version").and_then(serde_json::Value::as_str)
                            {
                                insert_pkg(namespace, name, Some(vs));
                            }
                        }
                    } else if let Some(vs) = pkg_val.as_str() {
                        insert_pkg(namespace, name, Some(vs));
                    } else if let Some(ver) =
                        pkg_val.get("version").and_then(serde_json::Value::as_str)
                    {
                        insert_pkg(namespace, name, Some(ver));
                    } else if let Some(vers) = pkg_val
                        .get("versions")
                        .and_then(serde_json::Value::as_array)
                    {
                        for v in vers {
                            if let Some(vs) = v.as_str() {
                                insert_pkg(namespace, name, Some(vs));
                            }
                        }
                    } else {
                        insert_pkg(namespace, name, None);
                    }
                }
            }
        }
    } else if let Some(arr) = val.as_array() {
        for item in arr {
            let Some(pkg_obj) = item.as_object() else {
                continue;
            };
            let Some(name) = pkg_obj.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let namespace = pkg_obj
                .get("namespace")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("preview");
            if let Some(ver) = pkg_obj.get("version").and_then(serde_json::Value::as_str) {
                insert_pkg(namespace, name, Some(ver));
            } else if let Some(vers) = pkg_obj
                .get("versions")
                .and_then(serde_json::Value::as_array)
            {
                for v in vers {
                    if let Some(vs) = v.as_str() {
                        insert_pkg(namespace, name, Some(vs));
                    }
                }
            } else {
                insert_pkg(namespace, name, None);
            }
        }
    }

    grouped
        .into_iter()
        .map(|((ns, name), vers)| (ns, name, vers.into_iter().collect()))
        .collect()
}

/// Returns `true` when `path` has a compiled binary / executable / installer extension that should
/// never be decoded as plain UTF-8 source text.
#[must_use]
pub fn is_binary_file_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "dll"
            | "pdb"
            | "dat"
            | "bin"
            | "msi"
            | "so"
            | "dylib"
            | "o"
            | "obj"
            | "lib"
            | "a"
            | "pyc"
            | "pyo"
            | "class"
            | "com"
            | "scr"
            | "sys"
            | "cab"
            | "lnk"
            | "zip"
            | "7z"
            | "tar"
            | "gz"
            | "xz"
            | "zst"
    )
}

/// Returns `true` when an Explorer entry should be hidden by default (VCS/build/OS junk, Windows
/// uninstaller artifacts, and, when `hide_binaries` is enabled, compiled executables/libraries).
#[must_use]
pub fn is_hidden_explorer_entry(name: &str, is_dir: bool, hide_binaries: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_dir {
        return matches!(
            lower.as_str(),
            ".git"
                | "target"
                | "node_modules"
                | ".ecclesia"
                | "__pycache__"
                | ".venv"
                | ".idea"
                | ".vs"
        );
    }

    // Always hide OS metadata & installer artifacts.
    if matches!(
        lower.as_str(),
        "desktop.ini" | "thumbs.db" | ".ds_store" | "ntuser.dat" | "ecclesia.ico"
    ) || (lower.starts_with("unins") && (lower.ends_with(".exe") || lower.ends_with(".dat")))
        || lower.ends_with(".lnk")
    {
        return true;
    }

    if !hide_binaries {
        return false;
    }

    let Some(ext) = Path::new(&lower).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext,
        "exe"
            | "dll"
            | "pdb"
            | "dat"
            | "bin"
            | "msi"
            | "so"
            | "dylib"
            | "o"
            | "obj"
            | "lib"
            | "a"
            | "pyc"
            | "pyo"
            | "class"
            | "com"
            | "scr"
            | "sys"
            | "cab"
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_ws(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_shell_services_{tag}_{}_{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp workspace");
        dir
    }

    #[test]
    fn initializes_wave1_stores_and_resolves_pinned_lock_and_active_entries() {
        let ws = temp_ws("lock_and_init");
        fs::write(
            ws.join("tinymist.lock"),
            r#"
[[document]]
id = "thesis"
main = "main.typ"
root = "."
files = ["chapters/ch1.typ"]
"#,
        )
        .unwrap();

        let mut svc = ShellServices::initialize(ws.clone(), true);
        assert!(svc.tinymist_lock.is_some());

        // Lock database resolves chapter to main.typ.
        let resolved_ch1 = svc
            .resolve_typst_entry_for_file(Some(&ws.join("chapters").join("ch1.typ")))
            .expect("resolve ch1");
        assert_eq!(resolved_ch1, ws.join("main.typ"));

        // Unlisted file falls back to active_file.
        let standalone = ws.join("notes.typ");
        assert_eq!(
            svc.resolve_typst_entry_for_file(Some(&standalone)),
            Some(standalone)
        );

        // Pinned main takes precedence over tinymist.lock and active_file.
        let pinned = ws.join("override.typ");
        svc.pinned_main = Some(pinned.clone());
        assert_eq!(
            svc.resolve_typst_entry_for_file(Some(&ws.join("chapters").join("ch1.typ"))),
            Some(pinned)
        );

        // Removing tinymist.lock and calling reload clears it cleanly.
        fs::remove_file(ws.join("tinymist.lock")).unwrap();
        svc.reload_tinymist_lock();
        assert!(svc.tinymist_lock.is_none());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn collects_workspace_bib_entries_and_discovers_project_fonts() {
        let ws = temp_ws("bib_and_fonts");
        fs::create_dir_all(ws.join("refs")).unwrap();
        fs::create_dir_all(ws.join("assets").join("fonts")).unwrap();
        fs::write(
            ws.join("refs.bib"),
            "@book{knuth1984,\n  title = {The TeXbook},\n  author = {Donald E. Knuth},\n  year = {1984},\n}\n",
        )
        .unwrap();
        fs::write(
            ws.join("refs").join("extra.yaml"),
            "typst2022:\n  type: article\n  title: \"Composable Typesetting\"\n  author:\n    - \"Laurenz\"\n  date: 2022\n",
        )
        .unwrap();
        fs::write(
            ws.join("assets").join("fonts").join("CustomSerif.otf"),
            b"OTTO",
        )
        .unwrap();
        fs::write(ws.join("Body.ttf"), b"\0\x01\0\0").unwrap();

        let svc = ShellServices::initialize(ws.clone(), true);
        let bibs = svc.collect_workspace_bib_entries();
        assert_eq!(bibs.len(), 2);
        assert!(bibs.iter().any(|b| b.key == "knuth1984"));
        assert!(bibs.iter().any(|b| b.key == "typst2022"));

        let project_fonts = discover_project_fonts(&ws);
        assert_eq!(
            project_fonts,
            vec![
                "Body.ttf".to_owned(),
                "assets/fonts/CustomSerif.otf".to_owned()
            ]
        );

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn persists_review_comments_snapshots_and_reloads_on_workspace_switch() {
        let ws1 = temp_ws("review_ws1");
        let ws2 = temp_ws("review_ws2");

        let mut svc = ShellServices::initialize(ws1.clone(), true);
        svc.add_review_comment("paper.typ", 2, 0, 2, 12, "Intro text", "Tighten wording");
        svc.record_document_snapshot("paper.typ", "Draft 1", "= Title\nHello\n");
        assert_eq!(svc.review_comments.comments_for_file("paper.typ").len(), 1);
        assert_eq!(
            svc.snapshot_history.snapshots_for_file("paper.typ").len(),
            1
        );

        // Switching to ws2 loads empty stores for ws2.
        let _ = svc.open_workspace_folder(ws2.clone());
        assert!(svc.review_comments.all_comments().is_empty());
        assert!(
            svc.snapshot_history
                .snapshots_for_file("paper.typ")
                .is_empty()
        );

        // Switching back to ws1 restores persisted comments & snapshots.
        let _ = svc.open_workspace_folder(ws1.clone());
        assert_eq!(svc.review_comments.comments_for_file("paper.typ").len(), 1);
        assert_eq!(
            svc.snapshot_history.snapshots_for_file("paper.typ").len(),
            1
        );

        let _ = fs::remove_dir_all(&ws1);
        let _ = fs::remove_dir_all(&ws2);
    }

    #[test]
    fn parses_tinymist_package_resource_shapes_and_offline_hover_fallback() {
        let payload = serde_json::json!({
            "preview": [
                { "name": "cetz", "version": "0.3.2" },
                { "name": "cetz", "version": "0.3.1" },
                { "name": "touying", "versions": ["0.6.1"] }
            ],
            "local": {
                "my-thesis": ["1.0.0"]
            }
        });
        let pkgs = parse_lsp_packages_resource(&payload);
        assert_eq!(
            pkgs,
            vec![
                (
                    "local".to_owned(),
                    "my-thesis".to_owned(),
                    vec!["1.0.0".to_owned()]
                ),
                (
                    "preview".to_owned(),
                    "cetz".to_owned(),
                    vec!["0.3.1".to_owned(), "0.3.2".to_owned()]
                ),
                (
                    "preview".to_owned(),
                    "touying".to_owned(),
                    vec!["0.6.1".to_owned()]
                ),
            ]
        );

        let hover = extract_typst_hover_fallback("#figure(image(\"a.png\"))", 0, 3)
            .expect("offline fallback doc for #figure");
        assert!(hover.contents.contains("figure"));
    }

    #[test]
    fn offline_lsp_rename_references_and_signature_help_work_without_tinymist() {
        let src = "#let total = 10\n#let next = total + 5\n#text(fill: red, \"hi\")\n";
        let uri = "file:///paper.typ";

        let refs = ShellServices::query_lsp_references(None, uri, src, 0, 6);
        assert_eq!(refs.len(), 2, "expected 2 occurrences of `total`");
        assert_eq!(refs[0].start_line, 0);
        assert_eq!(refs[1].start_line, 1);

        let renames = ShellServices::query_lsp_rename(None, uri, src, 0, 6, "grand_total");
        assert_eq!(renames.len(), 1);
        let updated = ecclesia_typst::apply_lsp_text_edits(src, &renames[0].1);
        assert!(updated.contains("#let grand_total = 10"));
        assert!(updated.contains("grand_total + 5"));

        // Cursor after comma in `#text(fill: red, ` -> signature help for `text`.
        let sig_col = "#text(fill: red, ".encode_utf16().count() as u32;
        let sig = ShellServices::query_lsp_signature_help(None, uri, src, 2, sig_col)
            .expect("expected offline signature help inside #text(...)");
        assert!(!sig.signatures.is_empty());
        assert!(sig.signatures[0].label.contains("text"));
    }

    #[test]
    fn explorer_hides_executables_installers_and_os_junk_and_scratch_home_persists() {
        assert!(is_hidden_explorer_entry("ecclesia-editor.exe", false, true));
        assert!(is_hidden_explorer_entry("unins000.exe", false, true));
        assert!(is_hidden_explorer_entry("unins000.dat", false, false));
        assert!(is_hidden_explorer_entry("Thumbs.db", false, false));
        assert!(is_hidden_explorer_entry("target", true, true));
        assert!(!is_hidden_explorer_entry(
            "ecclesia-editor.exe",
            false,
            false
        ));
        assert!(!is_hidden_explorer_entry("paper.typ", false, true));
        assert!(!is_hidden_explorer_entry("main.rs", false, true));
        assert!(is_binary_file_path(Path::new("app.exe")));
        assert!(!is_binary_file_path(Path::new("notes.md")));

        let ws = temp_ws("scratch_home_dir");
        let custom_scratch = ws.join("my_scratch_home");
        let mut svc = ShellServices::initialize(ws.clone(), true);
        let applied = svc
            .set_scratch_home_dir(custom_scratch.clone())
            .expect("set custom scratch home");
        assert!(applied.exists());
        assert!(svc.scratch_home_dir.ends_with("my_scratch_home"));
        assert!(!svc.query_notes("").is_empty());

        svc.save_app_icon_style(AppIconStyle::Icon10);
        svc.save_rail_icon_pack(RailIconPack::SculptedGlyphs);
        svc.save_prevent_screen_capture(true);
        let reloaded = UserSettings::load(&ws);
        assert_eq!(reloaded.parsed_app_icon_style(), AppIconStyle::Icon10);
        assert_eq!(
            reloaded.parsed_rail_icon_pack(),
            RailIconPack::SculptedGlyphs
        );
        assert!(reloaded.prevent_screen_capture);
        svc.save_prevent_screen_capture(false);
        assert!(!UserSettings::load(&ws).prevent_screen_capture);
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn hibernate_inactive_workspace_resources_drops_all_non_active_sessions_to_zero() {
        let ws = temp_ws("strict_ws_hibernation_svc");
        let mut svc = ShellServices::initialize(ws.clone(), true);

        // Allocate native in-process Typst sessions across two workspaces (tabs 101/102 in WS 1,
        // tab 201 in WS 2).
        let _ = svc.in_process_typst_for_tab(101);
        let _ = svc.in_process_typst_for_tab(102);
        let _ = svc.in_process_typst_for_tab(201);
        assert_eq!(svc.in_process_typst.len(), 3);

        // Switching to WS 1 (tabs 101, 102) drops WS 2's session (201) completely.
        let ws1_tabs: HashSet<u64> = [101, 102].into_iter().collect();
        let report1 = svc.hibernate_inactive_workspace_resources(&ws1_tabs, false);
        assert_eq!(report1.dropped_in_process_typst, 1);
        assert!(svc.inactive_workspace_activity(&ws1_tabs).is_zero());
        assert!(svc.get_in_process_typst_for_tab(101).is_some());
        assert!(svc.get_in_process_typst_for_tab(102).is_some());
        assert!(svc.get_in_process_typst_for_tab(201).is_none());

        // Switching to an empty WS 3 drops ALL remaining compiler sessions to 0.
        let ws3_tabs: HashSet<u64> = HashSet::new();
        let report2 = svc.hibernate_inactive_workspace_resources(&ws3_tabs, false);
        assert_eq!(report2.dropped_in_process_typst, 2);
        assert!(svc.inactive_workspace_activity(&ws3_tabs).is_zero());
        assert!(svc.in_process_typst.is_empty());

        let _ = fs::remove_dir_all(&ws);
    }
}
