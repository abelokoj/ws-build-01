//! Workspace Tasks Runner & Cursor Runnables (`tasks.json` + auto-detected tasks).
//!
//! Discovers runnable commands across workspace `tasks.json` configuration files
//! (`.ecclesia/tasks.json` and standard editor task files), `Cargo.toml`, `package.json`,
//! `Makefile`, `pyproject.toml`, active `.typ` documents, and context-aware cursor runnables
//! (Rust `#[test]`/`#[tokio::test]`, Python `pytest` / script execution, and Typst compilation),
//! expanding braced `${...}` and bare environment template variables before rendering them in an
//! interactive NSH modal ([`tasks_modal_view`]).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use ecclesia_ui::controls::{bar_tooltip, close_action_button, keycap, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::cursor_motion::{MotionMode, modal_enter_motion};

/// Maximum number of `Makefile` targets surfaced during automatic workspace discovery.
const MAX_MAKEFILE_TARGETS: usize = 8;

/// Discovery origin of a [`WorkspaceTask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskSource {
    /// Explicitly configured in workspace `tasks.json` (e.g. `.ecclesia/tasks.json`).
    TasksJson,
    /// Auto-detected from a Rust `Cargo.toml` manifest.
    Cargo,
    /// Auto-detected from `package.json` npm scripts.
    Npm,
    /// Auto-detected from `pyproject.toml` or Python tooling.
    Python,
    /// Auto-detected for an active Typst (`.typ`) document.
    Typst,
    /// Auto-detected from a `Makefile` target.
    Make,
    /// Context-aware runnable inferred directly from the active editor cursor position.
    CursorRunnable,
}

impl TaskSource {
    /// Short pill label rendered beside each task row in [`tasks_modal_view`].
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::TasksJson => "tasks.json",
            Self::Cargo => "Cargo",
            Self::Npm => "NPM",
            Self::Python => "Python",
            Self::Typst => "Typst",
            Self::Make => "Make",
            Self::CursorRunnable => "Cursor",
        }
    }

    fn semantic_color(self) -> AdaptiveColor {
        let t = theme();
        match self {
            Self::CursorRunnable => t.primary,
            Self::TasksJson => t.color("info").unwrap_or(t.primary),
            Self::Cargo => t.color("warning").unwrap_or(t.primary),
            Self::Npm => t.destructive,
            Self::Python => t.color("success").unwrap_or(t.secondary_foreground),
            Self::Typst => t.primary,
            Self::Make => t.muted_foreground,
        }
    }

    fn badge_bg(self) -> AdaptiveColor {
        self.semantic_color().opacity(0.15)
    }
}

/// A single executable workspace or cursor-contextual task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTask {
    /// Stable unique identifier used as the NSH list reconciliation key.
    pub id: String,
    /// Human-readable task title shown in the modal list.
    pub label: String,
    /// Fully expanded shell command string ready for execution.
    pub command: String,
    /// Optional working directory in which to execute [`Self::command`].
    pub cwd: Option<PathBuf>,
    /// Origin category of this task.
    pub source: TaskSource,
    /// Short secondary detail (config file, underlying script, or cursor location).
    pub detail: String,
}

/// Reactive view-model state backing [`tasks_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TasksModalState {
    /// Whether the tasks runner modal is currently visible.
    pub open: bool,
    /// Active live search query filtering [`Self::tasks`].
    pub query: String,
    /// Discovered tasks available to run in the current workspace.
    pub tasks: Vec<WorkspaceTask>,
    /// Highlighted row index within the filtered task list.
    pub selected_idx: usize,
    /// Label of the most recently launched task, if any.
    pub last_run_label: Option<String>,
}

impl TasksModalState {
    /// Returns all tasks matching [`Self::query`] (case-insensitive across label, command,
    /// detail, and source badge).
    #[must_use]
    pub fn filtered_tasks(&self) -> Vec<WorkspaceTask> {
        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.tasks.clone();
        }
        self.tasks
            .iter()
            .filter(|task| {
                task.label.to_ascii_lowercase().contains(&q)
                    || task.command.to_ascii_lowercase().contains(&q)
                    || task.detail.to_ascii_lowercase().contains(&q)
                    || task.source.badge().to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    /// Returns the currently highlighted filtered task, if any match exists.
    #[must_use]
    pub fn selected_task(&self) -> Option<WorkspaceTask> {
        let filtered = self.filtered_tasks();
        if filtered.is_empty() {
            return None;
        }
        let idx = self.selected_idx.min(filtered.len() - 1);
        filtered.into_iter().nth(idx)
    }
}

/// User-triggered actions emitted by [`tasks_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TasksModalAction {
    /// Update the live filter query string.
    SetQuery(String),
    /// Launch the given task in the integrated terminal.
    RunTask(WorkspaceTask),
    /// Re-scan the workspace and cursor context for tasks.
    RefreshTasks,
    /// Dismiss the tasks modal (`Esc` or backdrop click).
    Close,
}

/// Expands task template variables inside `template`.
///
/// Supported placeholders:
/// - `${workspaceFolder}` / `$WORKTREE_ROOT`
/// - `${file}` / `$FILE`
/// - `${fileBasename}`
/// - `${fileBasenameNoExtension}` / `${fileStem}`
/// - `${fileDirname}`
/// - `${lineNumber}` / `$ROW`
#[must_use]
pub fn expand_task_variables(
    template: &str,
    workspace_root: &Path,
    active_file: Option<&Path>,
    cursor_line_1based: u32,
) -> String {
    let ws_root = workspace_root.to_string_lossy();
    let file_full = active_file
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file_base = active_file
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file_stem = active_file
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file_dir = active_file
        .and_then(Path::parent)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let line_str = cursor_line_1based.to_string();

    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            // Braced `${...}` placeholders.
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'{'
                && let Some(rel_close) = template[i + 2..].find('}')
            {
                let key = &template[i + 2..i + 2 + rel_close];
                let replacement = match key {
                    "workspaceFolder" | "ECCLESIA_WORKTREE_ROOT" | "ZED_WORKTREE_ROOT" => {
                        Some(ws_root.as_ref())
                    }
                    "file" | "ECCLESIA_FILE" | "ZED_FILE" => Some(file_full.as_str()),
                    "fileBasename" => Some(file_base.as_str()),
                    "fileBasenameNoExtension" | "fileStem" => Some(file_stem.as_str()),
                    "fileDirname" => Some(file_dir.as_str()),
                    "lineNumber" | "ECCLESIA_ROW" | "ZED_ROW" => Some(line_str.as_str()),
                    _ => None,
                };
                if let Some(val) = replacement {
                    out.push_str(val);
                    i += 2 + rel_close + 1;
                    continue;
                }
            }

            // Bare environment variable placeholders.
            let rest = &template[i..];
            if let Some((token_len, val)) = match_env_var(rest, &ws_root, &file_full, &line_str) {
                out.push_str(val);
                i += token_len;
                continue;
            }
        }

        if let Some(ch) = template[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

/// Parses tasks from a `tasks.json` file (either a JSONC object with `"tasks": [...]`
/// or a JSON array `[...]`).
///
/// Safely strips `//` line comments, `/* ... */` block comments, and trailing commas outside
/// string literals before parsing with `serde_json`, and expands task template variables.
#[must_use]
pub fn parse_tasks_json(
    raw_json: &str,
    workspace_root: &Path,
    active_file: Option<&Path>,
    cursor_line_1based: u32,
) -> Vec<WorkspaceTask> {
    let cleaned = strip_jsonc(raw_json);
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&cleaned) else {
        return Vec::new();
    };

    let entries: Option<&Vec<serde_json::Value>> = match &value {
        serde_json::Value::Array(arr) => Some(arr),
        serde_json::Value::Object(obj) => obj.get("tasks").and_then(serde_json::Value::as_array),
        _ => None,
    };

    let Some(entries) = entries else {
        return Vec::new();
    };

    let mut tasks = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        let Some(obj) = entry.as_object() else {
            continue;
        };

        let raw_command = obj
            .get("command")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw_command.is_empty() {
            continue;
        }

        let expanded_cmd =
            expand_task_variables(raw_command, workspace_root, active_file, cursor_line_1based);
        let mut full_command = expanded_cmd;

        if let Some(args) = obj.get("args").and_then(serde_json::Value::as_array) {
            for arg in args {
                let raw_arg = arg.as_str().or_else(|| {
                    arg.as_object()
                        .and_then(|o| o.get("value"))
                        .and_then(serde_json::Value::as_str)
                });
                let Some(raw_arg) = raw_arg else {
                    continue;
                };
                let expanded_arg =
                    expand_task_variables(raw_arg, workspace_root, active_file, cursor_line_1based);
                if expanded_arg.is_empty() {
                    continue;
                }
                full_command.push(' ');
                if needs_shell_quoting(&expanded_arg) {
                    full_command.push('"');
                    full_command.push_str(&expanded_arg);
                    full_command.push('"');
                } else {
                    full_command.push_str(&expanded_arg);
                }
            }
        }

        let raw_label = obj
            .get("label")
            .or_else(|| obj.get("name"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(raw_command);
        let label =
            expand_task_variables(raw_label, workspace_root, active_file, cursor_line_1based);

        let raw_cwd = obj
            .get("cwd")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                obj.get("options")
                    .and_then(serde_json::Value::as_object)
                    .and_then(|o| o.get("cwd"))
                    .and_then(serde_json::Value::as_str)
            });
        let cwd = match raw_cwd {
            Some(c) if !c.trim().is_empty() => {
                let expanded = expand_task_variables(
                    c.trim(),
                    workspace_root,
                    active_file,
                    cursor_line_1based,
                );
                let p = PathBuf::from(expanded);
                if p.is_absolute() {
                    Some(p)
                } else {
                    Some(workspace_root.join(p))
                }
            }
            _ => Some(workspace_root.to_path_buf()),
        };

        let detail = obj
            .get("detail")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || "tasks.json".to_owned(),
                |d| expand_task_variables(d, workspace_root, active_file, cursor_line_1based),
            );

        tasks.push(WorkspaceTask {
            id: format!("tasks-json:{idx}:{label}"),
            label,
            command: full_command,
            cwd,
            source: TaskSource::TasksJson,
            detail,
        });
    }

    tasks
}

/// Detects a context-aware runnable directly at or above `cursor_line_0` in `active_source`.
///
/// Supported languages:
/// - **Rust (`.rs`):** nearest `#[test]` / `#[tokio::test]` `fn <test_name>` at or above cursor
///   → `cargo test <test_name> -- --nocapture`.
/// - **Python (`.py`):** nearest `def test_<name>` at or above cursor → `pytest -k test_<name>`,
///   otherwise `python "<file>"`.
/// - **Typst (`.typ`):** active Typst document → `typst compile "<file>"`.
#[must_use]
pub fn detect_cursor_runnable(
    active_file: Option<&Path>,
    active_source: &str,
    cursor_line_0: u32,
) -> Option<WorkspaceTask> {
    let file = active_file?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;

    match ext.as_str() {
        "rs" => detect_rust_cursor_test(file, active_source, cursor_line_0),
        "py" => detect_python_cursor_runnable(file, active_source, cursor_line_0),
        "typ" => {
            let file_str = file.to_string_lossy();
            let display_name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| file_str.to_string());
            Some(WorkspaceTask {
                id: format!("cursor:typst:{file_str}"),
                label: format!("Compile {display_name}"),
                command: format!("typst compile \"{file_str}\""),
                cwd: file.parent().map(Path::to_path_buf),
                source: TaskSource::CursorRunnable,
                detail: "Active Typst document".to_owned(),
            })
        }
        _ => None,
    }
}

/// Discovers and deduplicates runnable workspace tasks in priority order:
///
/// 1. Context-aware cursor runnable ([`detect_cursor_runnable`], pinned first)
/// 2. Workspace `tasks.json` config files (`.ecclesia/tasks.json` and compatible dot-folders)
/// 3. `Cargo.toml` (`cargo check`, `cargo test`, `cargo build --release`)
/// 4. `package.json` `"scripts"` (`npm run <script>`)
/// 5. `Makefile` targets (up to the first 8 phony/named targets)
/// 6. `pyproject.toml` (`pytest`)
/// 7. Active `.typ` document (`typst compile`, `typst watch`)
///
/// Deduplicates cleanly by `(label, command)`.
#[must_use]
pub fn discover_workspace_tasks(
    workspace_root: &Path,
    active_file: Option<&Path>,
    active_source: &str,
    cursor_line_0: u32,
) -> Vec<WorkspaceTask> {
    let mut tasks = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let push_unique = |tasks: &mut Vec<WorkspaceTask>,
                       seen: &mut HashSet<(String, String)>,
                       task: WorkspaceTask| {
        if seen.insert((task.label.clone(), task.command.clone())) {
            tasks.push(task);
        }
    };

    // 1. Cursor runnable (pinned first)
    if let Some(mut runnable) = detect_cursor_runnable(active_file, active_source, cursor_line_0) {
        runnable.cwd = Some(workspace_root.to_path_buf());
        push_unique(&mut tasks, &mut seen, runnable);
    }

    // 2. Workspace config task files (native `.ecclesia/tasks.json` plus compatible dot-directories)
    let cursor_line_1based = cursor_line_0.saturating_add(1);
    for rel_path in [
        ".ecclesia/tasks.json",
        ".vscode/tasks.json",
        ".zed/tasks.json",
    ] {
        let full_path = workspace_root.join(rel_path);
        if let Ok(raw) = std::fs::read_to_string(&full_path) {
            for mut task in parse_tasks_json(&raw, workspace_root, active_file, cursor_line_1based)
            {
                if task.detail == "tasks.json" {
                    task.detail = rel_path.to_owned();
                }
                task.id = format!("{rel_path}:{}", task.id);
                push_unique(&mut tasks, &mut seen, task);
            }
        }
    }

    // 3. Cargo.toml
    if workspace_root.join("Cargo.toml").is_file() {
        for (id_suffix, label, command) in [
            ("check", "Cargo: Check", "cargo check"),
            ("test", "Cargo: Test", "cargo test"),
            (
                "build-release",
                "Cargo: Build (Release)",
                "cargo build --release",
            ),
        ] {
            push_unique(
                &mut tasks,
                &mut seen,
                WorkspaceTask {
                    id: format!("cargo:{id_suffix}"),
                    label: label.to_owned(),
                    command: command.to_owned(),
                    cwd: Some(workspace_root.to_path_buf()),
                    source: TaskSource::Cargo,
                    detail: "Cargo.toml".to_owned(),
                },
            );
        }
    }

    // 4. package.json scripts
    if let Ok(raw_pkg) = std::fs::read_to_string(workspace_root.join("package.json"))
        && let Ok(pkg_val) = serde_json::from_str::<serde_json::Value>(&raw_pkg)
        && let Some(scripts) = pkg_val
            .get("scripts")
            .and_then(serde_json::Value::as_object)
    {
        let ordered: BTreeMap<&str, &str> = scripts
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.as_str(), s)))
            .collect();
        for (script_name, script_body) in ordered {
            push_unique(
                &mut tasks,
                &mut seen,
                WorkspaceTask {
                    id: format!("npm:{script_name}"),
                    label: format!("npm: {script_name}"),
                    command: format!("npm run {script_name}"),
                    cwd: Some(workspace_root.to_path_buf()),
                    source: TaskSource::Npm,
                    detail: script_body.to_owned(),
                },
            );
        }
    }

    // 5. Makefile targets (first 8 phony/named targets)
    let makefile_raw = std::fs::read_to_string(workspace_root.join("Makefile"))
        .or_else(|_| std::fs::read_to_string(workspace_root.join("makefile")));
    if let Ok(raw_make) = makefile_raw {
        for target in extract_makefile_targets(&raw_make, MAX_MAKEFILE_TARGETS) {
            push_unique(
                &mut tasks,
                &mut seen,
                WorkspaceTask {
                    id: format!("make:{target}"),
                    label: format!("make: {target}"),
                    command: format!("make {target}"),
                    cwd: Some(workspace_root.to_path_buf()),
                    source: TaskSource::Make,
                    detail: "Makefile".to_owned(),
                },
            );
        }
    }

    // 6. pyproject.toml
    if workspace_root.join("pyproject.toml").is_file() {
        push_unique(
            &mut tasks,
            &mut seen,
            WorkspaceTask {
                id: "python:pytest".to_owned(),
                label: "Python: pytest".to_owned(),
                command: "pytest".to_owned(),
                cwd: Some(workspace_root.to_path_buf()),
                source: TaskSource::Python,
                detail: "pyproject.toml".to_owned(),
            },
        );
    }

    // 7. Active `.typ` file
    if let Some(file) = active_file
        && file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("typ"))
    {
        let file_str = file.to_string_lossy();
        let file_name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_str.to_string());
        push_unique(
            &mut tasks,
            &mut seen,
            WorkspaceTask {
                id: format!("typst:compile:{file_str}"),
                label: format!("Typst: Compile {file_name}"),
                command: format!("typst compile \"{file_str}\""),
                cwd: Some(workspace_root.to_path_buf()),
                source: TaskSource::Typst,
                detail: "Compile PDF".to_owned(),
            },
        );
        push_unique(
            &mut tasks,
            &mut seen,
            WorkspaceTask {
                id: format!("typst:watch:{file_str}"),
                label: format!("Typst: Watch {file_name}"),
                command: format!("typst watch \"{file_str}\""),
                cwd: Some(workspace_root.to_path_buf()),
                source: TaskSource::Typst,
                detail: "Continuous watch compile".to_owned(),
            },
        );
    }

    tasks
}

/// Renders the `760 × 520 px` Workspace Tasks & Runnables modal (`test_id = "tasks-modal"`).
///
/// Features a live filter input, Refresh & Close controls, keyboard navigation (`↑`/`↓`,
/// `Enter`, `Esc`), colored source pills (`Cursor`, `tasks.json`, `Cargo`, `NPM`, `Python`,
/// `Typst`, `Make`), monospace command previews, and a clickable **Run** button per task.
pub(crate) fn tasks_modal_view(
    state: Signal<TasksModalState>,
    on_action: impl Fn(TasksModalAction) + Copy + 'static,
) -> impl IntoElement {
    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    let single_opts = KeyOptions {
        repeat: false,
        ..nav_opts
    };

    on_key_with("escape", single_opts, move |_| {
        on_action(TasksModalAction::Close);
    });
    on_key_with("down", nav_opts, move |_| {
        state.update(|s| {
            let count = s.filtered_tasks().len();
            if count > 0 {
                s.selected_idx = (s.selected_idx + 1) % count;
            }
        });
    });
    on_key_with("up", nav_opts, move |_| {
        state.update(|s| {
            let count = s.filtered_tasks().len();
            if count > 0 {
                s.selected_idx = s
                    .selected_idx
                    .min(count - 1)
                    .checked_sub(1)
                    .unwrap_or(count - 1);
            }
        });
    });
    on_key_with(
        "enter",
        KeyOptions {
            over_focused: OverFocused::Never,
            ..single_opts
        },
        move |_| {
            if let Some(task) = state.with_untracked(TasksModalState::selected_task) {
                on_action(TasksModalAction::RunTask(task));
            }
        },
    );

    let modal_motion = modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.40))
        .items_center()
        .justify_center()
        .child(
            button()
                .accessibility_label("Dismiss Tasks Runner Modal")
                .on_press(move || on_action(TasksModalAction::Close))
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("tasks-modal")
                .w(px(760.0))
                .h(px(520.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                // 1. Header Strip
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Terminal, 15.0))
                        .child(
                            text("Workspace Tasks & Runnables")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            state.with(|s| {
                                let count = s.filtered_tasks().len();
                                match count {
                                    1 => "1 task".to_owned(),
                                    n => format!("{n} tasks"),
                                }
                            })
                        }))
                        .child(view().flex_1())
                        .child({
                            let refresh_hovered = signal(false);
                            button()
                                .accessibility_label("Refresh Workspace Tasks")
                                .tooltip(bar_tooltip("Re-scan workspace and cursor runnables"))
                                .on_mouse_enter(move |_: &MouseEvent| refresh_hovered.set(true))
                                .on_mouse_leave(move |_: &MouseEvent| refresh_hovered.set(false))
                                .on_press(move || on_action(TasksModalAction::RefreshTasks))
                                .cursor(Cursor::Pointer)
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(move || theme().radius * 0.75)
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().secondary)
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .child(icon_view(Icon::RefreshCw, 12.0))
                                .child(text("Refresh").text_xs().text_color(move || {
                                    if refresh_hovered.get() {
                                        theme().accent_foreground
                                    } else {
                                        theme().secondary_foreground
                                    }
                                }))
                        })
                        .child(close_action_button(
                            "Close",
                            "Close Tasks Runner (Esc)",
                            move || on_action(TasksModalAction::Close),
                        )),
                )
                // 2. Live Search Filter Input
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().background)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Search, 15.0))
                        .child(
                            input()
                                .label("Filter workspace tasks")
                                .value(move || state.with(|s| s.query.clone()))
                                .on_change(move |next: &str| {
                                    let owned = next.to_owned();
                                    state.update(|s| {
                                        s.query = owned.clone();
                                        s.selected_idx = 0;
                                    });
                                    on_action(TasksModalAction::SetQuery(owned));
                                })
                                .on_submit(move |_: &str| {
                                    if let Some(task) =
                                        state.with_untracked(TasksModalState::selected_task)
                                    {
                                        on_action(TasksModalAction::RunTask(task));
                                    }
                                })
                                .placeholder("Filter tasks by name, command, or source...")
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .auto_correct(false)
                                .auto_focus(true)
                                .flex_1()
                                .h(px(36.0))
                                .px(px(8.0))
                                .text_sm()
                                .text_color(move || theme().foreground),
                        ),
                )
                // 3. Scrollable Task Rows
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .p_2()
                            .gap_1()
                            .child(when(
                                move || state.with(|s| s.filtered_tasks().is_empty()),
                                move || {
                                    view().p_3().child(
                                        text(move || {
                                            state.with(|s| {
                                                if s.tasks.is_empty() {
                                                    "No workspace tasks detected. Add .ecclesia/tasks.json or open a Rust, Python, or Typst file.".to_owned()
                                                } else {
                                                    format!("No tasks match \"{}\".", s.query.trim())
                                                }
                                            })
                                        })
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    )
                                },
                            ))
                            .child(each(
                                move || {
                                    state.with(|s| {
                                        s.filtered_tasks()
                                            .into_iter()
                                            .enumerate()
                                            .collect::<Vec<(usize, WorkspaceTask)>>()
                                    })
                                },
                                |(idx, task)| {
                                    format!(
                                        "{idx}:{}:{}:{}:{}",
                                        task.id,
                                        task.source.badge(),
                                        task.label,
                                        task.command
                                    )
                                },
                                move |row_sig, _| {
                                    let (idx, task) = row_sig.get_untracked();
                                    let task_for_run = task.clone();
                                    let task_for_row = task.clone();
                                    let source = task.source;
                                    let has_detail = !task.detail.is_empty();
                                    let detail_text = task.detail.clone();
                                    let row_a11y = format!(
                                        "Select and run task {} ({})",
                                        task.label,
                                        source.badge()
                                    );
                                    let run_a11y = format!("Run {}", task.label);
                                    let is_selected = move || {
                                        state.with(|s| {
                                            let count = s.filtered_tasks().len();
                                            count > 0 && s.selected_idx.min(count - 1) == idx
                                        })
                                    };
                                    let run_hovered = signal(false);

                                    view()
                                        .w_full()
                                        .px(px(8.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(move || {
                                            if is_selected() {
                                                theme().primary
                                            } else {
                                                theme().border.opacity(0.6)
                                            }
                                        })
                                        .bg(move || {
                                            if is_selected() {
                                                theme().secondary
                                            } else {
                                                theme().popover
                                            }
                                        })
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            button()
                                                .accessibility_label(row_a11y)
                                                .selected(is_selected)
                                                .on_press(move || {
                                                    state.update(|s| s.selected_idx = idx);
                                                    on_action(TasksModalAction::RunTask(
                                                        task_for_row.clone(),
                                                    ));
                                                })
                                                .cursor(Cursor::Pointer)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .px(px(4.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .hover(|s| s.bg(move || theme().accent))
                                                .active(|s| s.opacity(0.84))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .flex_col()
                                                .items_start()
                                                .gap(px(3.0))
                                                .child(
                                                    view()
                                                        .w_full()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            view()
                                                                .flex_shrink(0.0)
                                                                .px(px(6.0))
                                                                .py(px(1.5))
                                                                .rounded(px(4.0))
                                                                .border_1()
                                                                .border_color(move || {
                                                                    source.semantic_color()
                                                                })
                                                                .bg(move || source.badge_bg())
                                                                .child(
                                                                    text(source.badge())
                                                                        .text_size(px(10.0))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(move || {
                                                                            source.semantic_color()
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .overflow_hidden()
                                                                .child(
                                                                    text(task.label.clone())
                                                                        .text_xs()
                                                                        .number_of_lines(1)
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(move || {
                                                                            theme().foreground
                                                                        }),
                                                                ),
                                                        )
                                                        .child(when(
                                                            move || has_detail,
                                                            move || {
                                                                view()
                                                                    .min_w(px(0.0))
                                                                    .max_w(px(180.0))
                                                                    .flex_shrink(0.0)
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        text(detail_text.clone())
                                                                            .text_size(px(11.0))
                                                                            .number_of_lines(1)
                                                                            .text_color(move || {
                                                                                theme()
                                                                                    .muted_foreground
                                                                            }),
                                                                    )
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    view()
                                                        .w_full()
                                                        .min_w(px(0.0))
                                                        .overflow_hidden()
                                                        .child(
                                                            text(task.command.clone())
                                                                .text_size(px(11.0))
                                                                .number_of_lines(1)
                                                                .font_family(
                                                                    DEFAULT_CODE_FONT_STACK,
                                                                )
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .accessibility_label(run_a11y)
                                                .on_mouse_enter(move |_: &MouseEvent| {
                                                    run_hovered.set(true);
                                                })
                                                .on_mouse_leave(move |_: &MouseEvent| {
                                                    run_hovered.set(false);
                                                })
                                                .on_press(move || {
                                                    state.update(|s| s.selected_idx = idx);
                                                    on_action(TasksModalAction::RunTask(
                                                        task_for_run.clone(),
                                                    ));
                                                })
                                                .cursor(Cursor::Pointer)
                                                .h(px(28.0))
                                                .px(px(11.0))
                                                .flex_shrink(0.0)
                                                .items_center()
                                                .justify_center()
                                                .rounded(move || theme().radius * 0.75)
                                                .border_curve(BorderCurve::Continuous)
                                                .border_1()
                                                .border_color(move || {
                                                    if is_selected() {
                                                        theme().primary
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .bg(move || {
                                                    if is_selected() {
                                                        theme().primary
                                                    } else {
                                                        theme().secondary
                                                    }
                                                })
                                                .hover(move |s| {
                                                    s.bg(move || {
                                                        if is_selected() {
                                                            theme().primary.opacity(0.88)
                                                        } else {
                                                            theme().accent
                                                        }
                                                    })
                                                })
                                                .active(|s| s.opacity(0.84))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .child(
                                                    text("Run")
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || {
                                                            if is_selected() {
                                                                theme().primary_foreground
                                                            } else if run_hovered.get() {
                                                                theme().accent_foreground
                                                            } else {
                                                                theme().secondary_foreground
                                                            }
                                                        }),
                                                ),
                                        )
                                },
                            )),
                    ),
                )
                // 4. Footer Keybinding & Last Run Strip
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(keycap("Enter"))
                        .child(footer_label("Run Task"))
                        .child(footer_sep())
                        .child(keycap("↑/↓"))
                        .child(footer_label("Navigate"))
                        .child(footer_sep())
                        .child(keycap("Esc"))
                        .child(footer_label("Close"))
                        .child(view().flex_1())
                        .child(
                            view()
                                .min_w(px(0.0))
                                .max_w(px(260.0))
                                .overflow_hidden()
                                .child(
                                    text(move || {
                                        state.with(|s| {
                                            s.last_run_label
                                                .as_deref()
                                                .map(|lbl| format!("Last run: {lbl}"))
                                                .unwrap_or_default()
                                        })
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
}

fn footer_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

fn footer_sep() -> impl IntoElement {
    text("|")
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

fn match_env_var<'a>(
    rest: &str,
    ws_root: &'a str,
    file_full: &'a str,
    line_str: &'a str,
) -> Option<(usize, &'a str)> {
    let candidates = [
        ("$ECCLESIA_WORKTREE_ROOT", ws_root),
        ("$ECCLESIA_FILE", file_full),
        ("$ECCLESIA_ROW", line_str),
        ("$ZED_WORKTREE_ROOT", ws_root),
        ("$ZED_FILE", file_full),
        ("$ZED_ROW", line_str),
    ];
    for (token, val) in candidates {
        if let Some(after) = rest.strip_prefix(token) {
            let boundary_ok = after
                .bytes()
                .next()
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'));
            if boundary_ok {
                return Some((token.len(), val));
            }
        }
    }
    None
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC text
/// while preserving string literals verbatim.
fn strip_jsonc(input: &str) -> String {
    let without_comments = strip_jsonc_comments(input);
    strip_trailing_commas(&without_comments)
}

fn strip_jsonc_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        if in_string {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if bytes[i] == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                break;
            }
            continue;
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        if in_string {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if bytes[i] == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if bytes[i] == b',' {
            let mut look = i + 1;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && matches!(bytes[look], b'}' | b']') {
                i += 1;
                continue;
            }
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn needs_shell_quoting(arg: &str) -> bool {
    let already_quoted = (arg.starts_with('"') && arg.ends_with('"') && arg.len() >= 2)
        || (arg.starts_with('\'') && arg.ends_with('\'') && arg.len() >= 2);
    !already_quoted && arg.chars().any(char::is_whitespace)
}

fn detect_rust_cursor_test(
    file: &Path,
    active_source: &str,
    cursor_line_0: u32,
) -> Option<WorkspaceTask> {
    let lines: Vec<&str> = active_source
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let mut tests: Vec<(usize, usize, String)> = Vec::new();
    let mut pending_attr_line: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if is_rust_test_attr(trimmed) {
            pending_attr_line = Some(idx);
            continue;
        }

        if let Some(attr_line) = pending_attr_line {
            if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("#[") {
                continue;
            }
            if let Some(fn_name) = extract_rust_fn_name(trimmed) {
                tests.push((attr_line, idx, fn_name));
            }
            pending_attr_line = None;
        }
    }

    let cursor = cursor_line_0 as usize;
    let (_, fn_line, test_name) = tests
        .into_iter()
        .rfind(|(attr_line, _, _)| *attr_line <= cursor)?;

    Some(WorkspaceTask {
        id: format!("cursor:rust:{test_name}"),
        label: format!("Run test `{test_name}`"),
        command: format!("cargo test {test_name} -- --nocapture"),
        cwd: file.parent().map(Path::to_path_buf),
        source: TaskSource::CursorRunnable,
        detail: format!("Rust test at line {}", fn_line + 1),
    })
}

fn is_rust_test_attr(trimmed: &str) -> bool {
    trimmed == "#[test]"
        || trimmed.starts_with("#[test(")
        || trimmed == "#[tokio::test]"
        || trimmed.starts_with("#[tokio::test(")
        || trimmed == "#[core::prelude::v1::test]"
}

fn extract_rust_fn_name(trimmed: &str) -> Option<String> {
    let mut s = trimmed;
    loop {
        if let Some(after_pub) = s.strip_prefix("pub") {
            if let Some(paren) = after_pub.strip_prefix('(')
                && let Some(end) = paren.find(')')
            {
                s = paren[end + 1..].trim_start();
                continue;
            }
            if after_pub.starts_with(char::is_whitespace) {
                s = after_pub.trim_start();
                continue;
            }
        }
        if let Some(next) = strip_kw(s, "async")
            .or_else(|| strip_kw(s, "unsafe"))
            .or_else(|| strip_kw(s, "const"))
        {
            s = next;
            continue;
        }
        break;
    }

    let after_fn = strip_kw(s, "fn")?;
    let name: String = after_fn
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

fn detect_python_cursor_runnable(
    file: &Path,
    active_source: &str,
    cursor_line_0: u32,
) -> Option<WorkspaceTask> {
    let lines: Vec<&str> = active_source
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let cursor = (cursor_line_0 as usize).min(lines.len().saturating_sub(1));
    let mut found_test: Option<(usize, String)> = None;

    for (idx, line) in lines.iter().enumerate().take(cursor + 1) {
        let trimmed = line.trim_start();
        let after_async = strip_kw(trimmed, "async").unwrap_or(trimmed);
        if let Some(after_def) = strip_kw(after_async, "def") {
            let fn_name: String = after_def
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if fn_name.starts_with("test_") && fn_name.len() > "test_".len() {
                found_test = Some((idx, fn_name));
            }
        }
    }

    if let Some((fn_line, test_name)) = found_test {
        return Some(WorkspaceTask {
            id: format!("cursor:pytest:{test_name}"),
            label: format!("Run pytest `{test_name}`"),
            command: format!("pytest -k {test_name}"),
            cwd: file.parent().map(Path::to_path_buf),
            source: TaskSource::CursorRunnable,
            detail: format!("Python test at line {}", fn_line + 1),
        });
    }

    let file_str = file.to_string_lossy();
    let display_name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_str.to_string());
    Some(WorkspaceTask {
        id: format!("cursor:python:{file_str}"),
        label: format!("Run {display_name}"),
        command: format!("python \"{file_str}\""),
        cwd: file.parent().map(Path::to_path_buf),
        source: TaskSource::CursorRunnable,
        detail: "Active Python script".to_owned(),
    })
}

fn extract_makefile_targets(raw: &str, max_targets: usize) -> Vec<String> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();

    for line in raw.lines() {
        if targets.len() >= max_targets {
            break;
        }
        if line.starts_with('\t') || line.starts_with(' ') {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        if let Some(after_phony) = trimmed.strip_prefix(".PHONY:") {
            for name in after_phony.split_whitespace() {
                if targets.len() >= max_targets {
                    break;
                }
                if is_valid_make_target(name) && seen.insert(name.to_owned()) {
                    targets.push(name.to_owned());
                }
            }
            continue;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            continue;
        };
        let rest_after_colon = &trimmed[colon_idx + 1..];
        if rest_after_colon.starts_with('=') {
            continue;
        }
        let lhs = trimmed[..colon_idx].trim();
        if lhs.is_empty()
            || lhs.contains('=')
            || lhs.contains('$')
            || lhs.contains('%')
            || lhs.starts_with('.')
        {
            continue;
        }

        for name in lhs.split_whitespace() {
            if targets.len() >= max_targets {
                break;
            }
            if is_valid_make_target(name) && seen.insert(name.to_owned()) {
                targets.push(name.to_owned());
            }
        }
    }

    targets
}

fn is_valid_make_target(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('%')
        && !name.contains('$')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
}

fn strip_kw<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(kw)?;
    if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_task_variables_supports_braced_and_env_tokens() {
        let ws = PathBuf::from("/workspace/ecclesia");
        let file = PathBuf::from("/workspace/ecclesia/src/paper.typ");

        let braced_tpl = "typst compile ${file} --root ${workspaceFolder} --out ${fileDirname}/${fileBasenameNoExtension}.pdf --base ${fileBasename} --stem ${fileStem} --line ${lineNumber}";
        let expanded = expand_task_variables(braced_tpl, &ws, Some(&file), 42);
        assert!(expanded.contains("/workspace/ecclesia/src/paper.typ"));
        assert!(expanded.contains("--root /workspace/ecclesia"));
        assert!(expanded.contains("--out /workspace/ecclesia/src/paper.pdf"));
        assert!(expanded.contains("--base paper.typ"));
        assert!(expanded.contains("--stem paper"));
        assert!(expanded.contains("--line 42"));

        let env_tpl = "echo $ECCLESIA_WORKTREE_ROOT :: $ECCLESIA_FILE:$ECCLESIA_ROW";
        let env_expanded = expand_task_variables(env_tpl, &ws, Some(&file), 7);
        assert_eq!(
            env_expanded,
            "echo /workspace/ecclesia :: /workspace/ecclesia/src/paper.typ:7"
        );
    }

    #[test]
    fn parse_tasks_json_handles_jsonc_object_and_array_formats() {
        let ws = PathBuf::from("/repo");
        let active = PathBuf::from("/repo/docs/main.typ");

        let object_jsonc = r#"{
            // Workspace tasks configuration with comments and URL in string
            "version": "2.0.0",
            "tasks": [
                {
                    "label": "Build Docs",
                    "command": "typst",
                    "args": ["compile", "${file}", "--url=https://example.org/docs"],
                    "detail": "Compile current Typst file",
                },
            ],
        }"#;
        let object_tasks = parse_tasks_json(object_jsonc, &ws, Some(&active), 12);
        assert_eq!(object_tasks.len(), 1);
        assert_eq!(object_tasks[0].label, "Build Docs");
        assert_eq!(object_tasks[0].source, TaskSource::TasksJson);
        assert_eq!(
            object_tasks[0].command,
            "typst compile /repo/docs/main.typ --url=https://example.org/docs"
        );
        assert_eq!(object_tasks[0].detail, "Compile current Typst file");

        let array_json = r#"[
            // Array-style tasks configuration
            {
                "label": "Run Line Check",
                "command": "check-tool",
                "args": ["$ECCLESIA_FILE", "--line", "$ECCLESIA_ROW"]
            }
        ]"#;
        let array_tasks = parse_tasks_json(array_json, &ws, Some(&active), 19);
        assert_eq!(array_tasks.len(), 1);
        assert_eq!(array_tasks[0].label, "Run Line Check");
        assert_eq!(
            array_tasks[0].command,
            "check-tool /repo/docs/main.typ --line 19"
        );
    }

    #[test]
    fn detect_cursor_runnable_handles_rust_python_and_typst() {
        let rust_src = "\
#[test]
fn first_case() {
    assert_eq!(1, 1);
}

#[tokio::test]
async fn async_fetch_works() {
    assert!(true);
}
";
        let rs_file = PathBuf::from("/repo/src/lib.rs");
        let rust_task =
            detect_cursor_runnable(Some(&rs_file), rust_src, 7).expect("rust tokio test");
        assert_eq!(rust_task.source, TaskSource::CursorRunnable);
        assert_eq!(
            rust_task.command,
            "cargo test async_fetch_works -- --nocapture"
        );

        let py_src = "\
def helper():
    return 1

def test_parse_header():
    assert helper() == 1
";
        let py_file = PathBuf::from("/repo/tests/test_app.py");
        let py_test_task =
            detect_cursor_runnable(Some(&py_file), py_src, 4).expect("pytest runnable");
        assert_eq!(py_test_task.command, "pytest -k test_parse_header");

        let py_script_task =
            detect_cursor_runnable(Some(&py_file), py_src, 1).expect("python script runnable");
        assert_eq!(py_script_task.command, "python \"/repo/tests/test_app.py\"");

        let typ_file = PathBuf::from("/repo/paper.typ");
        let typ_task =
            detect_cursor_runnable(Some(&typ_file), "= Intro", 0).expect("typst runnable");
        assert_eq!(typ_task.command, "typst compile \"/repo/paper.typ\"");
    }

    #[test]
    fn discover_workspace_tasks_combines_and_deduplicates_sources() {
        let unique_dir =
            std::env::temp_dir().join(format!("ecclesia_tasks_runner_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&unique_dir);
        std::fs::create_dir_all(unique_dir.join(".ecclesia")).expect("create .ecclesia dir");

        std::fs::write(
            unique_dir.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .expect("write Cargo.toml");
        std::fs::write(
            unique_dir.join("package.json"),
            r#"{"name":"demo","scripts":{"dev":"vite","lint":"eslint ."}}"#,
        )
        .expect("write package.json");
        std::fs::write(
            unique_dir.join("Makefile"),
            ".PHONY: build clean\nbuild:\n\tcargo build\nclean:\n\tcargo clean\n",
        )
        .expect("write Makefile");
        std::fs::write(
            unique_dir.join("pyproject.toml"),
            "[project]\nname = \"demo\"\n",
        )
        .expect("write pyproject.toml");
        std::fs::write(
            unique_dir.join(".ecclesia/tasks.json"),
            r#"{
                // Duplicate of Cargo: Check should deduplicate cleanly
                "version": "2.0.0",
                "tasks": [
                    { "label": "Cargo: Check", "command": "cargo check" },
                    { "label": "Custom Deploy", "command": "deploy ${workspaceFolder}" }
                ]
            }"#,
        )
        .expect("write .ecclesia/tasks.json");

        let active_rs = unique_dir.join("src/lib.rs");
        let active_src = "#[test]\nfn my_unit_test() {\n    assert!(true);\n}\n";

        let discovered = discover_workspace_tasks(&unique_dir, Some(&active_rs), active_src, 2);

        // Cursor runnable is pinned first.
        assert_eq!(discovered[0].source, TaskSource::CursorRunnable);
        assert_eq!(
            discovered[0].command,
            "cargo test my_unit_test -- --nocapture"
        );

        // `.ecclesia/tasks.json`, Cargo, NPM, Make, and Python tasks are present.
        assert!(discovered.iter().any(|t| t.label == "Custom Deploy"));
        assert!(discovered.iter().any(|t| t.command == "cargo test"));
        assert!(
            discovered
                .iter()
                .any(|t| t.command == "cargo build --release")
        );
        assert!(discovered.iter().any(|t| t.command == "npm run dev"));
        assert!(discovered.iter().any(|t| t.command == "npm run lint"));
        assert!(discovered.iter().any(|t| t.command == "make build"));
        assert!(discovered.iter().any(|t| t.command == "pytest"));

        // `(label, command)` deduplication kept only one `("Cargo: Check", "cargo check")`.
        let check_count = discovered
            .iter()
            .filter(|t| t.label == "Cargo: Check" && t.command == "cargo check")
            .count();
        assert_eq!(check_count, 1);

        let _ = std::fs::remove_dir_all(&unique_dir);
    }
}
