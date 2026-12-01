//! Live runtime backend service registry wiring all 18 Ecclesia engine crates into the NSH shell.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ecclesia_dap::BreakpointStore;
use ecclesia_ext::{AiSlotConfig, AiSlotGate, EnterpriseAiPolicy};
use ecclesia_forge::{ForgeInstance, ForgeKind, IdentityProfile, parse_git_remote_url};
use ecclesia_git::{CommitNode, ConventionalCommit, compute_graph_lanes, compute_gutter_hunks};
use ecclesia_lsp::{FormatterPipeline, MultiServerHub, ToolchainRegistry};
use ecclesia_modal::{ModalEngine, WhichKeyTree};
use ecclesia_net::{NetGate, NetworkMode};
use ecclesia_notes::{NewNoteParams, NoteScope, NotesStore};
use ecclesia_remote::{RemoteTarget, SshTarget, check_remote_allowed};
use ecclesia_search::{BookmarkSet, MacroRecorder, SpellChecker, StyleTokenManager};
use ecclesia_security::{
    EnterprisePolicy, TrustAuditReport, TrustDecision, WorkspaceTrustStore, scan_workspace_risks,
};
use ecclesia_terminal::{ShellProfile, TerminalBuffer, detect_available_profiles};
use ecclesia_typst::{
    DetectedTool, ExportFormat, LspCompletionItem, LspHoverInfo, PdfStandard,
    SubprocessTypstBackend, TinymistConfig, TinymistLspClient, TinymistSyncSession,
    TypstCompilerBackend as _, TypstWatchSession, detect_tinymist_binary, detect_typst_binary,
    list_available_typst_fonts,
};
use nsh_core::prelude::*;

use crate::settings::UserSettings;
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

/// A single row in the expandable VS Code / Zed-style Explorer workspace folder tree.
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

/// Complete collection of live backend engines owned by an Ecclesia Editor window.
pub struct ShellServices {
    /// Centralized network policy & activity log (`ecclesia-net`).
    pub net_gate: NetGate,
    /// Persistent SQLite WAL + FTS5 + Zstd + CRC32C Buffer Notes store (`ecclesia-notes`).
    pub notes_store: Option<NotesStore>,
    /// Native Vim/LazyVim 11-state modal engine (`ecclesia-modal`, defaults to VS Code).
    pub modal: ModalEngine,
    /// LazyVim `which-key` leader hint tree (`ecclesia-modal`).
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
    /// `:Mason` 36-toolchain registry (`ecclesia-lsp`).
    pub toolchains: ToolchainRegistry,
    /// `conform.nvim`-style formatter pipeline (`ecclesia-lsp`).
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
    /// Active Typst document URI opened inside [`Self::tinymist_lsp`].
    pub typst_doc_uri: String,
    /// Monotonic LSP `didChange` version for the active Typst document.
    pub typst_doc_version: i32,
    /// Currently pinned main Typst entry file (`tinymist.pinMain`).
    pub pinned_main: Option<PathBuf>,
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
}

impl ShellServices {
    /// Initializes all backend engines cleanly with zero network traffic on startup.
    #[must_use]
    pub fn initialize(workspace_root: PathBuf, initial_offline: bool) -> Self {
        let mode = if initial_offline {
            NetworkMode::Offline
        } else {
            NetworkMode::Online
        };
        let net_gate = NetGate::new(mode);

        // Persistent Buffer Notes store under `.ecclesia/notes` or temp fallback.
        let notes_dir = workspace_root.join(".ecclesia").join("notes");
        let notes_store = NotesStore::open_in_dir(&notes_dir)
            .or_else(|_| {
                let fallback = std::env::temp_dir().join("ecclesia_editor_notes_runtime");
                NotesStore::open_in_dir(&fallback)
            })
            .ok();

        let modal = ModalEngine::new();

        let mut terminal = TerminalBuffer::new(16, 88);
        terminal.feed_bytes(
            b"\x1b[32mecclesia\x1b[0m \x1b[36m~/workspace\x1b[0m $ cargo check --workspace\r\n\x1b[1;32m    Finished\x1b[0m dev profile [unoptimized] in 0.42s\r\n",
        );

        let shell_profiles = detect_available_profiles();

        let mut trust_store = WorkspaceTrustStore::new();
        trust_store.set_decision(&workspace_root, None, TrustDecision::Trusted, 1_730_000_000);
        let trust_audit = scan_workspace_risks(&workspace_root);

        let identities = vec![
            IdentityProfile {
                profile_id: "personal-github".to_owned(),
                forge_account_id: "ecclesia-author".to_owned(),
                forge_host: "github.com".to_owned(),
                git_user_name: "Ecclesia Author".to_owned(),
                git_user_email: "author@ecclesia.dev".to_owned(),
                signing_key: None,
                ssh_identity_file: None,
            },
            IdentityProfile {
                profile_id: "academic-gitlab".to_owned(),
                forge_account_id: "ecclesia-research".to_owned(),
                forge_host: "gitlab.com".to_owned(),
                git_user_name: "Ecclesia Research".to_owned(),
                git_user_email: "research@university.edu".to_owned(),
                signing_key: None,
                ssh_identity_file: None,
            },
        ];

        let mut remote_targets = Vec::new();
        if let Ok(ssh) = SshTarget::parse("ssh://dev@127.0.0.1:2222/srv/ecclesia") {
            remote_targets.push(ssh.into_remote_target());
        }
        remote_targets.push(RemoteTarget::Wsl {
            distro: "Ubuntu-24.04".to_owned(),
            path: "/home/dev/ecclesia".to_owned(),
        });

        let ai_slot = AiSlotGate::new(
            AiSlotConfig::Disabled,
            net_gate.clone(),
            EnterpriseAiPolicy::default(),
        );

        let user_settings = UserSettings::load(&workspace_root);
        let spell_checker = SpellChecker::load_for_workspace(&workspace_root);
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
            which_key: WhichKeyTree::lazyvim_default(),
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
            typst_doc_uri,
            typst_doc_version: 0,
            pinned_main: None,
            trust_store,
            trust_audit,
            policy: EnterprisePolicy::default(),
            ai_slot,
            identities,
            remote_targets,
            workspace_root,
        };

        // Ensure at least one starter persistent Buffer Note exists so users immediately see
        // Notepad++-style indestructible notes in action.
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
                    "# Scratch Note 1\n\nPersistent Notepad++-style buffer note backed by SQLite WAL + FTS5 + CRC32C journal.\nNever lost on crash or restart — zero nagging save dialogs.\n",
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

    /// Returns a flattened expandable folder tree rooted at `workspace_root` (dirs first,
    /// alphabetical, up to depth 8 / 250 rows) suitable for VS Code / Zed-style Explorer rendering.
    #[must_use]
    pub fn list_workspace_tree(&self, expanded: &HashSet<PathBuf>) -> Vec<FolderTreeRow> {
        const MAX_DEPTH: usize = 8;
        const MAX_ROWS: usize = 250;

        fn walk(
            dir: &Path,
            depth: usize,
            expanded: &HashSet<PathBuf>,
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
                    if name == ".git"
                        || name == "target"
                        || name == "node_modules"
                        || name == ".ecclesia"
                    {
                        return None;
                    }
                    let path = e.path();
                    let is_dir = path.is_dir();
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
                    walk(&path, depth + 1, expanded, out);
                }
            }
        }

        let mut rows = Vec::new();
        walk(&self.workspace_root, 0, expanded, &mut rows);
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
                        "Parsed ({}) — {} lint hint(s)",
                        parsed.kind.as_str(),
                        warnings.len()
                    )
                }
            }
            None => "Expected Conventional Commit format: type(scope): subject".to_owned(),
        }
    }

    /// Computes a sample commit graph metro lane count using `ecclesia-git`.
    #[must_use]
    pub fn sample_graph_lane_summary(&self) -> String {
        let nodes = vec![
            CommitNode {
                hash: "c4a91f0".to_owned(),
                parents: vec!["b21e8a1".to_owned(), "a09f3c2".to_owned()],
            },
            CommitNode {
                hash: "b21e8a1".to_owned(),
                parents: vec!["9001ab4".to_owned()],
            },
            CommitNode {
                hash: "a09f3c2".to_owned(),
                parents: vec!["9001ab4".to_owned()],
            },
            CommitNode {
                hash: "9001ab4".to_owned(),
                parents: Vec::new(),
            },
        ];
        let rows = compute_graph_lanes(&nodes);
        let lanes = rows.iter().map(|r| r.column + 1).max().unwrap_or(1);
        format!("{} commits · {lanes} active lanes", rows.len())
    }

    /// Parses and summarizes multi-forge connectivity under `NetGate`.
    #[must_use]
    pub fn forge_status_lines(&self) -> Vec<(String, String)> {
        let samples = [
            "git@github.com:ecclesia/editor.git",
            "https://gitlab.corp.example/research/papers/thesis.git",
            "ssh://git@codeberg.org:2222/team/notes.git",
            "https://bitbucket.org/org/core.git",
        ];
        samples
            .iter()
            .filter_map(|url| {
                let spec = parse_git_remote_url(url, &[]).ok()?;
                let kind = ForgeKind::detect_from_host(&spec.host);
                let inst = ForgeInstance::from_remote(&spec, None);
                let gate_status = match inst.pull_requests_url(&spec, &self.net_gate) {
                    Ok(_) => "Ready",
                    Err(_) => "Blocked (Offline)",
                };
                Some((format!("{kind:?} · {}", spec.host), gate_status.to_owned()))
            })
            .collect()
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
        let _ = self.user_settings.save(&self.workspace_root);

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

    /// Persists the user's Typst preview dark-mode toggle into `.ecclesia/settings.json`.
    pub fn save_typst_preview_dark_mode(&mut self, dark: bool) {
        self.user_settings.typst_preview_dark_mode = dark;
        let _ = self.user_settings.save(&self.workspace_root);
    }

    /// Persists the user's selected UI theme family and dark/light appearance.
    pub fn save_theme_preference(&mut self, family_id: &str, dark_mode: bool) {
        self.user_settings.theme_family_id = family_id.to_owned();
        self.user_settings.dark_mode = dark_mode;
        let _ = self.user_settings.save(&self.workspace_root);
    }

    /// Clamps and persists the user's Typst icon & math symbol size into `.ecclesia/settings.json`.
    pub fn save_typst_icon_size(&mut self, size_px: u16) -> u16 {
        let clamped = size_px.clamp(
            crate::settings::TYPST_ICON_SIZE_MIN,
            crate::settings::TYPST_ICON_SIZE_MAX,
        );
        self.user_settings.typst_icon_size_px = clamped;
        let _ = self.user_settings.save(&self.workspace_root);
        clamped
    }

    /// Persists editor view & writing preferences (`word_wrap`, `spell_check_enabled`,
    /// `show_whitespaces`, `show_line_numbers`) into `.ecclesia/settings.json`.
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
        let _ = self.user_settings.save(&self.workspace_root);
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

    /// Lazily probes `typst` and `tinymist` and starts the background `tinymist lsp` server once,
    /// keeping non-Typst sessions at minimal RAM.
    pub fn ensure_typst_toolchain(
        &mut self,
    ) -> (Option<DetectedTool>, Option<DetectedTool>, Option<u32>) {
        let _ = self.ensure_typst_binary_fast();
        if !self.typst_toolchain_probed {
            self.typst_toolchain_probed = true;
            self.detected_tinymist =
                detect_tinymist_binary(self.user_settings.configured_tinymist_path());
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
    /// of its compiler RAM — often 300+ MB on 147-page documents!) while preserving their rendered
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
        let Some(lsp) = self.tinymist_lsp.as_ref() else {
            return;
        };
        if !lsp.is_running() {
            return;
        }
        if self.typst_doc_version == 0 {
            self.typst_doc_version = 1;
            lsp.did_open(&self.typst_doc_uri, source);
        } else {
            self.typst_doc_version = self.typst_doc_version.saturating_add(1);
            lsp.did_change(&self.typst_doc_uri, self.typst_doc_version, source);
        }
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
        let _ = self.ensure_typst_toolchain();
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

        let exports_dir = self.workspace_root.join("exports");
        std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
        let stem = Path::new(tab_title)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("document");

        let tmp_input = self
            .workspace_root
            .join(".ecclesia")
            .join(format!("export_src_{}.typ", std::process::id()));
        if let Some(parent) = tmp_input.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&tmp_input, source).map_err(|e| e.to_string())?;

        let (format, out_path) = match action {
            TypstExportAction::Pdf17 => (
                ExportFormat::Pdf(PdfStandard::Pdf17),
                exports_dir.join(format!("{stem}.pdf")),
            ),
            TypstExportAction::PdfA2b => (
                ExportFormat::Pdf(PdfStandard::PdfA2b),
                exports_dir.join(format!("{stem}-a2b.pdf")),
            ),
            TypstExportAction::PdfA3b => (
                ExportFormat::Pdf(PdfStandard::PdfA3b),
                exports_dir.join(format!("{stem}-a3b.pdf")),
            ),
            TypstExportAction::PdfUa1 => (
                ExportFormat::Pdf(PdfStandard::PdfUa1),
                exports_dir.join(format!("{stem}-ua1.pdf")),
            ),
            TypstExportAction::Png => (
                ExportFormat::Png {
                    ppi: self.user_settings.typst_preview_ppi,
                    merged: false,
                },
                exports_dir.join(format!("{stem}-{{p}}.png")),
            ),
            TypstExportAction::Svg => (
                ExportFormat::Svg { merged: false },
                exports_dir.join(format!("{stem}-{{p}}.svg")),
            ),
            TypstExportAction::Html => {
                (ExportFormat::Html, exports_dir.join(format!("{stem}.html")))
            }
            TypstExportAction::Markdown => (
                ExportFormat::Markdown,
                exports_dir.join(format!("{stem}.md")),
            ),
            TypstExportAction::Text => (
                ExportFormat::PlainText,
                exports_dir.join(format!("{stem}.txt")),
            ),
        };

        let backend = SubprocessTypstBackend::new(self.net_gate.clone())
            .with_typst_binary(typst_bin)
            .with_tinymist_binary(tinymist_bin);
        let result = backend.compile_document(&tmp_input, &self.tinymist, &format, &out_path);
        let _ = std::fs::remove_file(&tmp_input);

        result.map(|_| out_path).map_err(|e| e.to_string())
    }

    /// Formats a path relative to `workspace_root` when possible.
    #[must_use]
    pub fn relative_display_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.workspace_root)
            .map_or_else(|_| path.display().to_string(), |p| p.display().to_string())
    }
}
