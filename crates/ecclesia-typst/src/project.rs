//! Multi-file Typst project resolution, `tinymist.lock` graph parsing, and `$root/$dir/$name`
//! output path template expansion.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::ProjectResolutionMode;

/// Errors returned when parsing or resolving a `tinymist.lock` project database.
#[derive(Debug, Error)]
pub enum ProjectError {
    /// Failed to parse a JSON-encoded `tinymist.lock` file.
    #[error("failed to parse JSON lock database: {0}")]
    InvalidJson(#[from] serde_json::Error),
    /// Encountered malformed syntax inside a TOML-format `tinymist.lock` file.
    #[error("invalid tinymist.lock syntax at line {line}: {detail}")]
    InvalidLockSyntax {
        /// 1-based line number in the lock file.
        line: usize,
        /// Description of the syntax issue.
        detail: String,
    },
}

/// One document entry inside a `tinymist.lock` multi-file project graph.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LockDocumentEntry {
    /// Optional document or task identifier (e.g. `"thesis-pdf"`).
    pub id: Option<String>,
    /// Root entry Typst file (e.g. `main.typ`).
    pub main: PathBuf,
    /// Optional workspace root override for this document.
    pub root: Option<PathBuf>,
    /// Key-value pairs injected into `sys.inputs`.
    pub inputs: BTreeMap<String, String>,
    /// Additional font directories configured for this document.
    pub font_paths: Vec<PathBuf>,
    /// Included chapter/module files that belong to this document graph.
    pub files: Vec<PathBuf>,
}

/// Parsed representation of a `tinymist.lock` multi-file project graph.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TinymistLockDatabase {
    /// Document compilation targets declared in `tinymist.lock`.
    pub documents: Vec<LockDocumentEntry>,
}

impl TinymistLockDatabase {
    /// Creates an empty lock database.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses a `tinymist.lock` file (either Tinymist's TOML format or JSON format)
    /// and resolves relative paths against `base_dir`.
    pub fn parse(content: &str, base_dir: &Path) -> Result<Self, ProjectError> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Ok(Self::default());
        }
        if trimmed.starts_with('{') {
            return Self::parse_json(trimmed, base_dir);
        }
        Self::parse_toml_like(trimmed, base_dir)
    }

    /// Adds a document graph entry programmatically.
    pub fn add_document_entry(&mut self, entry: LockDocumentEntry) {
        self.documents.push(entry);
    }

    /// Returns all document entries tracked by this lock database.
    #[must_use]
    pub fn entries(&self) -> &[LockDocumentEntry] {
        &self.documents
    }

    /// Resolves which document entry owns `active_file` (either as its `main` file
    /// or as one of its included chapter/dependency `files`).
    #[must_use]
    pub fn resolve_for_file(&self, active_file: &Path) -> Option<&LockDocumentEntry> {
        let target = normalize_path_key(active_file);
        // Prefer an exact `main` match first.
        if let Some(entry) = self
            .documents
            .iter()
            .find(|doc| normalize_path_key(&doc.main) == target)
        {
            return Some(entry);
        }
        // Otherwise look up any document that lists `active_file` among its chapter/module files.
        self.documents.iter().find(|doc| {
            doc.files
                .iter()
                .any(|member| normalize_path_key(member) == target)
        })
    }

    fn parse_json(trimmed: &str, base_dir: &Path) -> Result<Self, ProjectError> {
        let mut parsed: Self = serde_json::from_str(trimmed)?;
        for doc in &mut parsed.documents {
            doc.main = resolve_relative(base_dir, &doc.main);
            if let Some(root) = &doc.root {
                doc.root = Some(resolve_relative(base_dir, root));
            }
            doc.font_paths = doc
                .font_paths
                .iter()
                .map(|p| resolve_relative(base_dir, p))
                .collect();
            doc.files = doc
                .files
                .iter()
                .map(|p| resolve_relative(base_dir, p))
                .collect();
        }
        Ok(parsed)
    }

    fn parse_toml_like(content: &str, base_dir: &Path) -> Result<Self, ProjectError> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Section {
            None,
            Document,
            InputsSubtable,
            Route,
        }

        let mut documents: Vec<LockDocumentEntry> = Vec::new();
        let mut current: Option<LockDocumentEntry> = None;
        let mut section = Section::None;
        let mut pending_route_id: Option<String> = None;
        let mut pending_route_path: Option<PathBuf> = None;
        let mut routes: Vec<(String, PathBuf)> = Vec::new();

        // Pre-join multi-line bracket arrays so `files = [\n "a.typ",\n]` parses cleanly.
        let logical_lines = coalesce_multiline_arrays(content);

        for (line_no, raw_line) in logical_lines {
            let line = strip_toml_comment(&raw_line).trim();
            if line.is_empty() {
                continue;
            }

            if line.starts_with("[[") && line.ends_with("]]") {
                if let Some(doc) = current.take()
                    && !doc.main.as_os_str().is_empty()
                {
                    documents.push(doc);
                }
                if let (Some(id), Some(path)) = (pending_route_id.take(), pending_route_path.take())
                {
                    routes.push((id, path));
                }

                let header = line[2..line.len() - 2].trim();
                match header {
                    "input" | "document" | "task" => {
                        current = Some(LockDocumentEntry::default());
                        section = Section::Document;
                    }
                    "route" => {
                        section = Section::Route;
                    }
                    _ => {
                        section = Section::None;
                    }
                }
                continue;
            }

            if line.starts_with('[') && line.ends_with(']') {
                let header = line[1..line.len() - 1].trim();
                if matches!(
                    header,
                    "input.inputs" | "document.inputs" | "task.inputs" | "inputs"
                ) {
                    section = Section::InputsSubtable;
                } else {
                    section = Section::None;
                }
                continue;
            }

            let Some((raw_key, raw_val)) = line.split_once('=') else {
                return Err(ProjectError::InvalidLockSyntax {
                    line: line_no,
                    detail: format!("expected `key = value`, got `{line}`"),
                });
            };
            let key = raw_key.trim().trim_matches('"');
            let val = raw_val.trim();

            match section {
                Section::Document => {
                    let Some(doc) = current.as_mut() else {
                        continue;
                    };
                    match key {
                        "id" | "name" => {
                            doc.id = Some(parse_toml_string(val, line_no)?);
                        }
                        "main" | "entry" => {
                            let rel = PathBuf::from(parse_toml_string(val, line_no)?);
                            doc.main = resolve_relative(base_dir, &rel);
                        }
                        "root" => {
                            let rel = PathBuf::from(parse_toml_string(val, line_no)?);
                            doc.root = Some(resolve_relative(base_dir, &rel));
                        }
                        "font_paths" | "fontPaths" => {
                            let items = parse_toml_string_array(val, line_no)?;
                            doc.font_paths = items
                                .into_iter()
                                .map(|s| resolve_relative(base_dir, Path::new(&s)))
                                .collect();
                        }
                        "files" | "dependencies" | "includes" => {
                            let items = parse_toml_string_array(val, line_no)?;
                            doc.files.extend(
                                items
                                    .into_iter()
                                    .map(|s| resolve_relative(base_dir, Path::new(&s))),
                            );
                        }
                        "inputs" => {
                            let map = parse_toml_inline_table(val, line_no)?;
                            doc.inputs.extend(map);
                        }
                        _ => {}
                    }
                }
                Section::InputsSubtable => {
                    if let Some(doc) = current.as_mut() {
                        let parsed_val = parse_toml_scalar_as_string(val, line_no)?;
                        doc.inputs.insert(key.to_owned(), parsed_val);
                    }
                }
                Section::Route => match key {
                    "project" | "id" | "document" => {
                        pending_route_id = Some(parse_toml_string(val, line_no)?);
                    }
                    "path" | "file" => {
                        let rel = PathBuf::from(parse_toml_string(val, line_no)?);
                        pending_route_path = Some(resolve_relative(base_dir, &rel));
                    }
                    _ => {}
                },
                Section::None => {}
            }
        }

        if let Some(doc) = current.take()
            && !doc.main.as_os_str().is_empty()
        {
            documents.push(doc);
        }
        if let (Some(id), Some(path)) = (pending_route_id.take(), pending_route_path.take()) {
            routes.push((id, path));
        }

        // Attach `[[route]]` chapter-to-project edges to their owning documents.
        for (target_id, chapter_path) in routes {
            if let Some(doc) = documents
                .iter_mut()
                .find(|d| d.id.as_deref() == Some(target_id.as_str()))
                && !doc.files.contains(&chapter_path)
            {
                doc.files.push(chapter_path);
            }
        }

        Ok(Self { documents })
    }
}

/// Explains why a particular root file was chosen by [`ProjectResolutionState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionSource {
    /// Explicitly pinned via `tinymist.pinMain`.
    Pinned,
    /// Resolved through a `tinymist.lock` multi-file project graph.
    LockDatabase {
        /// Optional document/task identifier from `tinymist.lock`.
        document_id: Option<String>,
    },
    /// Resolved directly to the active file in single-file mode.
    SingleFile,
}

/// Complete resolved compilation entry for an active Typst file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedProjectEntry {
    /// Entry `.typ` file passed to the compiler.
    pub main_file: PathBuf,
    /// Optional workspace root directory override.
    pub root: Option<PathBuf>,
    /// Key-value `sys.inputs` inherited from the project graph.
    pub inputs: BTreeMap<String, String>,
    /// Additional font paths inherited from the project graph.
    pub font_paths: Vec<PathBuf>,
    /// Provenance of the resolved entry.
    pub source: ResolutionSource,
}

/// Stateful Typst project resolver supporting both `SingleFile` (with `pinMain`)
/// and `LockDatabase` (`tinymist.lock`) resolution modes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectResolutionState {
    mode: ProjectResolutionMode,
    pinned_main: Option<PathBuf>,
    lock_database: Option<TinymistLockDatabase>,
}

impl ProjectResolutionState {
    /// Creates a new project resolver in the given [`ProjectResolutionMode`].
    #[must_use]
    pub fn new(mode: ProjectResolutionMode) -> Self {
        Self {
            mode,
            pinned_main: None,
            lock_database: None,
        }
    }

    /// Creates a project resolver preloaded with a parsed [`TinymistLockDatabase`].
    #[must_use]
    pub fn with_lock_database(
        mode: ProjectResolutionMode,
        lock_database: TinymistLockDatabase,
    ) -> Self {
        Self {
            mode,
            pinned_main: None,
            lock_database: Some(lock_database),
        }
    }

    /// Returns the active [`ProjectResolutionMode`].
    #[must_use]
    pub fn mode(&self) -> ProjectResolutionMode {
        self.mode
    }

    /// Switches between [`ProjectResolutionMode::SingleFile`] and [`ProjectResolutionMode::LockDatabase`].
    pub fn set_mode(&mut self, mode: ProjectResolutionMode) {
        self.mode = mode;
    }

    /// Replaces or clears the loaded `tinymist.lock` database.
    pub fn set_lock_database(&mut self, database: Option<TinymistLockDatabase>) {
        self.lock_database = database;
    }

    /// Returns the loaded `tinymist.lock` database, if any.
    #[must_use]
    pub fn lock_database(&self) -> Option<&TinymistLockDatabase> {
        self.lock_database.as_ref()
    }

    /// Pins a specific main `.typ` entry file (`tinymist.pinMain`).
    pub fn pin_main(&mut self, main_path: PathBuf) {
        self.pinned_main = Some(normalize_lexical(&main_path));
    }

    /// Clears the pinned main file (`tinymist.unpinMain`).
    pub fn unpin_main(&mut self) {
        self.pinned_main = None;
    }

    /// Returns the currently pinned main file, if any.
    #[must_use]
    pub fn pinned_main(&self) -> Option<&Path> {
        self.pinned_main.as_deref()
    }

    /// Computes the effective main `.typ` entry file for `active_file`.
    ///
    /// Precedence matches Tinymist:
    /// 1. Explicitly pinned main file (`pin_main`), if set.
    /// 2. Matching document entry in `tinymist.lock` when in [`ProjectResolutionMode::LockDatabase`].
    /// 3. The `active_file` itself.
    #[must_use]
    pub fn effective_main(&self, active_file: &Path) -> PathBuf {
        self.resolve_entry(active_file).main_file
    }

    /// Resolves the complete [`ResolvedProjectEntry`] (main file, root, `sys.inputs`, font paths)
    /// for `active_file`.
    #[must_use]
    pub fn resolve_entry(&self, active_file: &Path) -> ResolvedProjectEntry {
        if let Some(pinned) = &self.pinned_main {
            let lock_match = self
                .lock_database
                .as_ref()
                .and_then(|db| db.resolve_for_file(pinned));
            return ResolvedProjectEntry {
                main_file: pinned.clone(),
                root: lock_match.and_then(|d| d.root.clone()),
                inputs: lock_match.map(|d| d.inputs.clone()).unwrap_or_default(),
                font_paths: lock_match.map(|d| d.font_paths.clone()).unwrap_or_default(),
                source: ResolutionSource::Pinned,
            };
        }

        if self.mode == ProjectResolutionMode::LockDatabase
            && let Some(db) = &self.lock_database
            && let Some(entry) = db.resolve_for_file(active_file)
        {
            return ResolvedProjectEntry {
                main_file: entry.main.clone(),
                root: entry.root.clone(),
                inputs: entry.inputs.clone(),
                font_paths: entry.font_paths.clone(),
                source: ResolutionSource::LockDatabase {
                    document_id: entry.id.clone(),
                },
            };
        }

        ResolvedProjectEntry {
            main_file: normalize_lexical(active_file),
            root: None,
            inputs: BTreeMap::new(),
            font_paths: Vec::new(),
            source: ResolutionSource::SingleFile,
        }
    }
}

/// Expands Tinymist's `tinymist.outputPath` template (`$root`, `$dir`, `$name`) for an export format.
///
/// - `$root`: Workspace root path.
/// - `$dir`: Relative directory of `input_file` beneath `root` (or `input_file`'s parent if outside `root`).
/// - `$name`: File stem of `input_file` (without its `.typ` extension).
/// - `ext`: Target extension (with or without a leading `.`, e.g. `"pdf"` or `".svg"`).
#[must_use]
pub fn resolve_output_path(template: &str, root: &Path, input_file: &Path, ext: &str) -> PathBuf {
    let effective_template = if template.trim().is_empty() {
        "$root/$dir/$name"
    } else {
        template.trim()
    };

    let root_raw = path_to_forward_slashes(root);
    let root_is_unc = root_raw.starts_with("//");
    let norm_root = normalize_lexical(root);
    let norm_input = normalize_lexical(input_file);

    let root_str = path_to_forward_slashes(&norm_root);
    let root_trimmed = root_str.trim_end_matches('/');

    let input_parent = norm_input.parent().unwrap_or_else(|| Path::new(""));
    let rel_dir = strip_prefix_case_aware(input_parent, &norm_root)
        .map(|p| path_to_forward_slashes(&p))
        .unwrap_or_else(|| path_to_forward_slashes(input_parent));
    let dir_trimmed = rel_dir.trim_matches('/');

    let stem = norm_input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_owned());

    let mut expanded = expand_output_template(effective_template, root_trimmed, dir_trimmed, &stem);

    // Collapse accidental double slashes (e.g. when `$dir` is empty in `$root/$dir/$name`)
    // while preserving UNC `//server` prefixes ONLY if the original `root` was UNC.
    expanded = collapse_redundant_slashes(&expanded, root_is_unc);

    let clean_ext = ext.trim().trim_start_matches('.');
    if !clean_ext.is_empty() {
        let suffix = format!(".{clean_ext}");
        if !expanded
            .to_ascii_lowercase()
            .ends_with(&suffix.to_ascii_lowercase())
        {
            expanded.push_str(&suffix);
        }
    }

    normalize_lexical(Path::new(&expanded))
}

/// Scans a Typst source document for local relative `#include "..."` and `#import "..."` paths.
///
/// Package imports starting with `@` (e.g. `@preview/...`, `@local/...`) are ignored.
#[must_use]
pub fn scan_typst_dependencies(source: &str, file_dir: &Path) -> Vec<PathBuf> {
    static DEP_RE: OnceLock<Option<regex::Regex>> = OnceLock::new();

    let mut deps = Vec::new();
    let Some(re) = DEP_RE
        .get_or_init(|| regex::Regex::new(r#"(?m)(?:#|\b)(?:include|import)\s+"([^"]+)""#).ok())
        .as_ref()
    else {
        return deps;
    };

    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        for caps in re.captures_iter(trimmed) {
            if let Some(m) = caps.get(1) {
                let raw = m.as_str().trim();
                if raw.is_empty() || raw.starts_with('@') {
                    continue;
                }
                let resolved = resolve_relative(file_dir, Path::new(raw));
                if !deps.contains(&resolved) {
                    deps.push(resolved);
                }
            }
        }
    }
    deps
}

pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match stack.last() {
                Some(Component::Normal(_)) => {
                    stack.pop();
                }
                Some(Component::RootDir) => {}
                _ => {
                    stack.push(Component::ParentDir);
                }
            },
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        PathBuf::from(".")
    } else {
        let mut out = PathBuf::new();
        for comp in stack {
            out.push(comp.as_os_str());
        }
        out
    }
}

fn expand_output_template(template: &str, root: &str, dir: &str, name: &str) -> String {
    let mut out = String::with_capacity(template.len() + root.len() + dir.len() + name.len());
    let mut rest = template;
    while let Some(dollar_idx) = rest.find('$') {
        out.push_str(&rest[..dollar_idx]);
        let after = &rest[dollar_idx..];
        if let Some(rem) = after.strip_prefix("$root") {
            out.push_str(root);
            rest = rem;
        } else if let Some(rem) = after.strip_prefix("$dir") {
            out.push_str(dir);
            rest = rem;
        } else if let Some(rem) = after.strip_prefix("$name") {
            out.push_str(name);
            rest = rem;
        } else {
            out.push('$');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn resolve_relative(base_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_lexical(path)
    } else {
        normalize_lexical(&base_dir.join(path))
    }
}

fn normalize_path_key(path: &Path) -> String {
    let norm = normalize_lexical(path);
    let forward = path_to_forward_slashes(&norm);
    if cfg!(windows) {
        forward.to_ascii_lowercase()
    } else {
        forward
    }
}

pub(crate) fn path_to_forward_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn strip_prefix_case_aware(path: &Path, prefix: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(prefix) {
        return Some(rel.to_path_buf());
    }
    if cfg!(windows) {
        let p_str = path_to_forward_slashes(path);
        let pre_str = path_to_forward_slashes(prefix);
        let p_low = p_str.to_ascii_lowercase();
        let pre_low = pre_str.trim_end_matches('/').to_ascii_lowercase();
        if p_low == pre_low {
            return Some(PathBuf::new());
        }
        if let Some(rest_len) = p_low
            .strip_prefix(&pre_low)
            .and_then(|r| r.strip_prefix('/'))
            .map(str::len)
        {
            let start = p_str.len().saturating_sub(rest_len);
            return Some(PathBuf::from(&p_str[start..]));
        }
    }
    None
}

fn collapse_redundant_slashes(input: &str, preserve_unc: bool) -> String {
    let has_unc = preserve_unc && (input.starts_with("//") || input.starts_with(r"\\"));
    let mut out = String::with_capacity(input.len());
    let mut prev_slash = false;
    for (idx, ch) in input.chars().enumerate() {
        let normalized = if ch == '\\' { '/' } else { ch };
        if normalized == '/' {
            if (idx == 1 && has_unc) || !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(normalized);
            prev_slash = false;
        }
    }
    out
}

fn coalesce_multiline_arrays(content: &str) -> Vec<(usize, String)> {
    let mut result = Vec::new();
    let mut buffer = String::new();
    let mut start_line = 1usize;
    let mut bracket_depth: i32 = 0;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let stripped = strip_toml_comment(raw_line);
        if bracket_depth == 0 {
            start_line = line_no;
            buffer.clear();
            buffer.push_str(stripped);
        } else {
            buffer.push(' ');
            buffer.push_str(stripped.trim());
        }

        // Only track array brackets outside double quotes and not on section headers `[...]`.
        let trimmed = stripped.trim();
        let is_header = bracket_depth == 0 && trimmed.starts_with('[') && trimmed.ends_with(']');
        if !is_header {
            let mut in_str = false;
            let mut escaped = false;
            for ch in stripped.chars() {
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        in_str = false;
                    }
                    continue;
                }
                match ch {
                    '"' => in_str = true,
                    '[' => bracket_depth += 1,
                    ']' => bracket_depth -= 1,
                    _ => {}
                }
            }
        }

        if bracket_depth <= 0 {
            bracket_depth = 0;
            result.push((start_line, std::mem::take(&mut buffer)));
        }
    }

    if !buffer.trim().is_empty() {
        result.push((start_line, buffer));
    }

    result
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            in_str = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn parse_toml_string(val: &str, line: usize) -> Result<String, ProjectError> {
    let trimmed = val.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        Ok(out)
    } else if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        Ok(trimmed[1..trimmed.len() - 1].to_owned())
    } else {
        Err(ProjectError::InvalidLockSyntax {
            line,
            detail: format!("expected quoted string, got `{trimmed}`"),
        })
    }
}

fn parse_toml_scalar_as_string(val: &str, line: usize) -> Result<String, ProjectError> {
    let trimmed = val.trim();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        parse_toml_string(trimmed, line)
    } else if !trimmed.is_empty() {
        Ok(trimmed.to_owned())
    } else {
        Err(ProjectError::InvalidLockSyntax {
            line,
            detail: "expected scalar value".to_owned(),
        })
    }
}

fn parse_toml_string_array(val: &str, line: usize) -> Result<Vec<String>, ProjectError> {
    let trimmed = val.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err(ProjectError::InvalidLockSyntax {
            line,
            detail: format!("expected array `[...]`, got `{trimmed}`"),
        });
    };

    let mut items = Vec::new();
    for part in split_top_level(inner, ',') {
        let elem = part.trim();
        if elem.is_empty() {
            continue;
        }
        items.push(parse_toml_string(elem, line)?);
    }
    Ok(items)
}

fn parse_toml_inline_table(
    val: &str,
    line: usize,
) -> Result<BTreeMap<String, String>, ProjectError> {
    let trimmed = val.trim();
    let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return Err(ProjectError::InvalidLockSyntax {
            line,
            detail: format!("expected inline table `{{...}}`, got `{trimmed}`"),
        });
    };

    let mut map = BTreeMap::new();
    for part in split_top_level(inner, ',') {
        let entry = part.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((k, v)) = entry.split_once('=') else {
            return Err(ProjectError::InvalidLockSyntax {
                line,
                detail: format!("expected `key = value` in inline table, got `{entry}`"),
            });
        };
        let key = k.trim().trim_matches('"').to_owned();
        let value = parse_toml_scalar_as_string(v, line)?;
        map.insert(key, value);
    }
    Ok(map)
}

fn split_top_level(input: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (idx, ch) in input.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            c if c == sep => {
                parts.push(&input[start..idx]);
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_single_file_and_pinned_main() {
        let mut state = ProjectResolutionState::new(ProjectResolutionMode::SingleFile);
        let ch1 = Path::new("/repo/chapters/ch1.typ");
        let main = Path::new("/repo/main.typ");

        assert_eq!(
            state.effective_main(ch1),
            PathBuf::from("/repo/chapters/ch1.typ")
        );
        assert_eq!(state.pinned_main(), None);

        state.pin_main(main.to_path_buf());
        assert_eq!(state.pinned_main(), Some(main));
        assert_eq!(state.effective_main(ch1), PathBuf::from("/repo/main.typ"));
        assert_eq!(state.resolve_entry(ch1).source, ResolutionSource::Pinned);

        state.unpin_main();
        assert_eq!(state.pinned_main(), None);
        assert_eq!(
            state.effective_main(ch1),
            PathBuf::from("/repo/chapters/ch1.typ")
        );
    }

    #[test]
    fn parses_tinymist_lock_and_maps_chapters_to_root_with_inputs() {
        let lock = r#"
            [[input]]
            id = "dissertation"
            main = "main.typ"
            root = "."
            font_paths = ["fonts"]
            inputs = { draft = "false", edition = "final" }
            files = [
                "chapters/intro.typ",
                "chapters/methods.typ",
            ]

            [[route]]
            project = "dissertation"
            path = "chapters/results.typ"
        "#;

        let base = Path::new("/thesis");
        let db = TinymistLockDatabase::parse(lock, base).unwrap();
        let state =
            ProjectResolutionState::with_lock_database(ProjectResolutionMode::LockDatabase, db);

        let resolved = state.resolve_entry(Path::new("/thesis/chapters/results.typ"));
        assert_eq!(resolved.main_file, PathBuf::from("/thesis/main.typ"));
        assert_eq!(resolved.root, Some(PathBuf::from("/thesis")));
        assert_eq!(
            resolved.inputs.get("edition").map(String::as_str),
            Some("final")
        );
        assert_eq!(
            resolved.source,
            ResolutionSource::LockDatabase {
                document_id: Some("dissertation".to_owned())
            }
        );
    }

    #[test]
    fn expands_output_path_template_cleanly() {
        let root = Path::new("/workspace/book");
        let root_file = Path::new("/workspace/book/main.typ");
        let nested_file = Path::new("/workspace/book/chapters/ch01.typ");

        assert_eq!(
            resolve_output_path("$root/$dir/$name", root, root_file, "pdf"),
            PathBuf::from("/workspace/book/main.pdf")
        );
        assert_eq!(
            resolve_output_path("$root/dist/$dir/$name", root, nested_file, ".svg"),
            PathBuf::from("/workspace/book/dist/chapters/ch01.svg")
        );
    }

    #[test]
    fn scans_local_typst_dependencies_skipping_packages() {
        let src = r#"
            #import "@preview/touying:0.6.1": *
            #import "templates/theme.typ": setup
            // #include "ignored.typ"
            #include "chapters/01-intro.typ"
        "#;
        let deps = scan_typst_dependencies(src, Path::new("/book"));
        assert_eq!(
            deps,
            vec![
                PathBuf::from("/book/templates/theme.typ"),
                PathBuf::from("/book/chapters/01-intro.typ"),
            ]
        );
    }

    #[test]
    fn normalize_lexical_preserves_leading_parent_dirs_and_clamps_above_root() {
        assert_eq!(
            normalize_lexical(Path::new("../../a.typ")),
            PathBuf::from("../../a.typ")
        );
        assert_eq!(
            normalize_lexical(Path::new("a/../../b.typ")),
            PathBuf::from("../b.typ")
        );
        assert_eq!(
            normalize_lexical(Path::new("/../a.typ")),
            PathBuf::from("/a.typ")
        );
        assert_eq!(
            normalize_lexical(Path::new("/../../a/./b/../c.typ")),
            PathBuf::from("/a/c.typ")
        );
    }

    #[test]
    fn resolve_output_path_replaces_single_pass_and_handles_root_without_fake_unc() {
        // `$name` inside `root` must NOT be substituted by a second pass.
        let root_with_token = Path::new("/home/$name/proj");
        let input = Path::new("/home/$name/proj/chapters/ch1.typ");
        assert_eq!(
            resolve_output_path("$root/$dir/$name", root_with_token, input, "pdf"),
            PathBuf::from("/home/$name/proj/chapters/ch1.pdf")
        );

        // Root `/` producing `//main` must collapse to `/main.pdf`, NOT a UNC path `//main.pdf`.
        assert_eq!(
            resolve_output_path(
                "$root/$dir/$name",
                Path::new("/"),
                Path::new("/main.typ"),
                "pdf"
            ),
            PathBuf::from("/main.pdf")
        );
    }
}
