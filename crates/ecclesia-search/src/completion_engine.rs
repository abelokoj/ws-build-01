//! Context-aware local code completion engine for Ecclesia Editor.
//!
//! Provides three cohesive subsystems built entirely on the Rust standard library
//! and [`crate::fuzzy_picker::fuzzy_score_match`]:
//!
//! - **Incremental per-buffer token indexing** ([`BufferTokenIndex`], [`WorkspaceTokenPool`]):
//!   FNV-1a change detection for O(1) unchanged refreshes, sorted deduplicated line lists for
//!   O(log k) proximity lookups, and bounded memory on huge files.
//! - **Weighted `0..=1000` ensemble ranker & session LRU recency** ([`CompletionSourceKind`],
//!   [`CompletionCandidate`], [`CompletionRecencyCache`], [`ensemble_completion_score`]):
//!   Combines exact/fuzzy prefix matching, bounded Damerau-Levenshtein transposition fallback,
//!   cursor line proximity, session recency/frequency, and source priority.
//! - **Context-aware multi-source collector** ([`PathCompletionContext`],
//!   [`extract_path_context_at_cursor`], [`complete_filesystem_paths`],
//!   [`language_completion_keywords`], [`builtin_language_snippets`],
//!   [`LocalCompletionQuery`], [`collect_local_completions`]):
//!   Detects quoted and Markdown filesystem paths, merges active-buffer, sibling-tab, snippet,
//!   and keyword completions, deduplicates, and ranks deterministically.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::fuzzy_picker::fuzzy_score_match;

/// FNV-1a 64-bit offset basis.
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a 64-bit prime multiplier.
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

/// File size threshold (512 KiB) above which token indexing enforces strict unique-token capping.
const LARGE_FILE_BYTE_THRESHOLD: usize = 512 * 1024;

/// Maximum number of unique identifier tokens retained per [`BufferTokenIndex`].
const MAX_UNIQUE_TOKENS: usize = 8_000;

/// Maximum number of recorded line numbers per token to bound memory on huge repetitive files.
const MAX_LINES_PER_TOKEN: usize = 512;

/// Maximum number of entries retained in [`CompletionRecencyCache`].
const RECENCY_MAX_ENTRIES: usize = 128;

/// Maximum sibling tokens pulled from open tabs during local completion collection.
const MAX_SIBLING_POOL_TOKENS: usize = 4_000;

/// Minimum multiset character overlap percentage required for Stage 2 typo fallback.
const TYPO_MIN_OVERLAP_PERCENT: usize = 55;

/// Computes a deterministic 64-bit FNV-1a hash over `bytes`.
#[must_use]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

// ============================================================================
// D2: Incremental Per-Buffer Token Index & Workspace Token Pool
// ============================================================================

/// Incremental per-buffer identifier index with FNV-1a change skipping and O(log k)
/// cursor line proximity queries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BufferTokenIndex {
    content_hash: u64,
    initialized: bool,
    tokens: HashMap<String, Vec<u32>>,
}

impl BufferTokenIndex {
    /// Creates an empty [`BufferTokenIndex`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a [`BufferTokenIndex`] by scanning `source` for identifier tokens of length `>= 2`.
    ///
    /// Files larger than 512 KiB are guarded cleanly by capping indexed entries at 8,000 unique
    /// tokens.
    #[must_use]
    pub fn from_source(source: &str) -> Self {
        let mut index = Self::default();
        index.refresh_if_changed(source);
        index
    }

    /// Rebuilds the index only when the 64-bit FNV-1a hash of `source` differs from the
    /// previously indexed content.
    ///
    /// Returns `true` if the index was rebuilt, or `false` if `source` was unchanged.
    pub fn refresh_if_changed(&mut self, source: &str) -> bool {
        let hash = fnv1a_64(source.as_bytes());
        if self.initialized && self.content_hash == hash {
            return false;
        }

        self.content_hash = hash;
        self.initialized = true;
        self.tokens.clear();

        let is_large_file = source.len() > LARGE_FILE_BYTE_THRESHOLD;

        for (line_idx, line) in source.lines().enumerate() {
            let line_num = u32::try_from(line_idx).unwrap_or(u32::MAX);
            let mut token_start: Option<usize> = None;
            let mut token_chars = 0usize;

            for (byte_idx, ch) in line.char_indices() {
                let is_ident_continue = ch.is_alphanumeric() || ch == '_';
                match (token_start, is_ident_continue) {
                    (None, true) if ch.is_alphabetic() || ch == '_' => {
                        token_start = Some(byte_idx);
                        token_chars = 1;
                    }
                    (Some(_), true) => {
                        token_chars += 1;
                    }
                    (Some(start), false) => {
                        if token_chars >= 2 {
                            self.record_token(&line[start..byte_idx], line_num);
                        }
                        token_start = None;
                        token_chars = 0;
                    }
                    _ => {}
                }
            }

            if let Some(start) = token_start
                && token_chars >= 2
            {
                self.record_token(&line[start..], line_num);
            }

            if is_large_file && self.tokens.len() >= MAX_UNIQUE_TOKENS {
                break;
            }
        }

        true
    }

    /// Inserts or appends a 0-based line occurrence while maintaining sorted, deduplicated
    /// line vectors and respecting [`MAX_UNIQUE_TOKENS`].
    fn record_token(&mut self, token: &str, line_num: u32) {
        if let Some(lines) = self.tokens.get_mut(token) {
            if lines.last().copied() != Some(line_num) && lines.len() < MAX_LINES_PER_TOKEN {
                lines.push(line_num);
            }
        } else if self.tokens.len() < MAX_UNIQUE_TOKENS {
            self.tokens.insert(token.to_string(), vec![line_num]);
        }
    }

    /// Computes the exact minimum line distance between `cursor_line` and any occurrence of
    /// `token` in O(log k) time via binary search over sorted line numbers.
    ///
    /// Returns `None` if `token` is not present in this index.
    #[must_use]
    pub fn nearest_line_distance(&self, token: &str, cursor_line: u32) -> Option<u32> {
        let lines = self.tokens.get(token)?;
        if lines.is_empty() {
            return None;
        }

        match lines.binary_search(&cursor_line) {
            Ok(_) => Some(0),
            Err(insert_idx) => {
                let before_dist = insert_idx
                    .checked_sub(1)
                    .and_then(|idx| lines.get(idx))
                    .map(|&line| cursor_line.saturating_sub(line));
                let after_dist = lines
                    .get(insert_idx)
                    .map(|&line| line.saturating_sub(cursor_line));
                match (before_dist, after_dist) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            }
        }
    }

    /// Iterates over all indexed `(token, sorted_line_numbers)` entries.
    pub fn iter_tokens(&self) -> impl Iterator<Item = (&str, &[u32])> {
        self.tokens
            .iter()
            .map(|(token, lines)| (token.as_str(), lines.as_slice()))
    }

    /// Returns the number of unique indexed tokens.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// Returns `true` if no tokens are currently indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}

/// Cross-buffer token pool caching one [`BufferTokenIndex`] per open tab ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceTokenPool {
    tabs: HashMap<u64, BufferTokenIndex>,
}

impl WorkspaceTokenPool {
    /// Creates an empty [`WorkspaceTokenPool`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates or creates the token index for `tab_id` when `source` has changed.
    ///
    /// Returns `true` if the tab's index was rebuilt, or `false` if its content hash matched.
    pub fn update_tab(&mut self, tab_id: u64, source: &str) -> bool {
        self.tabs
            .entry(tab_id)
            .or_default()
            .refresh_if_changed(source)
    }

    /// Removes the cached token index for a closed tab.
    pub fn remove_tab(&mut self, tab_id: u64) {
        self.tabs.remove(&tab_id);
    }

    /// Returns the cached [`BufferTokenIndex`] for `tab_id`, if present.
    #[must_use]
    pub fn get_tab(&self, tab_id: u64) -> Option<&BufferTokenIndex> {
        self.tabs.get(&tab_id)
    }

    /// Collects deduplicated tokens across all open tabs other than `active_tab_id`,
    /// deterministically ordered and capped at `max_tokens`.
    #[must_use]
    pub fn sibling_tokens(&self, active_tab_id: Option<u64>, max_tokens: usize) -> Vec<String> {
        if max_tokens == 0 || self.tabs.is_empty() {
            return Vec::new();
        }

        let mut unique = BTreeSet::new();
        for (&tab_id, index) in &self.tabs {
            if Some(tab_id) == active_tab_id {
                continue;
            }
            for (token, _) in index.iter_tokens() {
                unique.insert(token);
            }
        }

        unique
            .into_iter()
            .take(max_tokens)
            .map(str::to_string)
            .collect()
    }
}

// ============================================================================
// D1: Weighted 0..=1000 Ensemble Ranker & Session LRU Recency
// ============================================================================

/// Source category for a completion candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionSourceKind {
    /// Completion returned by a Language Server Protocol (LSP) backend.
    Lsp,
    /// Filesystem path entry relative to the active document or workspace.
    Path,
    /// Built-in or user-defined snippet with tabstops.
    Snippet,
    /// Identifier extracted from the active editor buffer.
    Buffer,
    /// Identifier extracted from another open tab in the workspace.
    OpenTab,
    /// Curated keyword for the active document language.
    Keyword,
}

impl CompletionSourceKind {
    /// Returns a concise human-readable label describing the completion source.
    #[must_use]
    pub const fn detail_label(self) -> &'static str {
        match self {
            Self::Lsp => "LSP",
            Self::Path => "Path",
            Self::Snippet => "Snippet",
            Self::Buffer => "Buffer",
            Self::OpenTab => "Open Tab",
            Self::Keyword => "Keyword",
        }
    }

    /// Returns the static source priority weight added to the ensemble score.
    #[must_use]
    pub const fn base_priority(self) -> u32 {
        match self {
            Self::Lsp => 90,
            Self::Path => 95,
            Self::Snippet => 80,
            Self::Buffer => 70,
            Self::OpenTab => 50,
            Self::Keyword => 45,
        }
    }
}

/// Ranked completion item ready for display and insertion in the editor popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionCandidate {
    /// Display label and primary matching target.
    pub label: String,
    /// Optional replacement text (uses `label` when `None`).
    pub insert_text: Option<String>,
    /// Whether `insert_text` contains snippet tabstop placeholders (e.g. `$1`, `${1:default}`).
    pub is_snippet: bool,
    /// Origin source category of this candidate.
    pub source: CompletionSourceKind,
    /// Optional short detail badge shown beside `label`.
    pub detail: Option<String>,
    /// Optional extended documentation or snippet preview.
    pub documentation: Option<String>,
    /// Minimum 0-based line distance from the cursor in the active buffer, when applicable.
    pub line_distance: Option<u32>,
    /// Final ensemble relevance score clamped to `0..=1000`.
    pub score: u32,
}

/// Entry metadata tracked per accepted completion label in [`CompletionRecencyCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RecencyEntry {
    accept_seq: u64,
    accept_count: u32,
}

/// Bounded session LRU cache (`max_entries = 128`) tracking recently accepted completion labels
/// to boost repeat selections.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompletionRecencyCache {
    seq: u64,
    entries: HashMap<String, RecencyEntry>,
}

impl CompletionRecencyCache {
    /// Creates an empty [`CompletionRecencyCache`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that the user accepted `label`, updating its recency timestamp and frequency count.
    ///
    /// Evicts the least-recently-accepted entry when the cache reaches 128 entries.
    pub fn record_acceptance(&mut self, label: &str) {
        if label.is_empty() {
            return;
        }

        let key = label.to_lowercase();
        self.seq = self.seq.saturating_add(1);
        let current_seq = self.seq;

        if let Some(entry) = self.entries.get_mut(&key) {
            entry.accept_seq = current_seq;
            entry.accept_count = entry.accept_count.saturating_add(1);
            return;
        }

        if self.entries.len() >= RECENCY_MAX_ENTRIES {
            let oldest_key = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.accept_seq)
                .map(|(k, _)| k.clone());
            if let Some(evict) = oldest_key {
                self.entries.remove(&evict);
            }
        }

        self.entries.insert(
            key,
            RecencyEntry {
                accept_seq: current_seq,
                accept_count: 1,
            },
        );
    }

    /// Returns a recency and frequency bonus in `0..=160` for `label`.
    ///
    /// Recent acceptances decay smoothly with age while repeat acceptances add up to `+40`.
    #[must_use]
    pub fn bonus_for(&self, label: &str) -> u32 {
        if label.is_empty() {
            return 0;
        }

        let key = label.to_lowercase();
        let Some(entry) = self.entries.get(&key) else {
            return 0;
        };

        let age = self.seq.saturating_sub(entry.accept_seq);
        let age_u32 = u32::try_from(age.min(1_000)).unwrap_or(1_000);
        // Smooth hyperbolic decay in `0..=120`: age 0 -> 120, age 1 -> 101, age 4 -> 68, age 20 -> 25.
        let recency_part = 1_920u32 / 16u32.saturating_add(age_u32.saturating_mul(3));
        // Frequency boost in `5..=40` capping at 8 acceptances.
        let freq_part = entry.accept_count.min(8).saturating_mul(5);
        recency_part.saturating_add(freq_part).min(160)
    }

    /// Returns the number of tracked entries currently in the session cache.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no acceptances have been recorded yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Bounded Optimal String Alignment (Damerau-Levenshtein with adjacent transpositions).
///
/// Returns `Some(distance)` if the edit distance between `a` and `b` is at most `max_dist`,
/// or `None` otherwise.
#[must_use]
fn damerau_levenshtein_bounded(a: &[char], b: &[char], max_dist: usize) -> Option<usize> {
    let m = a.len();
    let n = b.len();
    if m.abs_diff(n) > max_dist {
        return None;
    }
    if m == 0 {
        return (n <= max_dist).then_some(n);
    }
    if n == 0 {
        return (m <= max_dist).then_some(m);
    }

    let mut prev2 = vec![0usize; n + 1];
    let mut prev1: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];

    for i in 1..=m {
        curr[0] = i;
        let mut row_min = curr[0];

        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (prev1[j] + 1).min(curr[j - 1] + 1).min(prev1[j - 1] + cost);

            if i >= 2 && j >= 2 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(prev2[j - 2] + 1);
            }

            curr[j] = best;
            row_min = row_min.min(best);
        }

        // A valid adjacent transposition on row `i + 1` reads `prev2[j - 2] + 1`, so `row_min`
        // on row `i` can temporarily be `max_dist + 1`. Only abort strictly above that.
        if row_min > max_dist + 1 {
            return None;
        }

        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }

    let dist = prev1[n];
    (dist <= max_dist).then_some(dist)
}

/// Counts 1-to-1 multiset character overlap between `query` and `target`.
#[must_use]
fn multiset_overlap(query: &[char], target: &[char]) -> usize {
    let mut remaining: Vec<char> = target.to_vec();
    let mut matched = 0usize;
    for &ch in query {
        if let Some(pos) = remaining.iter().position(|&cand| cand == ch) {
            remaining.swap_remove(pos);
            matched += 1;
        }
    }
    matched
}

/// Evaluates Stage 2 typo-tolerant Damerau-Levenshtein matching when Stage 1 misses.
///
/// Compares `query_lower` against `candidate_lower` and relevant prefixes of `candidate_lower`,
/// requiring at least 55% character overlap to suppress unrelated noise.
#[must_use]
fn score_typo_fallback(query_lower: &[char], candidate_lower: &[char]) -> Option<u32> {
    let q_len = query_lower.len();
    let c_len = candidate_lower.len();
    if q_len < 3 || c_len < 2 {
        return None;
    }

    let max_dist = if q_len <= 4 { 1 } else { 2 };

    // Test full candidate plus candidate prefixes around `q_len` so typo prefixes match
    // longer identifiers (e.g. `fiboancci` -> `fibonacci_sequence`).
    let mut slice_lens: Vec<usize> = Vec::with_capacity(4);
    slice_lens.push(c_len);
    if c_len > q_len {
        slice_lens.push(q_len);
        let plus_one = (q_len + 1).min(c_len);
        if plus_one != c_len {
            slice_lens.push(plus_one);
        }
        if q_len >= 4 {
            slice_lens.push(q_len - 1);
        }
    }

    let mut best_match: Option<(usize, bool, usize)> = None;
    for target_len in slice_lens {
        let target = &candidate_lower[..target_len];
        let Some(dist) = damerau_levenshtein_bounded(query_lower, target, max_dist) else {
            continue;
        };

        let overlap = multiset_overlap(query_lower, target);
        let denom = q_len.max(target_len).max(1);
        if overlap.saturating_mul(100) < TYPO_MIN_OVERLAP_PERCENT.saturating_mul(denom) {
            continue;
        }

        let is_full = target_len == c_len;
        let replace = match best_match {
            None => true,
            Some((best_dist, best_full, _)) => {
                dist < best_dist || (dist == best_dist && is_full && !best_full)
            }
        };
        if replace {
            best_match = Some((dist, is_full, target_len));
        }
    }

    let (dist, is_full, _) = best_match?;
    let base = match dist {
        0 => 250u32,
        1 => 210u32,
        _ => 145u32,
    };
    let full_bonus = if is_full { 25u32 } else { 0u32 };
    let extra_chars = c_len.saturating_sub(q_len);
    let len_penalty = u32::try_from(extra_chars.min(30)).unwrap_or(30);
    Some(base.saturating_add(full_bonus).saturating_sub(len_penalty))
}

/// Computes a weighted ensemble relevance score in `0..=1000` for `candidate` against `query`.
///
/// Combines:
/// - **Text match score**: exact-case prefix (`560..=680`), case-insensitive prefix (`500..=620`),
///   word-boundary / subsequence [`fuzzy_score_match`] (`260..=520`), or bounded
///   Damerau-Levenshtein transposition fallback (`115..=250`) for queries of length `>= 3`.
/// - **Cursor line proximity bonus (`0..=140`)**: `140 / (1 + line_distance / 8)`.
/// - **Session recency bonus (`0..=160`)**: supplied by [`CompletionRecencyCache`].
/// - **Source priority weight (`0..=95`)**: [`CompletionSourceKind::base_priority`].
///
/// Returns `None` if `candidate` is empty or does not match `query`.
#[must_use]
pub fn ensemble_completion_score(
    query: &str,
    candidate: &str,
    source: CompletionSourceKind,
    line_distance: Option<u32>,
    recency_bonus: u32,
) -> Option<u32> {
    if candidate.is_empty() {
        return None;
    }

    let proximity_bonus = line_distance.map_or(0, |d| 140 / (1 + d / 8));
    let recency = recency_bonus.min(160);
    let source_weight = source.base_priority();

    if query.is_empty() {
        let empty_score = source_weight
            .saturating_mul(4)
            .saturating_add(proximity_bonus)
            .saturating_add(recency)
            .min(1_000);
        return Some(empty_score);
    }

    let q_chars = query.chars().count();
    let c_chars = candidate.chars().count().max(1);
    let coverage_bonus = u32::try_from(
        (u64::try_from(q_chars).unwrap_or(0).saturating_mul(120))
            / u64::try_from(c_chars).unwrap_or(1),
    )
    .unwrap_or(120)
    .min(120);

    // Stage 1: Exact-case prefix, case-insensitive prefix, or subsequence fuzzy match.
    let text_score = if candidate.starts_with(query) {
        Some(560u32.saturating_add(coverage_bonus))
    } else {
        let query_lower_str = query.to_lowercase();
        let candidate_lower_str = candidate.to_lowercase();

        if candidate_lower_str.starts_with(&query_lower_str) {
            Some(500u32.saturating_add(coverage_bonus))
        } else if let Some((raw_fuzzy, _)) = fuzzy_score_match(query, candidate) {
            let max_expected = i32::try_from(q_chars.saturating_mul(56))
                .unwrap_or(i32::MAX)
                .max(1);
            let clamped = raw_fuzzy.clamp(0, max_expected);
            let clamped_u64 = u64::try_from(clamped).unwrap_or(0);
            let max_u64 = u64::try_from(max_expected).unwrap_or(1);
            let normalized = u32::try_from(clamped_u64.saturating_mul(260) / max_u64).unwrap_or(0);
            Some(260u32.saturating_add(normalized.min(260)))
        } else {
            // Stage 2: Typo-tolerant Damerau-Levenshtein fallback (queries of length >= 3).
            let q_lower: Vec<char> = query_lower_str.chars().collect();
            let c_lower: Vec<char> = candidate_lower_str.chars().collect();
            score_typo_fallback(&q_lower, &c_lower)
        }
    }?;

    let total = text_score
        .saturating_add(proximity_bonus)
        .saturating_add(recency)
        .saturating_add(source_weight)
        .min(1_000);
    Some(total)
}

// ============================================================================
// D3: Context-Aware Multi-Source Local Completion Collector
// ============================================================================

/// Parsed filesystem path completion context extracted at the cursor position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathCompletionContext {
    /// Directory prefix ending with a path separator (e.g. `"./"`, `"assets/"`, `"../src/"`).
    pub dir_prefix: String,
    /// Trailing partial file or directory name after the final separator (may be empty).
    pub file_query: String,
    /// Full path token typed from the opening delimiter up to the cursor.
    pub full_token: String,
}

/// Converts a 0-based UTF-16 column offset on `line` into a valid UTF-8 byte offset.
#[must_use]
fn utf16_col_to_byte_offset(line: &str, col_utf16: u32) -> usize {
    let mut utf16_pos = 0u32;
    for (byte_idx, ch) in line.char_indices() {
        if utf16_pos >= col_utf16 {
            return byte_idx;
        }
        let step = u32::try_from(ch.len_utf16()).unwrap_or(1);
        utf16_pos = utf16_pos.saturating_add(step);
    }
    line.len()
}

/// Returns `true` if `prev` can immediately precede an opening single-quoted string literal
/// (excluding apostrophes in contractions like `don't` and Rust lifetimes like `&'a` or `<'a>`).
#[must_use]
fn can_open_single_quote(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(ch) => {
            ch.is_whitespace() || matches!(ch, '(' | '[' | '{' | ',' | '=' | ':' | ';' | '+' | '!')
        }
    }
}

/// Extracts the inner path token if `before_cursor` ends inside an open `"..."`, `'...'`,
/// or Markdown `](...)` construct.
#[must_use]
fn find_open_path_token(before_cursor: &str) -> Option<&str> {
    let mut active_quote: Option<(char, usize)> = None;
    let mut escaped = false;
    let mut prev_char: Option<char> = None;

    for (byte_idx, ch) in before_cursor.char_indices() {
        if let Some((quote_ch, _)) = active_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                // Only treat `\` as escaping a quote or another backslash so raw Windows
                // paths like `"src\ui\foo` remain inside the quote cleanly.
                let next_ch = before_cursor[byte_idx + 1..].chars().next();
                if matches!(next_ch, Some(n) if n == quote_ch || n == '\\') {
                    escaped = true;
                }
            } else if ch == quote_ch {
                active_quote = None;
            }
        } else if ch == '"' {
            active_quote = Some(('"', byte_idx + 1));
        } else if ch == '\'' && can_open_single_quote(prev_char) {
            active_quote = Some(('\'', byte_idx + 1));
        }
        prev_char = Some(ch);
    }

    if let Some((_, content_start)) = active_quote {
        return Some(&before_cursor[content_start..]);
    }

    // Check Markdown link/image syntax: `[label](path/to/file` or `![alt](assets/img`.
    if let Some(md_idx) = before_cursor.rfind("](") {
        let after = &before_cursor[md_idx + 2..];
        if !after.contains(')') {
            let trimmed = after.strip_prefix('<').unwrap_or(after);
            return Some(trimmed);
        }
    }

    None
}

/// Detects whether the cursor at `col_utf16` on `line_text` is inside a quoted string (`"..."`
/// or `'...'`) or Markdown link (`](...)`) containing a filesystem path.
///
/// Requires a path separator (`/` or `\`) or a relative `./` / `../` prefix, and ignores
/// web URL schemes (`http://`, `https://`, `mailto:`, `data:`).
#[must_use]
pub fn extract_path_context_at_cursor(
    line_text: &str,
    col_utf16: u32,
) -> Option<PathCompletionContext> {
    let cursor_byte = utf16_col_to_byte_offset(line_text, col_utf16);
    let before = &line_text[..cursor_byte];
    let raw_token = find_open_path_token(before)?;

    let lower = raw_token.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("data:")
    {
        return None;
    }

    let has_path_marker = raw_token.contains('/')
        || raw_token.contains('\\')
        || raw_token.starts_with("./")
        || raw_token.starts_with("../");
    if !has_path_marker {
        return None;
    }

    let sep_idx = raw_token.rfind(['/', '\\'])?;
    let dir_prefix = raw_token[..=sep_idx].to_string();
    let file_query = raw_token[sep_idx + 1..].to_string();

    Some(PathCompletionContext {
        dir_prefix,
        file_query,
        full_token: raw_token.to_string(),
    })
}

/// Resolves `dir_prefix` safely against `base_dir` (falling back to `workspace_root`).
#[must_use]
fn resolve_completion_dir(
    dir_prefix: &str,
    base_dir: &Path,
    workspace_root: Option<&Path>,
) -> Option<PathBuf> {
    let normalized = dir_prefix.replace('\\', "/");

    if let Some(root_rel) = normalized.strip_prefix('/') {
        if let Some(root) = workspace_root {
            let candidate = root.join(root_rel);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
        let abs = PathBuf::from(&normalized);
        return abs.is_dir().then_some(abs);
    }

    let primary = base_dir.join(&normalized);
    if primary.is_dir() {
        return Some(primary);
    }

    if let Some(root) = workspace_root {
        let fallback = root.join(&normalized);
        if fallback.is_dir() {
            return Some(fallback);
        }
    }

    None
}

/// Lists and ranks filesystem entries matching `ctx` relative to `base_dir` (falling back to
/// `workspace_root` when `base_dir` does not contain `ctx.dir_prefix`).
///
/// Hidden dotfiles (including `.git`) as well as `target` and `node_modules` are skipped unless
/// `ctx.file_query` explicitly starts with `.`. Directory entries are formatted with a trailing
/// `/`, and all matches are scored via [`ensemble_completion_score`].
#[must_use]
pub fn complete_filesystem_paths(
    ctx: &PathCompletionContext,
    base_dir: &Path,
    workspace_root: Option<&Path>,
    max_results: usize,
) -> Vec<CompletionCandidate> {
    if max_results == 0 {
        return Vec::new();
    }

    let Some(target_dir) = resolve_completion_dir(&ctx.dir_prefix, base_dir, workspace_root) else {
        return Vec::new();
    };

    let Ok(entries) = fs::read_dir(&target_dir) else {
        return Vec::new();
    };

    let show_hidden = ctx.file_query.starts_with('.');
    let mut results = Vec::new();

    for entry in entries.flatten() {
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            continue;
        };

        if name.starts_with('.') && !show_hidden {
            continue;
        }
        if matches!(name, "target" | "node_modules") && !show_hidden {
            continue;
        }

        let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
        let label = if is_dir {
            format!("{name}/")
        } else {
            name.to_string()
        };

        let Some(score) =
            ensemble_completion_score(&ctx.file_query, &label, CompletionSourceKind::Path, None, 0)
        else {
            continue;
        };

        let detail = if is_dir { "Directory" } else { "File" };
        results.push(CompletionCandidate {
            label,
            insert_text: None,
            is_snippet: false,
            source: CompletionSourceKind::Path,
            detail: Some(detail.to_string()),
            documentation: None,
            line_distance: None,
            score,
        });
    }

    results.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.label.len().cmp(&b.label.len()))
            .then_with(|| a.label.cmp(&b.label))
    });
    results.truncate(max_results);
    results
}

/// Returns curated fast-completion keywords for the specified language identifier.
#[must_use]
pub fn language_completion_keywords(lang: &str) -> &'static [&'static str] {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while", "Option", "Result", "Some",
            "None", "Ok", "Err", "String", "Vec", "HashMap", "HashSet", "Box", "Arc",
        ],
        "python" | "py" => &[
            "and",
            "as",
            "assert",
            "async",
            "await",
            "break",
            "case",
            "class",
            "continue",
            "def",
            "del",
            "elif",
            "else",
            "except",
            "False",
            "finally",
            "for",
            "from",
            "global",
            "if",
            "import",
            "in",
            "is",
            "lambda",
            "match",
            "None",
            "nonlocal",
            "not",
            "or",
            "pass",
            "raise",
            "return",
            "self",
            "True",
            "try",
            "while",
            "with",
            "yield",
            "print",
            "len",
            "range",
            "enumerate",
            "isinstance",
        ],
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" => &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "debugger",
            "default",
            "delete",
            "do",
            "else",
            "enum",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "implements",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "new",
            "null",
            "of",
            "private",
            "protected",
            "public",
            "readonly",
            "return",
            "static",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "var",
            "void",
            "while",
            "yield",
        ],
        "typst" | "typ" => &[
            "let",
            "set",
            "show",
            "import",
            "include",
            "if",
            "else",
            "for",
            "in",
            "while",
            "break",
            "continue",
            "return",
            "and",
            "or",
            "not",
            "none",
            "auto",
            "true",
            "false",
            "context",
            "heading",
            "figure",
            "table",
            "grid",
            "image",
            "align",
            "block",
            "box",
            "stack",
            "columns",
            "page",
            "par",
            "text",
            "emph",
            "strong",
            "raw",
            "cite",
            "bibliography",
            "outline",
            "footnote",
            "rect",
            "circle",
            "line",
            "polygon",
            "place",
            "pad",
            "scale",
            "rotate",
            "math",
        ],
        "markdown" | "md" => &[
            "NOTE",
            "TIP",
            "IMPORTANT",
            "WARNING",
            "CAUTION",
            "TODO",
            "FIXME",
            "summary",
            "details",
        ],
        "css" | "scss" => &[
            "display",
            "flex",
            "grid",
            "position",
            "relative",
            "absolute",
            "fixed",
            "sticky",
            "margin",
            "padding",
            "border",
            "border-radius",
            "background",
            "background-color",
            "color",
            "font-family",
            "font-size",
            "font-weight",
            "line-height",
            "width",
            "height",
            "max-width",
            "min-height",
            "overflow",
            "opacity",
            "z-index",
            "transition",
            "transform",
            "animation",
            "box-shadow",
            "justify-content",
            "align-items",
            "gap",
            "cursor",
            "pointer-events",
            "@media",
            "@keyframes",
            "@import",
            "@layer",
            "!important",
        ],
        "html" | "htm" | "xml" => &[
            "html", "head", "body", "div", "span", "section", "article", "header", "footer", "nav",
            "main", "aside", "h1", "h2", "h3", "p", "a", "img", "ul", "ol", "li", "table", "thead",
            "tbody", "tr", "th", "td", "form", "input", "button", "label", "select", "option",
            "textarea", "script", "style", "link", "meta", "title", "class", "id", "href", "src",
            "alt",
        ],
        "go" | "golang" => &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "fallthrough",
            "for",
            "func",
            "go",
            "goto",
            "if",
            "import",
            "interface",
            "map",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "type",
            "var",
            "nil",
            "true",
            "false",
            "iota",
            "error",
            "string",
            "int",
            "bool",
            "byte",
            "rune",
            "make",
            "append",
            "len",
            "cap",
            "panic",
            "recover",
        ],
        "c" | "cpp" | "c++" | "cc" | "cxx" | "h" | "hpp" => &[
            "auto",
            "bool",
            "break",
            "case",
            "catch",
            "char",
            "class",
            "const",
            "constexpr",
            "continue",
            "default",
            "delete",
            "do",
            "double",
            "else",
            "enum",
            "explicit",
            "extern",
            "false",
            "float",
            "for",
            "friend",
            "goto",
            "if",
            "inline",
            "int",
            "long",
            "namespace",
            "new",
            "noexcept",
            "nullptr",
            "operator",
            "override",
            "private",
            "protected",
            "public",
            "return",
            "short",
            "signed",
            "sizeof",
            "static",
            "struct",
            "switch",
            "template",
            "this",
            "throw",
            "true",
            "try",
            "typedef",
            "typename",
            "union",
            "unsigned",
            "using",
            "virtual",
            "void",
            "volatile",
            "while",
            "#include",
            "#define",
            "#ifdef",
            "#ifndef",
            "#endif",
        ],
        "sql" => &[
            "SELECT",
            "FROM",
            "WHERE",
            "INSERT",
            "INTO",
            "VALUES",
            "UPDATE",
            "SET",
            "DELETE",
            "CREATE",
            "TABLE",
            "ALTER",
            "DROP",
            "INDEX",
            "VIEW",
            "JOIN",
            "INNER",
            "LEFT",
            "RIGHT",
            "FULL",
            "OUTER",
            "ON",
            "GROUP",
            "BY",
            "HAVING",
            "ORDER",
            "ASC",
            "DESC",
            "LIMIT",
            "OFFSET",
            "DISTINCT",
            "AS",
            "AND",
            "OR",
            "NOT",
            "IN",
            "IS",
            "NULL",
            "LIKE",
            "BETWEEN",
            "EXISTS",
            "CASE",
            "WHEN",
            "THEN",
            "ELSE",
            "END",
            "UNION",
            "ALL",
            "WITH",
            "COUNT",
            "SUM",
            "AVG",
            "MIN",
            "MAX",
            "PRIMARY",
            "KEY",
            "FOREIGN",
            "REFERENCES",
            "UNIQUE",
            "DEFAULT",
            "BEGIN",
            "COMMIT",
            "ROLLBACK",
        ],
        "bash" | "sh" | "zsh" | "shell" => &[
            "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until",
            "case", "esac", "function", "return", "local", "export", "readonly", "declare",
            "unset", "shift", "exit", "break", "continue", "echo", "printf", "read", "test", "set",
            "source", "trap", "true", "false",
        ],
        _ => &[],
    }
}

/// Returns built-in language snippets as `(trigger, body_with_tabstops, detail)` tuples.
#[must_use]
pub fn builtin_language_snippets(
    lang: &str,
) -> &'static [(&'static str, &'static str, &'static str)] {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => &[
            (
                "fn",
                "fn ${1:name}(${2:params}) -> ${3:()} {\n    $0\n}",
                "Function definition",
            ),
            (
                "pubfn",
                "pub fn ${1:name}(${2:params}) -> ${3:()} {\n    $0\n}",
                "Public function definition",
            ),
            (
                "test",
                "#[test]\nfn ${1:test_name}() {\n    $0\n}",
                "Unit test function",
            ),
            (
                "struct",
                "#[derive(Debug, Clone)]\npub struct ${1:Name} {\n    $0\n}",
                "Struct definition",
            ),
            (
                "enum",
                "#[derive(Debug, Clone, PartialEq, Eq)]\npub enum ${1:Name} {\n    $0\n}",
                "Enum definition",
            ),
            ("impl", "impl ${1:Type} {\n    $0\n}", "Impl block"),
            (
                "match",
                "match ${1:expr} {\n    ${2:pattern} => $0,\n}",
                "Match expression",
            ),
            (
                "println",
                "println!(\"${1:{}}\", ${2:value});$0",
                "Print formatted line",
            ),
        ],
        "python" | "py" => &[
            (
                "def",
                "def ${1:name}(${2:args}):\n    ${0:pass}",
                "Function definition",
            ),
            (
                "class",
                "class ${1:Name}:\n    def __init__(self${2:, args}):\n        ${0:pass}",
                "Class definition",
            ),
            (
                "ifmain",
                "if __name__ == \"__main__\":\n    ${0:main()}",
                "Main entry guard",
            ),
            (
                "for",
                "for ${1:item} in ${2:iterable}:\n    ${0:pass}",
                "For loop",
            ),
            (
                "try",
                "try:\n    ${1:pass}\nexcept ${2:Exception} as ${3:err}:\n    ${0:raise}",
                "Try/except block",
            ),
            (
                "pytest",
                "def test_${1:behavior}():\n    assert ${0:True}",
                "Pytest unit test",
            ),
        ],
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" => &[
            (
                "fn",
                "function ${1:name}(${2:params}) {\n  $0\n}",
                "Function declaration",
            ),
            (
                "afn",
                "const ${1:name} = (${2:params}) => {\n  $0\n};",
                "Arrow function",
            ),
            (
                "imp",
                "import { ${2:name} } from \"${1:module}\";$0",
                "ES module import",
            ),
            (
                "useEffect",
                "useEffect(() => {\n  $0\n}, [${1:deps}]);",
                "React useEffect hook",
            ),
            ("log", "console.log(${1:value});$0", "Console log"),
        ],
        "markdown" | "md" => &[
            ("callout", "> [!${1:NOTE}]\n> $0", "GitHub alert callout"),
            (
                "table",
                "| ${1:Column 1} | ${2:Column 2} |\n| --- | --- |\n| ${3:Value 1} | $0 |",
                "Markdown table",
            ),
            ("code", "```${1:rust}\n$0\n```", "Fenced code block"),
            ("math", "$$\n$0\n$$", "Display math block"),
            ("link", "[${1:label}](${2:https://})$0", "Markdown link"),
            ("task", "- [ ] ${1:Task item}$0", "Checklist task item"),
        ],
        "html" | "htm" | "xml" => &[
            ("tag", "<${1:div}>$2</$1>$0", "Mirrored HTML/XML tag"),
            (
                "div",
                "<div class=\"${1:container}\">\n  $0\n</div>",
                "Div container",
            ),
            ("a", "<a href=\"${1:#}\">${2:link}</a>$0", "Anchor link"),
        ],
        "typst" | "typ" => &[
            (
                "figure",
                "#figure(\n  ${1:image(\"path.png\")},\n  caption: [${2:Caption}],\n) <${3:fig:label}>$0",
                "Typst figure with caption",
            ),
            (
                "table",
                "#table(\n  columns: ${1:2},\n  [${2:Header 1}], [${3:Header 2}],\n  [${4:Cell 1}], [$0],\n)",
                "Typst table",
            ),
            (
                "grid",
                "#grid(\n  columns: (${1:1fr, 1fr}),\n  gutter: ${2:1em},\n  [${3:Left}],\n  [$0],\n)",
                "Typst grid layout",
            ),
            (
                "let",
                "#let ${1:name}(${2:body}) = {\n  $0\n}",
                "Typst function or binding",
            ),
            (
                "show",
                "#show ${1:heading}: ${2:it} => {\n  $0\n}",
                "Typst show rule",
            ),
            (
                "env",
                "#block(inset: ${1:8pt}, radius: ${2:4pt})[\n  $0\n]",
                "Typst styled block environment",
            ),
        ],
        _ => &[],
    }
}

/// Parameters supplied to [`collect_local_completions`].
#[derive(Debug, Clone)]
pub struct LocalCompletionQuery<'a> {
    /// Partial identifier or token typed by the user.
    pub query: &'a str,
    /// Full text of the cursor line for path-context detection.
    pub line_text: &'a str,
    /// Zero-based cursor line index in the active buffer.
    pub cursor_line: u32,
    /// Zero-based cursor column in UTF-16 code units.
    pub cursor_col_utf16: u32,
    /// Active document language identifier (e.g. `"rust"`, `"python"`, `"typst"`).
    pub language: &'a str,
    /// Active tab identifier excluded when querying sibling open-tab tokens.
    pub active_tab_id: Option<u64>,
    /// Directory containing the active document, if backed by a file on disk.
    pub active_doc_dir: Option<&'a Path>,
    /// Active workspace root directory, if available.
    pub workspace_root: Option<&'a Path>,
    /// Maximum number of ranked candidates to return.
    pub max_results: usize,
}

/// Inserts `candidate` into `best`, deduplicating by `(label, is_snippet)` and keeping the
/// highest-scoring entry.
fn insert_best_candidate(
    best: &mut HashMap<(String, bool), CompletionCandidate>,
    candidate: CompletionCandidate,
) {
    use std::collections::hash_map::Entry;
    let key = (candidate.label.clone(), candidate.is_snippet);
    match best.entry(key) {
        Entry::Occupied(mut occupied) => {
            let existing = occupied.get();
            if candidate.score > existing.score
                || (candidate.score == existing.score
                    && candidate.source.base_priority() > existing.source.base_priority())
            {
                occupied.insert(candidate);
            }
        }
        Entry::Vacant(vacant) => {
            vacant.insert(candidate);
        }
    }
}

/// Collects, deduplicates, and ranks local completions across filesystem paths, the active
/// buffer token index, sibling open tabs, built-in language snippets, and language keywords.
///
/// When the cursor is inside a quoted or Markdown filesystem path context, filesystem path
/// completions take immediate priority.
#[must_use]
pub fn collect_local_completions(
    req: &LocalCompletionQuery<'_>,
    active_index: &BufferTokenIndex,
    pool: &WorkspaceTokenPool,
    recency: &CompletionRecencyCache,
) -> Vec<CompletionCandidate> {
    if req.max_results == 0 {
        return Vec::new();
    }

    // Prioritize filesystem path completions when the cursor is inside a path context.
    if let Some(path_ctx) = extract_path_context_at_cursor(req.line_text, req.cursor_col_utf16)
        && let Some(base_dir) = req.active_doc_dir.or(req.workspace_root)
    {
        return complete_filesystem_paths(&path_ctx, base_dir, req.workspace_root, req.max_results);
    }

    let mut best: HashMap<(String, bool), CompletionCandidate> = HashMap::new();

    // 1. Active buffer tokens with exact O(log k) cursor line proximity.
    for (token, _) in active_index.iter_tokens() {
        if !req.query.is_empty() && token == req.query {
            continue;
        }
        let line_distance = active_index.nearest_line_distance(token, req.cursor_line);
        let recency_bonus = recency.bonus_for(token);
        if let Some(score) = ensemble_completion_score(
            req.query,
            token,
            CompletionSourceKind::Buffer,
            line_distance,
            recency_bonus,
        ) {
            insert_best_candidate(
                &mut best,
                CompletionCandidate {
                    label: token.to_string(),
                    insert_text: None,
                    is_snippet: false,
                    source: CompletionSourceKind::Buffer,
                    detail: Some(CompletionSourceKind::Buffer.detail_label().to_string()),
                    documentation: None,
                    line_distance,
                    score,
                },
            );
        }
    }

    // 2. Sibling open-tab tokens from the workspace pool.
    for token in pool.sibling_tokens(req.active_tab_id, MAX_SIBLING_POOL_TOKENS) {
        if !req.query.is_empty() && token == req.query {
            continue;
        }
        let recency_bonus = recency.bonus_for(&token);
        if let Some(score) = ensemble_completion_score(
            req.query,
            &token,
            CompletionSourceKind::OpenTab,
            None,
            recency_bonus,
        ) {
            insert_best_candidate(
                &mut best,
                CompletionCandidate {
                    label: token,
                    insert_text: None,
                    is_snippet: false,
                    source: CompletionSourceKind::OpenTab,
                    detail: Some(CompletionSourceKind::OpenTab.detail_label().to_string()),
                    documentation: None,
                    line_distance: None,
                    score,
                },
            );
        }
    }

    // 3. Built-in language snippets (exact trigger match stays eligible for snippet expansion).
    for &(trigger, body, detail) in builtin_language_snippets(req.language) {
        let recency_bonus = recency.bonus_for(trigger);
        if let Some(score) = ensemble_completion_score(
            req.query,
            trigger,
            CompletionSourceKind::Snippet,
            None,
            recency_bonus,
        ) {
            insert_best_candidate(
                &mut best,
                CompletionCandidate {
                    label: trigger.to_string(),
                    insert_text: Some(body.to_string()),
                    is_snippet: true,
                    source: CompletionSourceKind::Snippet,
                    detail: Some(detail.to_string()),
                    documentation: Some(body.to_string()),
                    line_distance: None,
                    score,
                },
            );
        }
    }

    // 4. Language keywords.
    for &keyword in language_completion_keywords(req.language) {
        if !req.query.is_empty() && keyword == req.query {
            continue;
        }
        let recency_bonus = recency.bonus_for(keyword);
        if let Some(score) = ensemble_completion_score(
            req.query,
            keyword,
            CompletionSourceKind::Keyword,
            None,
            recency_bonus,
        ) {
            insert_best_candidate(
                &mut best,
                CompletionCandidate {
                    label: keyword.to_string(),
                    insert_text: None,
                    is_snippet: false,
                    source: CompletionSourceKind::Keyword,
                    detail: Some(CompletionSourceKind::Keyword.detail_label().to_string()),
                    documentation: None,
                    line_distance: None,
                    score,
                },
            );
        }
    }

    let mut results: Vec<CompletionCandidate> = best.into_values().collect();
    results.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.label.len().cmp(&b.label.len()))
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| b.is_snippet.cmp(&a.is_snippet))
    });
    results.truncate(req.max_results);
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_{prefix}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn buffer_token_index_hash_skip_and_exact_nearest_line_distance() {
        let source = "\
fn alpha_handler() {
    let beta_item = 1;
    let beta_item = beta_item + 2;
}
// filler 4
// filler 5
// filler 6
// filler 7
// filler 8
// filler 9
fn alpha_handler_again() {
    let gamma_val = alpha_handler();
}
";
        let mut index = BufferTokenIndex::from_source(source);
        assert!(!index.is_empty());
        assert!(index.len() >= 4);

        // Identical source is an O(1) hash no-op.
        assert!(!index.refresh_if_changed(source));

        // Exact line distance via binary search over sorted deduplicated lines.
        // `alpha_handler` occurs on lines 0 and 11.
        assert_eq!(index.nearest_line_distance("alpha_handler", 0), Some(0));
        assert_eq!(index.nearest_line_distance("alpha_handler", 3), Some(3));
        assert_eq!(index.nearest_line_distance("alpha_handler", 9), Some(2));
        assert_eq!(index.nearest_line_distance("alpha_handler", 11), Some(0));
        assert_eq!(index.nearest_line_distance("alpha_handler", 20), Some(9));
        assert_eq!(index.nearest_line_distance("nonexistent_ident", 5), None);

        // Modified source triggers rebuild.
        let modified = format!("{source}\nlet delta_new = 42;\n");
        assert!(index.refresh_if_changed(&modified));
        assert!(index.nearest_line_distance("delta_new", 13).is_some());
        assert!(!index.refresh_if_changed(&modified));
    }

    #[test]
    fn buffer_token_index_caps_huge_files() {
        let mut huge = String::with_capacity(600 * 1024);
        for i in 0..12_000usize {
            let _ = writeln!(
                huge,
                "let huge_ident_{i:05} = {i}; // padding_padding_padding"
            );
        }
        assert!(huge.len() > LARGE_FILE_BYTE_THRESHOLD);

        let index = BufferTokenIndex::from_source(&huge);
        assert!(index.len() <= MAX_UNIQUE_TOKENS);
        assert!(!index.is_empty());
    }

    #[test]
    fn proximity_bonus_outranks_distant_identical_prefix_matches() {
        let mut lines = String::new();
        lines.push_str("let cache_entry_distant = 1;\n");
        for _ in 0..220 {
            lines.push_str("// spacer\n");
        }
        lines.push_str("let cache_entry_nearby = 2;\n");
        lines.push_str("let x = cache_e\n");

        let index = BufferTokenIndex::from_source(&lines);
        let pool = WorkspaceTokenPool::new();
        let recency = CompletionRecencyCache::new();
        let req = LocalCompletionQuery {
            query: "cache_e",
            line_text: "let x = cache_e",
            cursor_line: 222,
            cursor_col_utf16: 15,
            language: "rust",
            active_tab_id: Some(1),
            active_doc_dir: None,
            workspace_root: None,
            max_results: 10,
        };

        let results = collect_local_completions(&req, &index, &pool, &recency);
        assert!(results.len() >= 2);
        assert_eq!(results[0].label, "cache_entry_nearby");
        assert_eq!(results[1].label, "cache_entry_distant");
        assert!(results[0].score > results[1].score);
    }

    #[test]
    fn recency_lru_boosts_previously_accepted_completion_to_first() {
        let source = "\
let render_frame_alpha = 1;
let render_frame_omega = 2;
";
        let index = BufferTokenIndex::from_source(source);
        let pool = WorkspaceTokenPool::new();
        let mut recency = CompletionRecencyCache::new();

        // Without recency, `render_frame_alpha` ties on score and wins lexicographically.
        let req = LocalCompletionQuery {
            query: "render_f",
            line_text: "render_f",
            cursor_line: 0,
            cursor_col_utf16: 8,
            language: "rust",
            active_tab_id: Some(1),
            active_doc_dir: None,
            workspace_root: None,
            max_results: 10,
        };
        let before = collect_local_completions(&req, &index, &pool, &recency);
        assert_eq!(before[0].label, "render_frame_alpha");

        // Accepting `render_frame_omega` promotes it to #1.
        recency.record_acceptance("render_frame_omega");
        assert!(recency.bonus_for("render_frame_omega") >= 100);
        let after = collect_local_completions(&req, &index, &pool, &recency);
        assert_eq!(after[0].label, "render_frame_omega");
        assert!(after[0].score > after[1].score);

        // Verify LRU capacity bound of 128 entries.
        for i in 0..160usize {
            recency.record_acceptance(&format!("item_{i}"));
        }
        assert_eq!(recency.len(), RECENCY_MAX_ENTRIES);
        assert_eq!(recency.bonus_for("render_frame_omega"), 0);
        assert!(recency.bonus_for("item_159") > recency.bonus_for("item_100"));
    }

    #[test]
    fn typo_tolerant_transposition_matching_and_noise_rejection() {
        // Adjacent transpositions (Stage 2 fallback).
        let fib = ensemble_completion_score(
            "fiboancci",
            "fibonacci",
            CompletionSourceKind::Buffer,
            Some(2),
            0,
        );
        assert!(
            fib.is_some(),
            "expected transposition match for fiboancci -> fibonacci"
        );

        let prt =
            ensemble_completion_score("pritnln", "println", CompletionSourceKind::Snippet, None, 0);
        assert!(
            prt.is_some(),
            "expected transposition match for pritnln -> println"
        );

        // Subsequence / word-boundary fuzzy matches (Stage 1).
        let cour = ensemble_completion_score(
            "cour",
            "colour_space",
            CompletionSourceKind::Buffer,
            None,
            0,
        );
        assert!(
            cour.is_some(),
            "expected fuzzy match for cour -> colour_space"
        );

        let flgr =
            ensemble_completion_score("flgr", "flag_group", CompletionSourceKind::Buffer, None, 0);
        assert!(
            flgr.is_some(),
            "expected fuzzy match for flgr -> flag_group"
        );

        // Exact prefix must outscore typo fallback cleanly.
        let exact_fib = ensemble_completion_score(
            "fibon",
            "fibonacci",
            CompletionSourceKind::Buffer,
            Some(2),
            0,
        )
        .expect("exact prefix score");
        assert!(exact_fib > fib.expect("typo score"));

        // Unrelated noise must be rejected cleanly.
        assert_eq!(
            ensemble_completion_score("zzzzz", "fibonacci", CompletionSourceKind::Buffer, None, 0),
            None
        );
        assert_eq!(
            ensemble_completion_score(
                "qwerty",
                "colour_space",
                CompletionSourceKind::Buffer,
                None,
                0
            ),
            None
        );
        assert_eq!(
            ensemble_completion_score("xyz", "println", CompletionSourceKind::Buffer, None, 0),
            None
        );
    }

    #[test]
    fn smart_filesystem_path_completion_on_temp_dir() {
        let root = make_unique_temp_dir("path_completion");
        let assets = root.join("assets");
        let nested = assets.join("icons");
        let git_dir = root.join(".git");
        let target_dir = root.join("target");
        fs::create_dir_all(&nested).expect("create assets/icons");
        fs::create_dir_all(&git_dir).expect("create .git");
        fs::create_dir_all(&target_dir).expect("create target");
        fs::write(root.join("README.md"), "# Hello").expect("write readme");
        fs::write(assets.join("logo.svg"), "<svg/>").expect("write logo");
        fs::write(assets.join("banner.png"), "png").expect("write banner");

        // 1. Relative `./` inside quotes lists visible entries and trailing `/` on subdirs,
        // skipping `.git` and `target`.
        let line1 = r#"let p = "./";"#;
        let ctx1 = extract_path_context_at_cursor(line1, 11).expect("path ctx for ./");
        assert_eq!(ctx1.dir_prefix, "./");
        assert_eq!(ctx1.file_query, "");
        let hits1 = complete_filesystem_paths(&ctx1, &root, Some(&root), 20);
        let labels1: Vec<&str> = hits1.iter().map(|c| c.label.as_str()).collect();
        assert!(labels1.contains(&"assets/"));
        assert!(labels1.contains(&"README.md"));
        assert!(!labels1.contains(&".git/"));
        assert!(!labels1.contains(&"target/"));

        // 2. Explicit `.` prefix reveals `.git/`.
        let line_hidden = r#"let p = "./.";"#;
        let ctx_hidden = extract_path_context_at_cursor(line_hidden, 12).expect("hidden ctx");
        let hits_hidden = complete_filesystem_paths(&ctx_hidden, &root, Some(&root), 20);
        assert!(hits_hidden.iter().any(|c| c.label == ".git/"));

        // 3. Markdown `](assets/lo` prioritizes path completion via `collect_local_completions`.
        let md_line = "![Logo](assets/lo)";
        let req = LocalCompletionQuery {
            query: "lo",
            line_text: md_line,
            cursor_line: 0,
            cursor_col_utf16: 17,
            language: "markdown",
            active_tab_id: Some(1),
            active_doc_dir: Some(&root),
            workspace_root: Some(&root),
            max_results: 10,
        };
        let hits_md = collect_local_completions(
            &req,
            &BufferTokenIndex::new(),
            &WorkspaceTokenPool::new(),
            &CompletionRecencyCache::new(),
        );
        assert_eq!(hits_md.first().map(|c| c.label.as_str()), Some("logo.svg"));
        assert_eq!(
            hits_md.first().map(|c| c.source),
            Some(CompletionSourceKind::Path)
        );

        // 4. Rust lifetime earlier on the line does not confuse double-quoted path detection.
        let rust_line = r#"fn load<'a>(s: &'a str) { let p = "assets/ic"; }"#;
        let ctx_rust = extract_path_context_at_cursor(rust_line, 44).expect("rust line path ctx");
        assert_eq!(ctx_rust.dir_prefix, "assets/");
        assert_eq!(ctx_rust.file_query, "ic");
        let hits_rust = complete_filesystem_paths(&ctx_rust, &root, Some(&root), 10);
        assert_eq!(hits_rust.first().map(|c| c.label.as_str()), Some("icons/"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn workspace_token_pool_keywords_and_builtin_snippets() {
        let mut pool = WorkspaceTokenPool::new();
        assert!(pool.update_tab(1, "let active_only_token = 1;"));
        assert!(!pool.update_tab(1, "let active_only_token = 1;"));
        assert!(pool.update_tab(2, "fn shared_workspace_symbol() {}"));
        assert!(pool.update_tab(
            3,
            "let shared_workspace_symbol = 0; let other_tab_value = 9;"
        ));

        assert!(pool.get_tab(2).is_some());
        let siblings = pool.sibling_tokens(Some(1), 100);
        assert!(siblings.contains(&"shared_workspace_symbol".to_string()));
        assert!(siblings.contains(&"other_tab_value".to_string()));
        assert!(!siblings.contains(&"active_only_token".to_string()));

        // Language keywords and mirrored HTML snippet check.
        assert!(language_completion_keywords("rust").contains(&"match"));
        assert!(language_completion_keywords("typst").contains(&"figure"));
        assert!(language_completion_keywords("sql").contains(&"SELECT"));

        let html_snippets = builtin_language_snippets("html");
        assert!(
            html_snippets
                .iter()
                .any(|(trig, body, _)| *trig == "tag" && *body == "<${1:div}>$2</$1>$0")
        );

        // Unified local collection merges sibling tabs, snippets, and keywords cleanly.
        let active_index = BufferTokenIndex::from_source("let local_var = 1;");
        let req = LocalCompletionQuery {
            query: "shared_work",
            line_text: "shared_work",
            cursor_line: 0,
            cursor_col_utf16: 11,
            language: "rust",
            active_tab_id: Some(1),
            active_doc_dir: None,
            workspace_root: None,
            max_results: 10,
        };
        let results =
            collect_local_completions(&req, &active_index, &pool, &CompletionRecencyCache::new());
        assert_eq!(
            results.first().map(|c| c.label.as_str()),
            Some("shared_workspace_symbol")
        );
        assert_eq!(
            results.first().map(|c| c.source),
            Some(CompletionSourceKind::OpenTab)
        );

        // Snippet expansion remains selectable even on exact trigger match (`pubfn`).
        let snippet_req = LocalCompletionQuery {
            query: "pubfn",
            line_text: "pubfn",
            cursor_line: 0,
            cursor_col_utf16: 5,
            language: "rust",
            active_tab_id: Some(1),
            active_doc_dir: None,
            workspace_root: None,
            max_results: 10,
        };
        let snippet_hits = collect_local_completions(
            &snippet_req,
            &active_index,
            &pool,
            &CompletionRecencyCache::new(),
        );
        assert!(
            snippet_hits
                .iter()
                .any(|c| c.label == "pubfn" && c.is_snippet && c.insert_text.is_some())
        );

        pool.remove_tab(2);
        assert!(pool.get_tab(2).is_none());
    }
}
