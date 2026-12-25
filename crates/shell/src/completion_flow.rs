//! Client-side LSP completion cache, generation-stamped async flow control,
//! and deduplicating NSH [`EditorCompletionItem`] converters.
//!
//! This module coordinates low-latency completion sessions by:
//! - Reusing complete LSP completion responses across monotonic prefix
//!   refinements (`foo` -> `foob` -> `fooba`) on the same line within a bounded
//!   TTL ([`LspCompletionCache`]).
//! - Stamping every async completion request with a monotonically increasing
//!   generation and enforcing local/LSP time budgets so stale responses are
//!   discarded cleanly ([`CompletionFlowController`]).
//! - Converting local ranked rows and LSP items into NSH
//!   [`EditorCompletionItem`] values with client-side prefix/subsequence
//!   filtering and label deduplication ([`row_to_editor_item`],
//!   [`merge_ranked_and_lsp_items`]).

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ecclesia_typst::LspCompletionItem;
use nsh_base::editor::{
    EditorCompletionItem, EditorCompletionKind, EditorEdit, EditorPosition, EditorRange,
};
use nsh_core::element::SharedString;

/// Default time-to-live for cached client-side LSP completion entries.
pub const DEFAULT_LSP_CACHE_TTL: Duration = Duration::from_secs(12);

/// Default latency budget allocated to synchronous local completion providers.
pub const DEFAULT_LOCAL_BUDGET: Duration = Duration::from_millis(12);

/// Default latency budget allocated to asynchronous LSP completion requests.
pub const DEFAULT_LSP_BUDGET: Duration = Duration::from_millis(140);

/// Maximum number of document URIs retained simultaneously in [`LspCompletionCache`].
const MAX_CACHED_URIS: usize = 16;

/// Cached LSP `textDocument/completion` response for a single document URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedLspCompletionEntry {
    /// Document URI this completion list was fetched for.
    pub uri: String,
    /// Zero-based line number where the cached completion request originated.
    pub line: u32,
    /// Zero-based UTF-16 column where the completion stem started.
    pub stem_start_col: u32,
    /// Query prefix stem present when the server produced `items`.
    pub prefix_stem: String,
    /// Whether the language server flagged the completion list as incomplete.
    pub is_incomplete: bool,
    /// Completion items returned by the language server.
    pub items: Vec<LspCompletionItem>,
    /// Monotonic timestamp recorded when this entry was stored.
    pub cached_at: Instant,
}

/// Bounded per-URI client-side cache of recent LSP completion responses.
///
/// Retains at most 16 document URIs, evicting the oldest entry deterministically
/// when capacity is reached. Entries are reused only when a subsequent typing
/// query strictly refines the cached prefix on the same line without a trigger
/// character and within the caller's TTL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LspCompletionCache {
    entries: HashMap<String, CachedLspCompletionEntry>,
}

impl LspCompletionCache {
    /// Creates an empty completion cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of document URIs currently cached.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no cached entries are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Stores or replaces the latest LSP completion entry for `uri`.
    ///
    /// If inserting a new URI would exceed the 16-URI capacity cap, the oldest
    /// cached entry is evicted first.
    pub fn store(
        &mut self,
        uri: impl Into<String>,
        line: u32,
        stem_start_col: u32,
        prefix_stem: impl Into<String>,
        is_incomplete: bool,
        items: Vec<LspCompletionItem>,
    ) {
        let uri = uri.into();
        let prefix_stem = prefix_stem.into();
        if !self.entries.contains_key(&uri)
            && self.entries.len() >= MAX_CACHED_URIS
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by(|(ka, va), (kb, vb)| {
                    va.cached_at.cmp(&vb.cached_at).then_with(|| ka.cmp(kb))
                })
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }
        let entry = CachedLspCompletionEntry {
            uri: uri.clone(),
            line,
            stem_start_col,
            prefix_stem,
            is_incomplete,
            items,
            cached_at: Instant::now(),
        };
        self.entries.insert(uri, entry);
    }

    /// Looks up cached LSP completion items that can safely satisfy the current
    /// typing query without another server round-trip.
    ///
    /// Returns `Some(&[LspCompletionItem])` only when all of the following hold:
    /// 1. `trigger_char` is `None` (explicit triggers such as `.`, `#`, `@`, or `/`
    ///    always require a fresh server fetch).
    /// 2. A cached entry exists for `uri` on the exact same `line` and is marked
    ///    complete (`!entry.is_incomplete`).
    /// 3. The entry's age (`entry.cached_at.elapsed()`) is less than or equal to `ttl`.
    /// 4. The caret column satisfies `col >= entry.stem_start_col`, and
    ///    `current_query` is an ASCII-case-insensitive extension of `entry.prefix_stem`.
    #[must_use]
    pub fn lookup_reusable(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        current_query: &str,
        trigger_char: Option<&str>,
        ttl: Duration,
    ) -> Option<&[LspCompletionItem]> {
        if trigger_char.is_some() {
            return None;
        }
        let entry = self.entries.get(uri)?;
        if entry.line != line || entry.is_incomplete {
            return None;
        }
        if entry.cached_at.elapsed() > ttl {
            return None;
        }
        if col < entry.stem_start_col || current_query.len() < entry.prefix_stem.len() {
            return None;
        }
        if !starts_with_ignore_ascii_case(current_query, &entry.prefix_stem) {
            return None;
        }
        Some(&entry.items)
    }

    /// Removes any cached completion entry for `uri`.
    pub fn invalidate_uri(&mut self, uri: &str) {
        self.entries.remove(uri);
    }

    /// Clears all cached completion entries across every document URI.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Generation-stamped token identifying a single completion request lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CompletionTicket {
    /// Monotonically increasing generation assigned by [`CompletionFlowController`].
    pub generation: u64,
    /// Editor completion request identifier from NSH.
    pub request_id: u64,
}

/// Coordinates generation invalidation and time-budget checks for completion requests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompletionFlowController {
    generation: u64,
}

impl CompletionFlowController {
    /// Creates a new flow controller with no active request.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current monotonic generation counter.
    #[must_use]
    pub const fn current_generation(&self) -> u64 {
        self.generation
    }

    /// Starts a new completion request, invalidating every earlier in-flight
    /// ticket and returning the new [`CompletionTicket`] alongside its start
    /// timestamp.
    #[must_use]
    pub fn begin_request(&mut self, request_id: u64) -> (CompletionTicket, Instant) {
        self.advance_generation();
        let ticket = CompletionTicket {
            generation: self.generation,
            request_id,
        };
        (ticket, Instant::now())
    }

    /// Returns `true` if `ticket` still matches the controller's active generation.
    #[must_use]
    pub const fn is_current(&self, ticket: CompletionTicket) -> bool {
        self.generation != 0 && ticket.generation == self.generation
    }

    /// Computes the remaining time inside `budget` since `started`.
    ///
    /// Returns `None` once elapsed time is greater than or equal to `budget`.
    #[must_use]
    pub fn remaining_budget(started: Instant, budget: Duration) -> Option<Duration> {
        Self::remaining_budget_at(started, Instant::now(), budget)
    }

    /// Advances the generation counter to discard all in-flight completions
    /// (for example on editor blur, escape, or tab switch).
    pub fn cancel_pending(&mut self) {
        self.advance_generation();
    }

    fn advance_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
    }

    fn remaining_budget_at(started: Instant, now: Instant, budget: Duration) -> Option<Duration> {
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= budget {
            None
        } else {
            budget.checked_sub(elapsed)
        }
    }
}

/// Self-contained ranked completion row ready for conversion into an NSH
/// [`EditorCompletionItem`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedCompletionRow {
    /// Display label shown in the completion menu.
    pub label: String,
    /// Optional replacement text inserted when accepted (defaults to `label`).
    pub insert_text: Option<String>,
    /// Whether accepting this item should expand LSP snippet placeholders.
    pub is_snippet: bool,
    /// Semantic kind icon/badge for the completion item.
    pub kind: EditorCompletionKind,
    /// Optional short type, signature, or source detail shown beside `label`.
    pub detail: Option<String>,
    /// Optional plain-text or Markdown documentation preview.
    pub documentation: Option<String>,
    /// Ranking score where larger values indicate higher priority.
    pub score: u32,
}

/// Maps an LSP or local completion kind label to an NSH [`EditorCompletionKind`].
#[must_use]
pub fn map_lsp_completion_kind(kind: &str) -> EditorCompletionKind {
    match kind.trim().to_ascii_lowercase().as_str() {
        "method" => EditorCompletionKind::Method,
        "function" | "fn" | "math" => EditorCompletionKind::Function,
        "constructor" => EditorCompletionKind::Constructor,
        "field" => EditorCompletionKind::Field,
        "variable" | "var" => EditorCompletionKind::Variable,
        "class" => EditorCompletionKind::Class,
        "interface" => EditorCompletionKind::Interface,
        "module" | "pkg" => EditorCompletionKind::Module,
        "property" => EditorCompletionKind::Property,
        "unit" => EditorCompletionKind::Unit,
        "value" => EditorCompletionKind::Value,
        "enum" => EditorCompletionKind::Enum,
        "keyword" | "kw" | "rule" => EditorCompletionKind::Keyword,
        "snippet" | "snip" => EditorCompletionKind::Snippet,
        "color" => EditorCompletionKind::Color,
        "file" => EditorCompletionKind::File,
        "reference" => EditorCompletionKind::Reference,
        "folder" => EditorCompletionKind::Folder,
        "enummember" | "enum_member" => EditorCompletionKind::EnumMember,
        "constant" | "sym" => EditorCompletionKind::Constant,
        "struct" => EditorCompletionKind::Struct,
        "event" => EditorCompletionKind::Event,
        "operator" => EditorCompletionKind::Operator,
        "typeparameter" | "type_parameter" => EditorCompletionKind::TypeParameter,
        _ => EditorCompletionKind::Text,
    }
}

/// Converts a [`RankedCompletionRow`] into an NSH [`EditorCompletionItem`].
///
/// NSH's `EditorCompletionItem` triggers LSP snippet placeholder expansion when
/// `kind == Some(EditorCompletionKind::Snippet)`, so rows with `is_snippet`
/// enabled are mapped to [`EditorCompletionKind::Snippet`]. The row's `score`
/// is encoded into `sort_text` in inverted zero-padded order so higher-scored
/// rows sort ahead of lower-scored ties.
#[must_use]
pub fn row_to_editor_item(row: RankedCompletionRow) -> EditorCompletionItem {
    let sort_key = format!("{:010}_{}", u32::MAX - row.score, row.label);
    let mut item = EditorCompletionItem::new(row.label);
    item.kind = Some(if row.is_snippet {
        EditorCompletionKind::Snippet
    } else {
        row.kind
    });
    item.detail = row.detail.map(SharedString::from);
    item.documentation = row.documentation.map(SharedString::from);
    item.insert_text = row.insert_text.map(SharedString::from);
    item.sort_text = Some(SharedString::from(sort_key));
    item
}

/// Converts an [`LspCompletionItem`] into an NSH [`EditorCompletionItem`].
///
/// Items flagged with `is_snippet` are given [`EditorCompletionKind::Snippet`]
/// so NSH expands snippet tab stops on acceptance. Any server-supplied
/// `additional_text_edits` (such as auto-imports) are forwarded directly so NSH
/// applies them atomically with the completion in a single undo step.
#[must_use]
pub fn lsp_item_to_editor_item(lsp_item: &LspCompletionItem) -> EditorCompletionItem {
    let mut ci = EditorCompletionItem::new(shared_from_str(&lsp_item.label));
    ci.kind = Some(if lsp_item.is_snippet {
        EditorCompletionKind::Snippet
    } else {
        map_lsp_completion_kind(&lsp_item.kind)
    });
    ci.detail = lsp_item.detail.as_deref().map(shared_from_str);
    ci.documentation = lsp_item.documentation.as_deref().map(shared_from_str);
    if !lsp_item.insert_text.is_empty() && lsp_item.insert_text != lsp_item.label {
        ci.insert_text = Some(shared_from_str(&lsp_item.insert_text));
    }
    if !lsp_item.additional_text_edits.is_empty() {
        ci.additional_text_edits = Some(
            lsp_item
                .additional_text_edits
                .iter()
                .map(|edit| {
                    EditorEdit::new(
                        EditorRange::new(
                            EditorPosition::new(edit.start_line, edit.start_col),
                            EditorPosition::new(edit.end_line, edit.end_col),
                        ),
                        shared_from_str(&edit.new_text),
                    )
                })
                .collect(),
        );
    }
    ci
}

/// Merges locally ranked completion items with client-side filtered LSP items.
///
/// Preserves the order of `local` items (deduplicating by label), then filters
/// `lsp_items` against `query` using case-insensitive prefix matching first and
/// case-insensitive subsequence matching second. Any LSP item whose label
/// already appeared in `local` or earlier in `lsp_items` is skipped, and the
/// returned list is capped at `max_total`.
#[must_use]
pub fn merge_ranked_and_lsp_items(
    local: Vec<EditorCompletionItem>,
    lsp_items: &[LspCompletionItem],
    query: &str,
    max_total: usize,
) -> Vec<EditorCompletionItem> {
    if max_total == 0 {
        return Vec::new();
    }

    let capacity = max_total.min(local.len().saturating_add(lsp_items.len()));
    let mut merged = Vec::with_capacity(capacity);
    let mut seen: HashSet<SharedString> = HashSet::with_capacity(capacity);

    for item in local {
        if merged.len() >= max_total {
            return merged;
        }
        if seen.insert(item.label.clone()) {
            merged.push(item);
        }
    }

    if merged.len() >= max_total || lsp_items.is_empty() {
        return merged;
    }

    let mut prefix_matches: Vec<&LspCompletionItem> = Vec::new();
    let mut subsequence_matches: Vec<&LspCompletionItem> = Vec::new();

    for lsp_item in lsp_items {
        if seen.contains(lsp_item.label.as_str()) {
            continue;
        }
        match classify_query_match(&lsp_item.label, query) {
            Some(QueryMatchTier::Prefix) => prefix_matches.push(lsp_item),
            Some(QueryMatchTier::Subsequence) => subsequence_matches.push(lsp_item),
            None => {}
        }
    }

    for lsp_item in prefix_matches.into_iter().chain(subsequence_matches) {
        if merged.len() >= max_total {
            break;
        }
        let label = shared_from_str(&lsp_item.label);
        if seen.insert(label) {
            merged.push(lsp_item_to_editor_item(lsp_item));
        }
    }

    merged
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueryMatchTier {
    Prefix,
    Subsequence,
}

fn shared_from_str(text: &str) -> SharedString {
    SharedString::from(Arc::<str>::from(text))
}

fn starts_with_ignore_ascii_case(haystack: &str, prefix: &str) -> bool {
    let h = haystack.as_bytes();
    let p = prefix.as_bytes();
    h.len() >= p.len() && h[..p.len()].eq_ignore_ascii_case(p)
}

fn is_subsequence_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let mut needle_bytes = needle.as_bytes().iter();
    let Some(mut expected) = needle_bytes.next() else {
        return true;
    };
    for byte in haystack.as_bytes() {
        if byte.eq_ignore_ascii_case(expected) {
            match needle_bytes.next() {
                Some(next) => expected = next,
                None => return true,
            }
        }
    }
    false
}

fn classify_query_match(candidate: &str, query: &str) -> Option<QueryMatchTier> {
    if query.is_empty() {
        return Some(QueryMatchTier::Prefix);
    }
    if candidate.is_ascii() && query.is_ascii() {
        if starts_with_ignore_ascii_case(candidate, query) {
            return Some(QueryMatchTier::Prefix);
        }
        return is_subsequence_ignore_ascii_case(candidate, query)
            .then_some(QueryMatchTier::Subsequence);
    }
    let cand_lower = candidate.to_lowercase();
    let query_lower = query.to_lowercase();
    if cand_lower.starts_with(&query_lower) {
        return Some(QueryMatchTier::Prefix);
    }
    let mut needle_chars = query_lower.chars();
    let Some(mut expected) = needle_chars.next() else {
        return Some(QueryMatchTier::Prefix);
    };
    for ch in cand_lower.chars() {
        if ch == expected {
            match needle_chars.next() {
                Some(next) => expected = next,
                None => return Some(QueryMatchTier::Subsequence),
            }
        }
    }
    None
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CachedLspCompletionEntry>();
    assert_send_sync::<LspCompletionCache>();
    assert_send_sync::<CompletionTicket>();
    assert_send_sync::<CompletionFlowController>();
    assert_send_sync::<RankedCompletionRow>();
};

#[cfg(test)]
mod tests {
    use super::*;

    fn make_lsp_item(label: &str, kind: &str) -> LspCompletionItem {
        LspCompletionItem {
            label: label.to_owned(),
            kind: kind.to_owned(),
            detail: Some(format!("detail:{label}")),
            documentation: None,
            insert_text: label.to_owned(),
            is_snippet: false,
            additional_text_edits: Vec::new(),
        }
    }

    #[test]
    fn lsp_cache_hits_on_monotonic_prefix_refinement() {
        let mut cache = LspCompletionCache::new();
        let uri = "file:///paper.typ";
        let items = vec![
            make_lsp_item("foobar", "Function"),
            make_lsp_item("foobaz", "Function"),
        ];

        cache.store(uri, 10, 4, "foo", false, items);
        assert_eq!(cache.len(), 1);
        assert!(!cache.is_empty());

        let hit_exact = cache.lookup_reusable(uri, 10, 7, "foo", None, DEFAULT_LSP_CACHE_TTL);
        assert_eq!(hit_exact.map(<[LspCompletionItem]>::len), Some(2));

        let hit_refined_1 = cache.lookup_reusable(uri, 10, 8, "foob", None, DEFAULT_LSP_CACHE_TTL);
        assert_eq!(hit_refined_1.map(<[LspCompletionItem]>::len), Some(2));

        let hit_refined_2 = cache.lookup_reusable(uri, 10, 9, "FOOBA", None, DEFAULT_LSP_CACHE_TTL);
        assert_eq!(hit_refined_2.map(<[LspCompletionItem]>::len), Some(2));
    }

    #[test]
    fn lsp_cache_misses_on_incomplete_trigger_line_backspace_or_expired_ttl() {
        let mut cache = LspCompletionCache::new();
        let uri = "file:///paper.typ";

        // Incomplete response must never be reused.
        cache.store(
            uri,
            5,
            2,
            "foo",
            true,
            vec![make_lsp_item("foobar", "Function")],
        );
        assert!(
            cache
                .lookup_reusable(uri, 5, 6, "foob", None, DEFAULT_LSP_CACHE_TTL)
                .is_none(),
            "incomplete LSP completion list must force a fresh fetch"
        );

        // Store a complete entry for subsequent invalidation checks.
        cache.store(
            uri,
            5,
            2,
            "foo",
            false,
            vec![make_lsp_item("foobar", "Function")],
        );

        // Any trigger character must bypass cache.
        for trigger in [".", "#", "@", "/"] {
            assert!(
                cache
                    .lookup_reusable(uri, 5, 6, "foob", Some(trigger), DEFAULT_LSP_CACHE_TTL)
                    .is_none(),
                "trigger char {trigger:?} must bypass cache"
            );
        }

        // Different line must miss.
        assert!(
            cache
                .lookup_reusable(uri, 6, 6, "foob", None, DEFAULT_LSP_CACHE_TTL)
                .is_none(),
            "different line must miss cache"
        );

        // Backspaced shorter query or column before stem_start_col must miss.
        assert!(
            cache
                .lookup_reusable(uri, 5, 4, "fo", None, DEFAULT_LSP_CACHE_TTL)
                .is_none(),
            "shorter backspaced query must miss cache"
        );
        assert!(
            cache
                .lookup_reusable(uri, 5, 1, "foob", None, DEFAULT_LSP_CACHE_TTL)
                .is_none(),
            "column left of stem_start_col must miss cache"
        );

        // Non-matching prefix on the same line must miss.
        assert!(
            cache
                .lookup_reusable(uri, 5, 6, "barz", None, DEFAULT_LSP_CACHE_TTL)
                .is_none(),
            "unrelated query stem must miss cache"
        );

        // Expired TTL must miss.
        if let Some(expired_at) = Instant::now().checked_sub(Duration::from_secs(30)) {
            if let Some(entry) = cache.entries.get_mut(uri) {
                entry.cached_at = expired_at;
            }
            assert!(
                cache
                    .lookup_reusable(uri, 5, 6, "foob", None, DEFAULT_LSP_CACHE_TTL)
                    .is_none(),
                "entry older than TTL must miss cache"
            );
        } else {
            std::thread::sleep(Duration::from_millis(2));
            assert!(
                cache
                    .lookup_reusable(uri, 5, 6, "foob", None, Duration::from_nanos(1))
                    .is_none(),
                "entry older than TTL must miss cache"
            );
        }

        // Explicit invalidation and clear.
        cache.store(
            uri,
            5,
            2,
            "foo",
            false,
            vec![make_lsp_item("foobar", "Function")],
        );
        cache.invalidate_uri(uri);
        assert!(cache.is_empty());

        cache.store(uri, 5, 2, "foo", false, Vec::new());
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn lsp_cache_enforces_sixteen_uri_capacity_cap() {
        let mut cache = LspCompletionCache::new();
        for idx in 0..24_u32 {
            let uri = format!("file:///doc_{idx:02}.typ");
            cache.store(uri, 0, 0, "fig", false, Vec::new());
            assert!(
                cache.len() <= MAX_CACHED_URIS,
                "cache exceeded capacity cap at insertion {idx}"
            );
        }
        assert_eq!(cache.len(), MAX_CACHED_URIS);
    }

    #[test]
    fn flow_controller_generation_invalidation_and_time_budget() {
        let mut flow = CompletionFlowController::new();
        let synthetic_zero = CompletionTicket {
            generation: 0,
            request_id: 1,
        };
        assert!(
            !flow.is_current(synthetic_zero),
            "fresh controller must reject zero-generation synthetic ticket"
        );

        let (t1, start1) = flow.begin_request(101);
        assert_eq!(t1.request_id, 101);
        assert!(t1.generation >= 1);
        assert!(flow.is_current(t1));

        let (t2, _) = flow.begin_request(102);
        assert!(t2.generation > t1.generation);
        assert!(
            !flow.is_current(t1),
            "new request must invalidate prior ticket"
        );
        assert!(flow.is_current(t2));

        flow.cancel_pending();
        assert!(
            !flow.is_current(t2),
            "cancel_pending must invalidate active ticket"
        );
        assert!(flow.current_generation() > t2.generation);

        // Budget boundary checks via deterministic timestamps.
        let half = start1 + Duration::from_millis(6);
        assert_eq!(
            CompletionFlowController::remaining_budget_at(start1, half, DEFAULT_LOCAL_BUDGET),
            Some(Duration::from_millis(6))
        );
        let exact = start1 + DEFAULT_LSP_BUDGET;
        assert_eq!(
            CompletionFlowController::remaining_budget_at(start1, exact, DEFAULT_LSP_BUDGET),
            None
        );
        let over = start1 + DEFAULT_LSP_BUDGET + Duration::from_millis(1);
        assert_eq!(
            CompletionFlowController::remaining_budget_at(start1, over, DEFAULT_LSP_BUDGET),
            None
        );
        assert_eq!(
            CompletionFlowController::remaining_budget(Instant::now(), Duration::ZERO),
            None
        );
    }

    #[test]
    fn row_to_editor_item_maps_fields_snippets_and_score_ordering() {
        let high = row_to_editor_item(RankedCompletionRow {
            label: "figure".to_owned(),
            insert_text: Some("figure($1, caption: [$2])".to_owned()),
            is_snippet: true,
            kind: EditorCompletionKind::Function,
            detail: Some("typst::model".to_owned()),
            documentation: Some("Displays a figure.".to_owned()),
            score: 900,
        });
        assert_eq!(high.label.as_str(), "figure");
        assert_eq!(high.kind, Some(EditorCompletionKind::Snippet));
        assert_eq!(
            high.insert_text.as_deref(),
            Some("figure($1, caption: [$2])")
        );
        assert_eq!(high.detail.as_deref(), Some("typst::model"));
        assert_eq!(high.documentation.as_deref(), Some("Displays a figure."));

        let low = row_to_editor_item(RankedCompletionRow {
            label: "align".to_owned(),
            insert_text: None,
            is_snippet: false,
            kind: EditorCompletionKind::Function,
            detail: None,
            documentation: None,
            score: 100,
        });
        assert_eq!(low.kind, Some(EditorCompletionKind::Function));
        assert!(high.sort_text.is_some());
        assert!(low.sort_text.is_some());
        assert!(
            high.sort_text.as_deref() < low.sort_text.as_deref(),
            "higher score must produce lexicographically smaller sort_text"
        );
    }

    #[test]
    fn merge_ranked_and_lsp_items_filters_deduplicates_and_caps() {
        let local = vec![
            EditorCompletionItem::new("foobar"),
            EditorCompletionItem::new("foobar"), // duplicate in local
        ];

        let mut snippet_lsp = make_lsp_item("foobaz", "Function");
        snippet_lsp.insert_text = "foobaz($1)".to_owned();
        snippet_lsp.is_snippet = true;

        let lsp_items = vec![
            make_lsp_item("foobar", "Function"),           // duplicates local
            make_lsp_item("my_foo_bar_extra", "Variable"), // subsequence match for "foob"
            snippet_lsp,                                   // prefix match for "foob"
            make_lsp_item("foob_tail", "Constant"),        // prefix match for "foob"
            make_lsp_item("unrelated", "Keyword"),         // non-match
            make_lsp_item("foobaz", "Function"),           // duplicate in lsp_items
        ];

        let merged = merge_ranked_and_lsp_items(local.clone(), &lsp_items, "foob", 10);
        let labels: Vec<&str> = merged.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["foobar", "foobaz", "foob_tail", "my_foo_bar_extra"],
            "local comes first, then LSP prefix matches, then LSP subsequence matches, deduplicated"
        );

        let foobaz = &merged[1];
        assert_eq!(foobaz.kind, Some(EditorCompletionKind::Snippet));
        assert_eq!(foobaz.insert_text.as_deref(), Some("foobaz($1)"));

        // Verify max_total cap is strictly respected.
        let capped = merge_ranked_and_lsp_items(local, &lsp_items, "foob", 2);
        let capped_labels: Vec<&str> = capped.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(capped_labels, vec!["foobar", "foobaz"]);

        // Zero cap always returns empty.
        assert!(merge_ranked_and_lsp_items(Vec::new(), &lsp_items, "foob", 0).is_empty());
    }

    #[test]
    fn lsp_item_to_editor_item_preserves_additional_text_edits() {
        let plain = make_lsp_item("heading", "Function");
        let plain_editor = lsp_item_to_editor_item(&plain);
        assert!(plain_editor.additional_text_edits.is_none());

        let mut with_import = make_lsp_item("cetz_canvas", "Function");
        with_import
            .additional_text_edits
            .push(ecclesia_typst::LspTextEdit {
                start_line: 0,
                start_col: 0,
                end_line: 0,
                end_col: 0,
                new_text: "#import \"@preview/cetz:0.3.4\": canvas\n".to_owned(),
            });
        let editor_item = lsp_item_to_editor_item(&with_import);
        let edits = editor_item
            .additional_text_edits
            .expect("additional_text_edits should be forwarded");
        assert_eq!(edits.len(), 1);
        assert_eq!(
            edits[0].range,
            EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 0))
        );
        assert_eq!(
            edits[0].text.as_str(),
            "#import \"@preview/cetz:0.3.4\": canvas\n"
        );
    }
}
