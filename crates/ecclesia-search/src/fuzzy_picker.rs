//! Fuzzy file picker, workspace live grep, split-pane preview excerpts, and
//! buffer word completions for Ecclesia Editor.
//!
//! Inspired by `telescope.nvim`, `fzf-lua`, `snacks.picker`, and `blink.cmp`,
//! all algorithms are pure Rust, deterministic, and safe against binary or
//! oversized workspace files.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Maximum file size scanned by [`live_grep_workspace`] (2 MiB).
const LIVE_GREP_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Number of leading bytes inspected for NUL-byte binary detection.
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// Maximum DP cell budget (`query_len * candidate_len`) before falling back to greedy matching.
const FUZZY_DP_CELL_LIMIT: usize = 64_000;

/// Directory names always skipped during workspace indexing and scanning.
const SKIPPED_DIR_NAMES: &[&str] = &[".git", "target", "node_modules", ".ecclesia", "dist"];

/// File extensions treated as binary without reading file contents.
const BINARY_EXTENSIONS: &[&str] = &[
    "7z", "a", "avi", "bin", "bmp", "class", "db", "dll", "dylib", "exe", "gif", "gz", "ico",
    "jar", "jpeg", "jpg", "lib", "mov", "mp3", "mp4", "o", "obj", "otf", "pdb", "pdf", "png",
    "pyc", "rlib", "so", "sqlite", "tar", "ttf", "wasm", "wav", "webp", "woff", "woff2", "zip",
];

/// Picker category displayed in the fuzzy finder modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PickerCategory {
    /// Workspace files indexed under the active root.
    #[default]
    Files,
    /// Full-text smart-case search across workspace files.
    LiveGrep,
    /// Currently open editor buffers.
    Buffers,
    /// Document and workspace symbols.
    Symbols,
    /// Files modified in Git working tree or index.
    GitChanged,
}

impl PickerCategory {
    /// Returns a human-readable label for display in picker tabs.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::LiveGrep => "Live Grep",
            Self::Buffers => "Buffers",
            Self::Symbols => "Symbols",
            Self::GitChanged => "Git Changed",
        }
    }
}

/// Metadata for a single indexed workspace text file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileEntry {
    /// Workspace-relative path normalized with `/` separators.
    pub rel_path: String,
    /// Absolute path to the file on disk.
    pub abs_path: PathBuf,
    /// Final UTF-8 file name component.
    pub file_name: String,
}

/// Ranked fuzzy file match returned by [`fuzzy_filter_files`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredFileHit {
    /// Matched workspace file metadata.
    pub entry: WorkspaceFileEntry,
    /// Fuzzy relevance score (higher is a stronger match).
    pub score: i32,
    /// Zero-based character indices matched inside `entry.rel_path`.
    pub matched_indices: Vec<usize>,
}

/// Single line hit returned by [`live_grep_workspace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGrepHit {
    /// Workspace-relative path normalized with `/` separators.
    pub rel_path: String,
    /// Absolute path to the file on disk.
    pub abs_path: PathBuf,
    /// One-based line number of the match.
    pub line_number: usize,
    /// One-based character column of the first match on the line.
    pub col_number: usize,
    /// Line text with trailing `\r\n` or `\n` removed.
    pub line_text: String,
}

/// Returns `true` if `dir_name` should be skipped during workspace traversal.
pub(crate) fn is_skipped_dir_name(dir_name: &str) -> bool {
    SKIPPED_DIR_NAMES.contains(&dir_name)
}

/// Returns `true` if `path` has a known binary extension or NUL bytes in its header.
pub(crate) fn looks_like_binary_file(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if BINARY_EXTENSIONS.contains(&lower.as_str()) {
            return true;
        }
    }
    let Ok(mut file) = File::open(path) else {
        return true;
    };
    let mut buf = [0u8; BINARY_SNIFF_BYTES];
    match file.read(&mut buf) {
        Ok(0) => false,
        Ok(n) => buf[..n].contains(&0),
        Err(_) => true,
    }
}

/// Normalizes a relative path to use forward slashes (`/`).
pub(crate) fn normalize_rel_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let mut out = String::new();
    for (idx, comp) in rel.components().enumerate() {
        if idx > 0 {
            out.push('/');
        }
        out.push_str(&comp.as_os_str().to_string_lossy());
    }
    out
}

/// Deterministically walks text files under `root`, skipping ignored directories,
/// binary files, symlinks, and files exceeding `max_file_bytes` (when `Some`).
///
/// The visitor returns `true` to continue walking or `false` to stop early.
pub(crate) fn walk_workspace_text_files<F>(root: &Path, max_file_bytes: Option<u64>, mut visit: F)
where
    F: FnMut(WorkspaceFileEntry) -> bool,
{
    if !root.is_dir() {
        return;
    }

    let mut dir_stack = vec![root.to_path_buf()];

    while let Some(dir) = dir_stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };

        let mut children: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            children.push((name, entry.path(), file_type));
        }

        // Sort deterministically by entry name so traversal order is reproducible across OSes.
        children.sort_by(|a, b| a.0.cmp(&b.0));

        // Collect subdirectories in reverse order so popping from the LIFO stack visits
        // them in ascending lexicographical order.
        let mut subdirs = Vec::new();
        for (name, path, file_type) in children {
            if file_type.is_dir() {
                if !is_skipped_dir_name(&name) {
                    subdirs.push(path);
                }
            } else if file_type.is_file() {
                if let Some(limit_bytes) = max_file_bytes {
                    let Ok(meta) = fs::metadata(&path) else {
                        continue;
                    };
                    if meta.len() > limit_bytes {
                        continue;
                    }
                }
                if looks_like_binary_file(&path) {
                    continue;
                }
                let rel_path = normalize_rel_path(root, &path);
                let entry = WorkspaceFileEntry {
                    rel_path,
                    abs_path: path,
                    file_name: name,
                };
                if !visit(entry) {
                    return;
                }
            }
        }

        for subdir in subdirs.into_iter().rev() {
            dir_stack.push(subdir);
        }
    }
}

/// Maps a character to its primary lowercase representative for 1-to-1 fuzzy indexing.
fn fold_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

/// Scores a fuzzy subsequence match of `query` against `candidate`.
///
/// Rewards consecutive runs, path-separator and word-boundary starts, camelCase
/// transitions, basename matches, exact case matches, and shorter candidates.
/// Returns `Some((score, matched_char_indices))` where `matched_char_indices`
/// contains zero-based character indices into `candidate`, or `None` if `query`
/// is not a case-insensitive subsequence of `candidate`.
#[must_use]
pub fn fuzzy_score_match(query: &str, candidate: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    if candidate.is_empty() {
        return None;
    }

    let q_chars: Vec<char> = query.chars().collect();
    let q_lower: Vec<char> = q_chars.iter().copied().map(fold_char).collect();
    let c_chars: Vec<char> = candidate.chars().collect();
    let c_lower: Vec<char> = c_chars.iter().copied().map(fold_char).collect();

    let m = q_chars.len();
    let n = c_chars.len();
    if m > n {
        return None;
    }

    // Fast linear subsequence rejection pass before allocating DP buffers.
    let mut qi = 0usize;
    for &ch in &c_lower {
        if ch == q_lower[qi] {
            qi += 1;
            if qi == m {
                break;
            }
        }
    }
    if qi < m {
        return None;
    }

    let basename_start = c_chars
        .iter()
        .rposition(|&c| c == '/' || c == '\\')
        .map_or(0, |idx| idx + 1);

    let pos_bonus = compute_position_bonuses(&c_chars, basename_start);

    let (mut best_score, indices) = if m.saturating_mul(n) <= FUZZY_DP_CELL_LIMIT {
        fuzzy_align_dp(&q_chars, &q_lower, &c_chars, &c_lower, &pos_bonus)
    } else {
        fuzzy_align_greedy(&q_chars, &q_lower, &c_chars, &c_lower, &pos_bonus)
    };

    // Prefer shorter candidates when match quality is otherwise equal.
    let len_penalty = i32::try_from(n).unwrap_or(i32::MAX / 4);
    best_score = best_score.saturating_sub(len_penalty);

    // Reward exact case-insensitive basename matches (e.g. `lib.rs` for query `lib.rs`).
    if c_lower[basename_start..] == q_lower[..] {
        best_score = best_score.saturating_add(40);
    }

    Some((best_score, indices))
}

fn compute_position_bonuses(c_chars: &[char], basename_start: usize) -> Vec<i32> {
    const START_OF_STR_BONUS: i32 = 14;
    const PATH_SEP_BONUS: i32 = 20;
    const WORD_SEP_BONUS: i32 = 14;
    const CAMEL_BOUNDARY_BONUS: i32 = 12;
    const BASENAME_CHAR_BONUS: i32 = 12;

    let mut bonuses = Vec::with_capacity(c_chars.len());
    for (j, &ch) in c_chars.iter().enumerate() {
        let mut bonus = 0i32;
        if j == 0 {
            bonus += START_OF_STR_BONUS;
        } else {
            let prev = c_chars[j - 1];
            if prev == '/' || prev == '\\' {
                bonus += PATH_SEP_BONUS;
            } else if matches!(prev, '_' | '-' | '.' | ' ') {
                bonus += WORD_SEP_BONUS;
            } else if prev.is_lowercase() && ch.is_uppercase() {
                bonus += CAMEL_BOUNDARY_BONUS;
            }
        }
        if j >= basename_start {
            bonus += BASENAME_CHAR_BONUS;
        }
        bonuses.push(bonus);
    }
    bonuses
}

fn fuzzy_align_dp(
    q_chars: &[char],
    q_lower: &[char],
    c_chars: &[char],
    c_lower: &[char],
    pos_bonus: &[i32],
) -> (i32, Vec<usize>) {
    const NEG_INF: i32 = i32::MIN / 4;
    const MATCH_BASE: i32 = 16;
    const CONSECUTIVE_BONUS: i32 = 18;
    const EXACT_CASE_BONUS: i32 = 2;
    const GAP_START_PENALTY: i32 = 3;
    const GAP_EXTEND_PENALTY: i32 = 1;

    let m = q_chars.len();
    let n = c_chars.len();

    let mut prev_row = vec![NEG_INF; n];
    let mut curr_row = vec![NEG_INF; n];
    let mut parent = vec![usize::MAX; m * n];

    // Row 0: match first query character at any matching position in candidate.
    for j in 0..n {
        if c_lower[j] == q_lower[0] {
            let case_bonus = if c_chars[j] == q_chars[0] {
                EXACT_CASE_BONUS
            } else {
                0
            };
            // Mild leading-offset penalty prefers earlier starts when bonuses tie.
            let lead_penalty = i32::try_from(j).unwrap_or(0).min(12) / 3;
            prev_row[j] = MATCH_BASE + pos_bonus[j] + case_bonus - lead_penalty;
        }
    }

    for i in 1..m {
        curr_row.fill(NEG_INF);
        let mut best_gap_val = NEG_INF;
        let mut best_gap_k = usize::MAX;

        for j in i..n {
            // Position `j - 2` now qualifies as a non-consecutive predecessor for `j`.
            if j >= 2 {
                let k = j - 2;
                let prev_score = prev_row[k];
                if prev_score > NEG_INF {
                    let k_i32 = i32::try_from(k).unwrap_or(0);
                    let shifted =
                        prev_score.saturating_add(GAP_EXTEND_PENALTY.saturating_mul(k_i32));
                    if shifted > best_gap_val {
                        best_gap_val = shifted;
                        best_gap_k = k;
                    }
                }
            }

            if c_lower[j] != q_lower[i] {
                continue;
            }

            let case_bonus = if c_chars[j] == q_chars[i] {
                EXACT_CASE_BONUS
            } else {
                0
            };
            let local_gain = MATCH_BASE + pos_bonus[j] + case_bonus;

            let mut best_here = NEG_INF;
            let mut best_pred = usize::MAX;

            // Consecutive transition from `j - 1`.
            let consec_prev = prev_row[j - 1];
            if consec_prev > NEG_INF {
                best_here = consec_prev
                    .saturating_add(CONSECUTIVE_BONUS)
                    .saturating_add(local_gain);
                best_pred = j - 1;
            }

            // Gap transition from the optimal `k <= j - 2`.
            if best_gap_val > NEG_INF {
                let jm1 = i32::try_from(j - 1).unwrap_or(0);
                let gap_score = best_gap_val
                    .saturating_sub(GAP_START_PENALTY)
                    .saturating_sub(GAP_EXTEND_PENALTY.saturating_mul(jm1))
                    .saturating_add(local_gain);
                if gap_score > best_here {
                    best_here = gap_score;
                    best_pred = best_gap_k;
                }
            }

            curr_row[j] = best_here;
            parent[i * n + j] = best_pred;
        }

        std::mem::swap(&mut prev_row, &mut curr_row);
    }

    let mut best_end = 0usize;
    let mut best_score = NEG_INF;
    for (j, &score) in prev_row.iter().enumerate().skip(m - 1) {
        if score > best_score {
            best_score = score;
            best_end = j;
        }
    }

    let mut indices = vec![0usize; m];
    let mut col = best_end;
    for i in (0..m).rev() {
        indices[i] = col;
        if i > 0 {
            col = parent[i * n + col];
        }
    }

    (best_score, indices)
}

fn fuzzy_align_greedy(
    q_chars: &[char],
    q_lower: &[char],
    c_chars: &[char],
    c_lower: &[char],
    pos_bonus: &[i32],
) -> (i32, Vec<usize>) {
    const MATCH_BASE: i32 = 16;
    const CONSECUTIVE_BONUS: i32 = 18;
    const EXACT_CASE_BONUS: i32 = 2;
    const GAP_START_PENALTY: i32 = 3;
    const GAP_EXTEND_PENALTY: i32 = 1;

    let mut score = 0i32;
    let mut indices = Vec::with_capacity(q_chars.len());
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;

    for (j, &ch_lower) in c_lower.iter().enumerate() {
        if qi >= q_chars.len() {
            break;
        }
        if ch_lower == q_lower[qi] {
            let case_bonus = if c_chars[j] == q_chars[qi] {
                EXACT_CASE_BONUS
            } else {
                0
            };
            score = score
                .saturating_add(MATCH_BASE)
                .saturating_add(pos_bonus[j])
                .saturating_add(case_bonus);
            if let Some(prev) = prev_match {
                if j == prev + 1 {
                    score = score.saturating_add(CONSECUTIVE_BONUS);
                } else {
                    let gap = i32::try_from(j - prev - 1).unwrap_or(0);
                    score = score
                        .saturating_sub(GAP_START_PENALTY)
                        .saturating_sub(GAP_EXTEND_PENALTY.saturating_mul(gap));
                }
            }
            indices.push(j);
            prev_match = Some(j);
            qi += 1;
        }
    }

    (score, indices)
}

/// Indexes workspace text files under `root`, skipping ignored directories and binary files.
///
/// Directories named `.git`, `target`, `node_modules`, `.ecclesia`, and `dist` are
/// skipped. Results are capped at `max_files` and sorted deterministically by `rel_path`.
#[must_use]
pub fn index_workspace_files(root: &Path, max_files: usize) -> Vec<WorkspaceFileEntry> {
    if max_files == 0 || !root.is_dir() {
        return Vec::new();
    }

    let mut entries = Vec::new();
    walk_workspace_text_files(root, None, |entry| {
        entries.push(entry);
        entries.len() < max_files
    });

    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    entries
}

/// Filters and ranks `files` against `query` using [`fuzzy_score_match`].
///
/// When `query` is empty or whitespace-only, returns up to `limit` files in
/// deterministic relative-path order with score `0` and empty match indices.
#[must_use]
pub fn fuzzy_filter_files(
    files: &[WorkspaceFileEntry],
    query: &str,
    limit: usize,
) -> Vec<ScoredFileHit> {
    if limit == 0 || files.is_empty() {
        return Vec::new();
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut hits: Vec<ScoredFileHit> = files
            .iter()
            .map(|entry| ScoredFileHit {
                entry: entry.clone(),
                score: 0,
                matched_indices: Vec::new(),
            })
            .collect();
        hits.sort_by(|a, b| a.entry.rel_path.cmp(&b.entry.rel_path));
        hits.truncate(limit);
        return hits;
    }

    let mut scored = Vec::new();
    for entry in files {
        if let Some((score, matched_indices)) = fuzzy_score_match(trimmed, &entry.rel_path) {
            scored.push(ScoredFileHit {
                entry: entry.clone(),
                score,
                matched_indices,
            });
        }
    }

    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.entry.rel_path.len().cmp(&b.entry.rel_path.len()))
            .then_with(|| a.entry.rel_path.cmp(&b.entry.rel_path))
    });
    scored.truncate(limit);
    scored
}

/// Scans workspace text files under `root` for smart-case substring occurrences of `query`.
///
/// Smart-case rules match case-sensitively whenever `query` contains at least one
/// uppercase character, and case-insensitively otherwise. Skips `.git`, `target`,
/// `node_modules`, `.ecclesia`, `dist`, binary files, and files larger than 2 MiB.
#[must_use]
pub fn live_grep_workspace(root: &Path, query: &str, limit: usize) -> Vec<LiveGrepHit> {
    if query.is_empty() || limit == 0 || !root.is_dir() {
        return Vec::new();
    }

    let case_sensitive = query.chars().any(char::is_uppercase);
    let query_lower = if case_sensitive {
        String::new()
    } else {
        query.to_lowercase()
    };
    let ascii_ci = !case_sensitive && query.is_ascii();
    let query_ascii_lower = if ascii_ci {
        query.to_ascii_lowercase().into_bytes()
    } else {
        Vec::new()
    };

    let mut hits = Vec::new();

    walk_workspace_text_files(root, Some(LIVE_GREP_MAX_FILE_BYTES), |entry| {
        let Ok(content) = fs::read_to_string(&entry.abs_path) else {
            return true;
        };

        for (idx, raw_line) in content.lines().enumerate() {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let col_1based = if case_sensitive {
                line.find(query)
                    .map(|byte_pos| line[..byte_pos].chars().count() + 1)
            } else if ascii_ci {
                find_ascii_ci_byte_offset(line.as_bytes(), &query_ascii_lower)
                    .map(|byte_pos| line[..byte_pos].chars().count() + 1)
            } else {
                let lower_line = line.to_lowercase();
                lower_line
                    .find(&query_lower)
                    .map(|byte_pos| lower_line[..byte_pos].chars().count() + 1)
            };

            if let Some(col_number) = col_1based {
                hits.push(LiveGrepHit {
                    rel_path: entry.rel_path.clone(),
                    abs_path: entry.abs_path.clone(),
                    line_number: idx + 1,
                    col_number,
                    line_text: line.to_owned(),
                });
                if hits.len() >= limit {
                    return false;
                }
            }
        }

        true
    });

    hits
}

/// Finds the first ASCII case-insensitive byte offset of `needle_lower` inside `haystack`.
fn find_ascii_ci_byte_offset(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    if needle_lower.is_empty() {
        return Some(0);
    }
    if needle_lower.len() > haystack.len() {
        return None;
    }
    let first = needle_lower[0];
    let last_start = haystack.len() - needle_lower.len();
    for start in 0..=last_start {
        if haystack[start].to_ascii_lowercase() == first
            && haystack[start..start + needle_lower.len()]
                .iter()
                .zip(needle_lower.iter())
                .all(|(&h, &n)| h.to_ascii_lowercase() == n)
        {
            return Some(start);
        }
    }
    None
}

/// Reads a bounded line excerpt around `center_line_1based` for live preview panes.
///
/// Returns `(line_number_1based, line_text)` pairs covering
/// `[center - radius, center + radius]` clamped to file bounds. Returns an empty
/// vector if the file cannot be read or appears to be binary.
#[must_use]
pub fn read_file_preview_excerpt(
    path: &Path,
    center_line_1based: usize,
    radius: usize,
) -> Vec<(usize, String)> {
    if looks_like_binary_file(path) {
        return Vec::new();
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };

    let center = center_line_1based.max(1);
    let start_line = center.saturating_sub(radius).max(1);
    let end_line = center.saturating_add(radius);

    let mut reader = BufReader::new(file);
    let mut raw_buf = Vec::new();
    let mut excerpt = Vec::new();
    let mut line_num = 0usize;

    loop {
        raw_buf.clear();
        let Ok(bytes_read) = reader.read_until(b'\n', &mut raw_buf) else {
            break;
        };
        if bytes_read == 0 {
            break;
        }
        line_num += 1;
        if line_num > end_line {
            break;
        }
        if line_num >= start_line {
            let trimmed = raw_buf
                .strip_suffix(b"\r\n")
                .or_else(|| raw_buf.strip_suffix(b"\n"))
                .unwrap_or(&raw_buf);
            let text = String::from_utf8_lossy(trimmed).into_owned();
            excerpt.push((line_num, text));
        }
    }

    excerpt
}

/// Extracts fuzzy-ranked identifier and word completions from `text` for `prefix`.
///
/// Excludes exact matches to `prefix`, prioritizes exact-case and case-insensitive
/// prefix matches over interior fuzzy matches, and breaks ties by occurrence
/// frequency, word length, and lexicographical order.
#[must_use]
pub fn extract_buffer_word_completions(text: &str, prefix: &str, limit: usize) -> Vec<String> {
    if limit == 0 || text.is_empty() {
        return Vec::new();
    }

    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut start: Option<usize> = None;

    for (byte_idx, ch) in text.char_indices() {
        let is_ident_char = ch.is_alphanumeric() || ch == '_';
        match (start, is_ident_char) {
            (None, true) if ch.is_alphabetic() || ch == '_' => {
                start = Some(byte_idx);
            }
            (Some(s), false) => {
                let word = &text[s..byte_idx];
                if word.chars().count() >= 2 {
                    *counts.entry(word).or_insert(0) += 1;
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        let word = &text[s..];
        if word.chars().count() >= 2 {
            *counts.entry(word).or_insert(0) += 1;
        }
    }

    let prefix_lower = prefix.to_lowercase();
    let mut ranked: Vec<(i32, usize, &str)> = Vec::new();

    for (word, freq) in counts {
        if !prefix.is_empty() && word == prefix {
            continue;
        }

        if prefix.is_empty() {
            let freq_score = i32::try_from(freq.min(10_000)).unwrap_or(10_000);
            ranked.push((freq_score, freq, word));
            continue;
        }

        let Some((fuzzy_score, _)) = fuzzy_score_match(prefix, word) else {
            continue;
        };

        let mut score = fuzzy_score;
        if word.starts_with(prefix) {
            score = score.saturating_add(200);
        } else if word.to_lowercase().starts_with(&prefix_lower) {
            score = score.saturating_add(120);
        }
        let freq_bonus = i32::try_from(freq.min(50)).unwrap_or(50).saturating_mul(2);
        score = score.saturating_add(freq_bonus);
        ranked.push((score, freq, word));
    }

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.len().cmp(&b.2.len()))
            .then_with(|| a.2.cmp(b.2))
    });

    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, word)| word.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_temp_workspace(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_fuzzy_picker_{label}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp workspace");
        dir
    }

    #[test]
    fn fuzzy_score_rewards_boundaries_consecutive_runs_basename_and_shortness() {
        let (basename_score, basename_idx) =
            fuzzy_score_match("lib", "src/lib.rs").expect("matches src/lib.rs");
        let (dir_score, _) =
            fuzzy_score_match("lib", "crates/ecclesia-lib/src/main.rs").expect("matches dir");
        assert!(
            basename_score > dir_score,
            "basename match ({basename_score}) should beat directory match ({dir_score})"
        );
        assert_eq!(basename_idx, vec![4, 5, 6]);

        let (short_score, _) = fuzzy_score_match("main", "main.rs").expect("matches main.rs");
        let (longer_score, _) =
            fuzzy_score_match("main", "src/maintain.rs").expect("matches maintain.rs");
        assert!(short_score > longer_score);

        let (boundary_score, boundary_idx) =
            fuzzy_score_match("fp", "src/fuzzy_picker.rs").expect("matches fp");
        let (scattered_score, _) =
            fuzzy_score_match("fp", "src/awful_x_sample.rs").expect("matches scattered fp");
        assert!(boundary_score > scattered_score);
        assert_eq!(boundary_idx, vec![4, 10]);

        assert!(fuzzy_score_match("xyz", "src/lib.rs").is_none());
        assert_eq!(fuzzy_score_match("", "src/lib.rs"), Some((0, Vec::new())));
    }

    #[test]
    fn fuzzy_score_handles_unicode_char_indices() {
        let (score, indices) = fuzzy_score_match("βγ", "αβγδ.txt").expect("unicode match");
        assert!(score > 0);
        assert_eq!(indices, vec![1, 2]);
    }

    #[test]
    fn index_workspace_skips_ignored_dirs_and_binary_files_deterministically() {
        let root = make_temp_workspace("index");
        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::create_dir_all(root.join(".git")).expect(".git dir");
        fs::create_dir_all(root.join("target")).expect("target dir");
        fs::create_dir_all(root.join("node_modules/pkg")).expect("node_modules");
        fs::create_dir_all(root.join(".ecclesia")).expect(".ecclesia");
        fs::create_dir_all(root.join("dist")).expect("dist");

        fs::write(root.join("src/b.rs"), "pub fn b() {}\n").expect("write b.rs");
        fs::write(root.join("src/a.rs"), "pub fn a() {}\n").expect("write a.rs");
        fs::write(root.join("README.md"), "# Ecclesia\n").expect("write readme");
        fs::write(root.join("raw.dat"), b"abc\0def").expect("write binary dat");
        fs::write(root.join("icon.png"), b"not even nul").expect("write png");
        fs::write(root.join(".git/config"), "[core]\n").expect("write git");
        fs::write(root.join("target/out.rs"), "fn x() {}\n").expect("write target");
        fs::write(root.join("node_modules/pkg/index.js"), "export {}\n").expect("write nm");
        fs::write(root.join(".ecclesia/state.json"), "{}\n").expect("write .ecclesia");
        fs::write(root.join("dist/bundle.js"), "console.log(1)\n").expect("write dist");

        let indexed = index_workspace_files(&root, 100);
        let rels: Vec<&str> = indexed.iter().map(|e| e.rel_path.as_str()).collect();
        assert_eq!(rels, vec!["README.md", "src/a.rs", "src/b.rs"]);

        let capped = index_workspace_files(&root, 2);
        assert_eq!(capped.len(), 2);

        let filtered = fuzzy_filter_files(&indexed, "a.rs", 5);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].entry.rel_path, "src/a.rs");

        let empty_query = fuzzy_filter_files(&indexed, "", 2);
        assert_eq!(empty_query.len(), 2);
        assert_eq!(empty_query[0].entry.rel_path, "README.md");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn live_grep_workspace_is_smart_case_and_respects_size_and_limit() {
        let root = make_temp_workspace("grep");
        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::create_dir_all(root.join("target")).expect("target dir");

        fs::write(
            root.join("src/alpha.rs"),
            "let alpha = 1;\nlet Alpha = 2;\nlet ALPHA = 3;\n",
        )
        .expect("write alpha");
        fs::write(root.join("target/ignored.rs"), "let alpha = 99;\n").expect("write target");
        fs::write(root.join("binary.dat"), b"alpha\0beta\n").expect("write binary");

        // Lowercase query -> case-insensitive.
        let ci_hits = live_grep_workspace(&root, "alpha", 10);
        assert_eq!(ci_hits.len(), 3);
        assert_eq!(ci_hits[0].line_number, 1);
        assert_eq!(ci_hits[0].col_number, 5);
        assert_eq!(ci_hits[1].line_number, 2);
        assert_eq!(ci_hits[2].line_number, 3);

        // Mixed-case query -> case-sensitive.
        let cs_hits = live_grep_workspace(&root, "Alpha", 10);
        assert_eq!(cs_hits.len(), 1);
        assert_eq!(cs_hits[0].line_number, 2);
        assert_eq!(cs_hits[0].col_number, 5);

        // Limit cap respected.
        let limited = live_grep_workspace(&root, "alpha", 2);
        assert_eq!(limited.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_excerpt_returns_window_and_rejects_binary() {
        let root = make_temp_workspace("preview");
        let file_path = root.join("sample.txt");
        fs::write(&file_path, "one\ntwo\nthree\nfour\nfive\nsix\n").expect("write sample");

        let excerpt = read_file_preview_excerpt(&file_path, 3, 1);
        assert_eq!(
            excerpt,
            vec![
                (2, "two".to_owned()),
                (3, "three".to_owned()),
                (4, "four".to_owned()),
            ]
        );

        let clamped = read_file_preview_excerpt(&file_path, 1, 2);
        assert_eq!(
            clamped,
            vec![
                (1, "one".to_owned()),
                (2, "two".to_owned()),
                (3, "three".to_owned()),
            ]
        );

        let bin_path = root.join("blob.bin");
        fs::write(&bin_path, b"abc\0def").expect("write bin");
        assert!(read_file_preview_excerpt(&bin_path, 1, 5).is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_buffer_word_completions_ranks_prefix_and_fuzzy_matches() {
        let code = r#"
            fn compute_layout_metrics(layout_width: usize) {
                let layout_height = layout_width * 2;
                let layout_width_copy = layout_width;
                let my_layout = layout_width + layout_height;
            }
        "#;

        let hits = extract_buffer_word_completions(code, "layout", 10);
        assert!(
            hits.first().is_some_and(|w| w.starts_with("layout")),
            "exact prefix match should rank first, got {hits:?}"
        );
        assert!(!hits.contains(&"layout".to_owned()));
        assert!(hits.contains(&"layout_width".to_owned()));
        assert!(hits.contains(&"compute_layout_metrics".to_owned()));

        let camel = extract_buffer_word_completions(code, "clm", 5);
        assert_eq!(
            camel.first().map(String::as_str),
            Some("compute_layout_metrics")
        );
    }

    #[test]
    fn picker_category_labels_are_non_empty() {
        let categories = [
            PickerCategory::Files,
            PickerCategory::LiveGrep,
            PickerCategory::Buffers,
            PickerCategory::Symbols,
            PickerCategory::GitChanged,
        ];
        for cat in categories {
            assert!(!cat.label().is_empty());
        }
    }
}
