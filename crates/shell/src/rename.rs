#![forbid(unsafe_code)]
//! Shared file, folder, scratch-file, and persistent Buffer Note rename logic.
//!
//! Used uniformly by:
//! - File Tab right-click context menu inline rename (including scratch files, untitled tabs,
//!   and persistent Buffer Notes)
//! - Explorer sidebar click-to-rename, F2, and context-menu inline rename (files, folders, and
//!   scratch files in the Scratch / Home directory)
//! - Buffer Notes sidebar click-to-rename, F2, and context-menu inline rename

use std::fmt;
use std::path::{Path, PathBuf};

use nsh_core::prelude::*;

use crate::services::ServiceHandle;
use crate::workbench::{TabId, TabKind, WorkbenchState};

/// Validation failure returned when a proposed on-disk filename is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenameValidationError {
    Empty,
    PathSeparator,
    ReservedSegment,
    InvalidChar(char),
}

impl fmt::Display for RenameValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Enter a non-empty filename"),
            Self::PathSeparator => {
                f.write_str("Enter a single filename without path separators (/ or \\)")
            }
            Self::ReservedSegment => f.write_str("Filename cannot be '.' or '..'"),
            Self::InvalidChar(ch) => {
                write!(f, "Filename contains an unsupported character: '{ch}'")
            }
        }
    }
}

impl std::error::Error for RenameValidationError {}

/// Validates a single-segment disk filename (cross-platform safe across Windows, macOS, and Linux).
///
/// # Errors
///
/// Returns [`RenameValidationError`] if the trimmed name is empty, contains path separators,
/// is `.` or `..`, or includes characters disallowed on Windows/POSIX filesystems.
pub(crate) fn validate_disk_filename(raw: &str) -> Result<String, RenameValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RenameValidationError::Empty);
    }
    if trimmed == "." || trimmed == ".." {
        return Err(RenameValidationError::ReservedSegment);
    }
    for ch in trimmed.chars() {
        if ch == '/' || ch == '\\' {
            return Err(RenameValidationError::PathSeparator);
        }
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            return Err(RenameValidationError::InvalidChar(ch));
        }
    }
    Ok(trimmed.to_owned())
}

/// Validates a human-readable persistent Buffer Note title.
///
/// # Errors
///
/// Returns a concise message if the trimmed title is empty or contains line breaks / control chars.
pub(crate) fn validate_note_title(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Note title cannot be empty");
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Note title cannot contain control characters");
    }
    Ok(trimmed.to_owned())
}

/// Returns `true` when two paths match ignoring ASCII case and separator style.
///
/// Used to permit case-only renames (such as `notes.md` -> `Notes.md`) on Windows and macOS
/// without falsely rejecting the target as already existing.
#[must_use]
pub(crate) fn paths_equal_case_insensitive(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// Outcome of renaming a file or folder on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiskRenameOutcome {
    /// Target filename matched the existing filename verbatim; nothing was modified.
    Unchanged,
    /// File or directory was renamed on disk (with optional Tinymist import updates).
    Renamed {
        new_path: PathBuf,
        new_name: String,
        updated_imports: usize,
    },
}

/// Renames a file or folder on disk (including scratch files), firing Tinymist
/// `workspace/willRenameFiles` import refactoring beforehand when active.
///
/// # Errors
///
/// Returns a user-facing error message if validation fails, a different target already exists,
/// or the OS filesystem rejects the rename.
pub(crate) fn rename_disk_entry(
    old_path: &Path,
    raw_new_name: &str,
    services: ServiceHandle,
) -> Result<DiskRenameOutcome, String> {
    let next_name = validate_disk_filename(raw_new_name).map_err(|err| err.to_string())?;
    let Some(parent) = old_path.parent() else {
        return Err("Cannot determine parent directory for rename".to_owned());
    };
    let new_path = parent.join(&next_name);
    if new_path == old_path {
        return Ok(DiskRenameOutcome::Unchanged);
    }
    let is_case_only = paths_equal_case_insensitive(old_path, &new_path);
    if new_path.exists() && !is_case_only {
        return Err(format!("Target already exists: {next_name}"));
    }

    // Fire LSP `workspace/willRenameFiles` BEFORE renaming on disk so Tinymist can rewrite
    // `#import` / `#include` references cleanly.
    let lsp_edits = services.with(|s| s.request_will_rename_workspace_file(old_path, &new_path));

    if let Err(primary_err) = std::fs::rename(old_path, &new_path) {
        if is_case_only {
            // Two-step pivot rename for case-insensitive filesystems that disallow direct
            // in-place case changes.
            let pivot = parent.join(format!(
                ".ecclesia_rename_{}_{}",
                std::process::id(),
                next_name
            ));
            std::fs::rename(old_path, &pivot).map_err(|err| format!("Rename failed: {err}"))?;
            if let Err(err) = std::fs::rename(&pivot, &new_path) {
                let _ = std::fs::rename(&pivot, old_path);
                return Err(format!("Rename failed: {err}"));
            }
        } else {
            return Err(format!("Rename failed: {primary_err}"));
        }
    }

    let mut updated_imports = 0usize;
    for (uri, edits) in lsp_edits {
        if let Some(target_file) = crate::file_drop::parse_file_uri(&uri)
            && let Ok(raw) = std::fs::read_to_string(&target_file)
        {
            let patched = ecclesia_typst::apply_lsp_text_edits(&raw, &edits);
            if patched != raw && std::fs::write(&target_file, &patched).is_ok() {
                updated_imports += 1;
            }
        }
    }

    Ok(DiskRenameOutcome::Renamed {
        new_path,
        new_name: next_name,
        updated_imports,
    })
}

/// Summary of an open tab updated after a disk file or folder rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenamedTabUpdate {
    pub tab_id: TabId,
    pub new_title: String,
    pub new_language: String,
}

/// Rewrites matching open `TabKind::File` tabs (including tabs nested under a renamed directory),
/// re-detecting language & syntax highlighter when a file's extension changed.
pub(crate) fn sync_renamed_disk_path_in_workbench(
    wb: Signal<WorkbenchState>,
    old_path: &Path,
    new_path: &Path,
    new_name: &str,
) -> Vec<RenamedTabUpdate> {
    let old_path_str = old_path.to_string_lossy().into_owned();
    let new_path_str = new_path.to_string_lossy().into_owned();
    let mut updates = Vec::new();

    wb.update(|w| {
        for tab in &mut w.tabs {
            let TabKind::File {
                path: Some(existing),
            } = &mut tab.kind
            else {
                continue;
            };
            let existing_path = Path::new(existing.as_str());
            if *existing == old_path_str || existing_path == old_path {
                *existing = new_path_str.clone();
                tab.title = new_name.to_owned();
                let detected_lang = ecclesia_editor::detect_language(Some(new_name), &tab.content)
                    .unwrap_or("text")
                    .to_owned();
                if detected_lang != tab.language {
                    tab.language = detected_lang.clone();
                }
                updates.push(RenamedTabUpdate {
                    tab_id: tab.id,
                    new_title: tab.title.clone(),
                    new_language: tab.language.clone(),
                });
            } else if let Ok(rel) = existing_path.strip_prefix(old_path) {
                let rebased = new_path.join(rel);
                *existing = rebased.to_string_lossy().into_owned();
                updates.push(RenamedTabUpdate {
                    tab_id: tab.id,
                    new_title: tab.title.clone(),
                    new_language: tab.language.clone(),
                });
            }
        }
    });

    for upd in &updates {
        crate::ensure_pygments_highlighter(&upd.new_language);
    }

    updates
}

/// Updates any open `TabKind::BufferNote` matching `note_id` to display `new_title`.
/// Returns matching `TabId`s so callers can synchronize preview titles and session state.
pub(crate) fn sync_renamed_note_in_workbench(
    wb: Signal<WorkbenchState>,
    note_id: &str,
    new_title: &str,
) -> Vec<TabId> {
    let mut matched = Vec::new();
    wb.update(|w| {
        for tab in &mut w.tabs {
            if let TabKind::BufferNote {
                note_id: tab_note_id,
                ..
            } = &tab.kind
                && tab_note_id == note_id
            {
                tab.title = new_title.to_owned();
                matched.push(tab.id);
            }
        }
    });
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_disk_filename_accepts_valid_and_rejects_unsafe_names() {
        assert_eq!(
            validate_disk_filename("  notes.typ  "),
            Ok("notes.typ".to_owned())
        );
        assert_eq!(
            validate_disk_filename("scratch-2026-12-26.md"),
            Ok("scratch-2026-12-26.md".to_owned())
        );
        assert_eq!(
            validate_disk_filename("   "),
            Err(RenameValidationError::Empty)
        );
        assert_eq!(
            validate_disk_filename("."),
            Err(RenameValidationError::ReservedSegment)
        );
        assert_eq!(
            validate_disk_filename(".."),
            Err(RenameValidationError::ReservedSegment)
        );
        assert_eq!(
            validate_disk_filename("dir/file.md"),
            Err(RenameValidationError::PathSeparator)
        );
        assert_eq!(
            validate_disk_filename("dir\\file.md"),
            Err(RenameValidationError::PathSeparator)
        );
        assert_eq!(
            validate_disk_filename("bad:name.txt"),
            Err(RenameValidationError::InvalidChar(':'))
        );
        assert_eq!(
            validate_disk_filename("bad?name.txt"),
            Err(RenameValidationError::InvalidChar('?'))
        );
    }

    #[test]
    fn validate_note_title_allows_rich_titles_but_rejects_blank_or_control() {
        assert_eq!(
            validate_note_title("  Meeting Notes: Q4 Plan  "),
            Ok("Meeting Notes: Q4 Plan".to_owned())
        );
        assert!(validate_note_title("   ").is_err());
        assert!(validate_note_title("Line 1\nLine 2").is_err());
    }

    #[test]
    fn paths_equal_case_insensitive_handles_case_and_separators() {
        assert!(paths_equal_case_insensitive(
            Path::new(r"C:\Users\Dev\scratch.md"),
            Path::new("c:/users/dev/Scratch.MD")
        ));
        assert!(!paths_equal_case_insensitive(
            Path::new("a/foo.md"),
            Path::new("a/bar.md")
        ));
    }
}
