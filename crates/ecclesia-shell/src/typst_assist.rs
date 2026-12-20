//! VS Code-style Typst Autocomplete, Package Registry, and Command Documentation Popup.
//!
//! Merges live completion and documentation sources into one ranked, keyboard-navigable popup:
//! 1. Offline-first + live-syncing Typst Universe (`@preview`) and `@local` package completions
//!    with inline version-picker mode when the caret is inside a package import string literal,
//! 2. Live `tinymist lsp` completions (distinguishing `"lsp:snip"` vs `"lsp"`),
//! 3. Context-aware `TypstSnippets` / `typst-math` + workspace `.code-snippets` via
//!    [`ecclesia_typst::match_typst_snippets`] (with `@`-Greek strictly scoped to math mode),
//! 4. Workspace bibliography citations (`@bibkey` from `.bib` / Hayagriva `.yml`),
//! 5. Ecclesia's instant offline Typst command catalog (`ecclesia_typst::complete_typst_prefix`),
//!
//! plus live Tinymist Periscope SVG hover previews and interactive package version chips in the
//! right documentation pane.

#![forbid(unsafe_code)]

use std::collections::HashSet;

use ecclesia_typst::{
    BibEntry, LspCompletionItem, LspHoverInfo, OwnedTypstSnippet, PackageCompletionCandidate,
    PackageImportContext, TypstCursorContext, TypstDocEntry, complete_typst_prefix,
    match_typst_snippets, search_typst_packages, typst_command_catalog,
    typst_universe_package_count,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, bar_tooltip, close_action_button, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::element::BorderCurve;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Maximum Typst Universe / `@local` package completions shown in package import mode.
const MAX_PACKAGE_COMPLETIONS: usize = 40;

/// Maximum clickable version selector chips shown in the right-hand package docs pane.
const MAX_VERSION_CHIPS: usize = 12;

/// Maximum context-aware Typst snippets merged per popup query.
const MAX_SNIPPET_COMPLETIONS: usize = 12;

/// Maximum workspace bibliography citations merged per popup query.
const MAX_BIB_COMPLETIONS: usize = 12;

/// Maximum offline catalog completions merged alongside live `tinymist lsp` items.
const MAX_OFFLINE_COMPLETIONS: usize = 14;

/// Payload emitted when the user accepts a completion from [`typst_assist_popup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypstAssistAcceptance {
    /// Text to insert into the editor buffer.
    pub insert_text: String,
    /// Optional byte range `(start_byte, end_byte)` to replace surgically in the active buffer
    /// (for example replacing `@preview/cet` with `@preview/cetz:0.5.3` inside `#import "..."`).
    pub replace_range_bytes: Option<(usize, usize)>,
    /// When `true`, the caller should keep the popup open and refresh its context immediately
    /// (for example after inserting `@preview/` so the `@preview` package list stays open).
    pub keep_open: bool,
}

/// Reactive state controlling the Typst Autocomplete & Command Documentation popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypstAssistState {
    /// Whether the popup is currently open.
    pub open: bool,
    /// Active filter prefix used for completion matching.
    pub query: String,
    /// Zero-based index of the currently selected completion item.
    pub selected_index: usize,
    /// Live completion items received from background `tinymist lsp`.
    pub lsp_items: Vec<LspCompletionItem>,
    /// Live hover documentation received from background `tinymist lsp`, if present.
    pub lsp_hover: Option<LspHoverInfo>,
    /// Lexical Typst cursor context (`Markup`, `MathInline`, `MathDisplay`, `Code`, etc.).
    pub cursor_ctx: TypstCursorContext,
    /// Indexed workspace bibliography entries (`.bib` / Hayagriva `.yml`) for `@bibkey` citations.
    pub bib_entries: Vec<BibEntry>,
    /// Workspace custom `.code-snippets` entries loaded from `.ecclesia/snippets` and `.vscode`.
    pub user_snippets: Vec<OwnedTypstSnippet>,
    /// Active `@preview` / `@local` package import context when the caret is inside a package spec.
    pub package_ctx: Option<PackageImportContext>,
}

impl Default for TypstAssistState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            selected_index: 0,
            lsp_items: Vec::new(),
            lsp_hover: None,
            cursor_ctx: TypstCursorContext::Markup,
            bib_entries: Vec::new(),
            user_snippets: Vec::new(),
            package_ctx: None,
        }
    }
}

/// Rich package metadata attached to package completion rows for the right-hand docs pane.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PackageItemMeta {
    namespace: String,
    name: String,
    version: String,
    latest_version: String,
    called_version: Option<String>,
    updated_date: Option<String>,
    all_versions: Vec<String>,
    spec: String,
    license: String,
    author: String,
    repository: String,
    categories: Vec<String>,
    cached_locally: bool,
    is_namespace_pick: bool,
    has_closing_quote: bool,
}

/// Normalized completion + documentation row merging packages, live LSP, snippets, citations, and docs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MergedAssistItem {
    label: String,
    kind_pill: String,
    trigger_pill: Option<String>,
    version_pill: Option<String>,
    cached_badge: bool,
    subtitle: Option<String>,
    category_label: String,
    source_label: &'static str,
    signature: String,
    summary: String,
    details: String,
    example: String,
    insert_text: String,
    replace_range_bytes: Option<(usize, usize)>,
    keep_open_after_insert: bool,
    package_meta: Option<PackageItemMeta>,
}

impl MergedAssistItem {
    fn to_acceptance(&self) -> TypstAssistAcceptance {
        TypstAssistAcceptance {
            insert_text: self.insert_text.clone(),
            replace_range_bytes: self.replace_range_bytes,
            keep_open: self.keep_open_after_insert,
        }
    }

    fn from_package(candidate: &PackageCompletionCandidate, ctx: &PackageImportContext) -> Self {
        let kind_pill = if candidate.is_version_pick {
            "ver".to_owned()
        } else if candidate.namespace.eq_ignore_ascii_case("local") {
            "local".to_owned()
        } else {
            "pkg".to_owned()
        };

        let (label, version_pill) = if candidate.is_namespace_pick {
            (candidate.spec.clone(), None)
        } else if candidate.is_version_pick {
            (format!("{}:{}", candidate.name, candidate.version), None)
        } else {
            let ver_pill = if candidate.version.is_empty() {
                None
            } else {
                Some(candidate.version.clone())
            };
            (candidate.name.clone(), ver_pill)
        };

        let subtitle = if candidate.description.trim().is_empty() {
            None
        } else {
            Some(candidate.description.trim().to_owned())
        };

        let category_label = if candidate.is_namespace_pick {
            "Namespace".to_owned()
        } else if candidate.is_version_pick {
            "Version".to_owned()
        } else if let Some(first_cat) = candidate.categories.first() {
            first_cat.clone()
        } else {
            format!("@{}", candidate.namespace)
        };

        let source_label = if candidate.cached_locally {
            "Cached Locally"
        } else if candidate.namespace.eq_ignore_ascii_case("local") {
            "Local Package"
        } else {
            "Typst Universe"
        };

        let summary = if candidate.description.trim().is_empty() {
            if candidate.namespace.eq_ignore_ascii_case("local") {
                "Local Typst package installed on this machine.".to_owned()
            } else {
                "Typst Universe package.".to_owned()
            }
        } else {
            candidate.description.trim().to_owned()
        };

        let mut detail_parts = Vec::new();
        if !candidate.keywords.is_empty() {
            let preview_kw: Vec<&str> = candidate
                .keywords
                .iter()
                .take(8)
                .map(String::as_str)
                .collect();
            detail_parts.push(format!("Keywords: {}", preview_kw.join(", ")));
        }
        if !candidate.repository.trim().is_empty() {
            detail_parts.push(format!("Repository: {}", candidate.repository.trim()));
        }

        let example = if candidate.is_namespace_pick {
            format!("#import \"{}<package>:<version>\": *", candidate.spec)
        } else {
            format!("#import \"{}\": *", candidate.spec)
        };

        Self {
            label,
            kind_pill,
            trigger_pill: None,
            version_pill,
            cached_badge: candidate.cached_locally && !candidate.is_namespace_pick,
            subtitle,
            category_label,
            source_label,
            signature: candidate.spec.clone(),
            summary,
            details: detail_parts.join("\n"),
            example,
            insert_text: candidate.insert_text.clone(),
            replace_range_bytes: Some((ctx.replace_start_byte, ctx.replace_end_byte)),
            keep_open_after_insert: candidate.keep_open_after_insert,
            package_meta: Some(PackageItemMeta {
                namespace: candidate.namespace.clone(),
                name: candidate.name.clone(),
                version: candidate.version.clone(),
                latest_version: candidate.latest_version.clone(),
                called_version: ctx.current_full_version.clone(),
                updated_date: candidate.updated_date.clone(),
                all_versions: candidate.all_versions.clone(),
                spec: candidate.spec.clone(),
                license: candidate.license.clone(),
                author: candidate.author.clone(),
                repository: candidate.repository.clone(),
                categories: candidate.categories.clone(),
                cached_locally: candidate.cached_locally,
                is_namespace_pick: candidate.is_namespace_pick,
                has_closing_quote: ctx.has_closing_quote,
            }),
        }
    }

    fn from_lsp(item: &LspCompletionItem) -> Self {
        let raw_insert = if item.insert_text.is_empty() {
            item.label.clone()
        } else {
            item.insert_text.clone()
        };
        let insert_text = if item.is_snippet {
            expand_snippet_placeholders(&raw_insert)
        } else {
            raw_insert
        };
        let signature = item
            .detail
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(item.label.as_str())
            .to_owned();
        let summary = item
            .documentation
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Completion provided live by background Tinymist LSP.")
            .to_owned();
        let category_label = if item.kind.is_empty() {
            "LSP".to_owned()
        } else {
            item.kind.clone()
        };
        let kind_pill = if item.is_snippet {
            "lsp:snip".to_owned()
        } else {
            "lsp".to_owned()
        };
        let source_label = if item.is_snippet {
            "Tinymist LSP Snippet"
        } else {
            "Tinymist LSP"
        };
        Self {
            label: item.label.clone(),
            kind_pill,
            trigger_pill: None,
            version_pill: None,
            cached_badge: false,
            subtitle: None,
            category_label,
            source_label,
            signature,
            summary,
            details: String::new(),
            example: insert_text.clone(),
            insert_text,
            replace_range_bytes: None,
            keep_open_after_insert: false,
            package_meta: None,
        }
    }

    fn from_snippet(snippet: &OwnedTypstSnippet) -> Self {
        let primary_trigger = snippet
            .triggers
            .first()
            .cloned()
            .unwrap_or_else(|| snippet.id.clone());
        let aliases = snippet.triggers.join(" / ");
        let expanded = expand_snippet_placeholders(&snippet.body);
        let label = if snippet.description.trim().is_empty() {
            snippet.id.clone()
        } else {
            snippet.description.clone()
        };
        let details = if snippet.triggers.len() > 1 {
            format!("Triggers: {aliases} | Scope: {:?}", snippet.scope)
        } else {
            format!("Trigger: {primary_trigger} | Scope: {:?}", snippet.scope)
        };
        Self {
            label,
            kind_pill: "snip".to_owned(),
            trigger_pill: Some(primary_trigger),
            version_pill: None,
            cached_badge: false,
            subtitle: None,
            category_label: snippet.category.clone(),
            source_label: "Typst Snippet",
            signature: aliases,
            summary: snippet.description.clone(),
            details,
            example: expanded.clone(),
            insert_text: expanded,
            replace_range_bytes: None,
            keep_open_after_insert: false,
            package_meta: None,
        }
    }

    fn from_bib(entry: &BibEntry) -> Self {
        let cite = format!("@{}", entry.key);
        let citation_line = format_bib_summary(entry);
        let entry_kind = if entry.entry_type.is_empty() {
            "Citation".to_owned()
        } else {
            entry.entry_type.clone()
        };
        let mut detail_parts = Vec::new();
        if !entry.authors.is_empty() {
            detail_parts.push(format!("Authors: {}", entry.authors.join(", ")));
        }
        for field in ["journal", "booktitle", "publisher", "doi", "url"] {
            if let Some(val) = entry.fields.get(field)
                && !val.trim().is_empty()
            {
                detail_parts.push(format!("{field}: {}", val.trim()));
            }
        }
        Self {
            label: cite.clone(),
            kind_pill: "bib".to_owned(),
            trigger_pill: None,
            version_pill: None,
            cached_badge: false,
            subtitle: Some(citation_line.clone()),
            category_label: entry_kind.clone(),
            source_label: "Bibliography",
            signature: format!("{cite}  [{entry_kind}]"),
            summary: citation_line,
            details: detail_parts.join("\n"),
            example: format!("As demonstrated in {cite}, ..."),
            insert_text: cite,
            replace_range_bytes: None,
            keep_open_after_insert: false,
            package_meta: None,
        }
    }

    fn from_doc(entry: &TypstDocEntry) -> Self {
        let insert_text = if entry.insert_text.is_empty() {
            entry.name.to_owned()
        } else {
            entry.insert_text.to_owned()
        };
        let kind_pill = match entry.kind {
            "Function" => "fn".to_owned(),
            "Keyword" => "kw".to_owned(),
            "Math" => "math".to_owned(),
            "Rule" => "rule".to_owned(),
            other => other.to_ascii_lowercase(),
        };
        Self {
            label: entry.name.to_owned(),
            kind_pill,
            trigger_pill: None,
            version_pill: None,
            cached_badge: false,
            subtitle: None,
            category_label: entry.category.to_owned(),
            source_label: "Typst Reference",
            signature: entry.signature.to_owned(),
            summary: entry.summary.to_owned(),
            details: entry.details.to_owned(),
            example: entry.example.to_owned(),
            insert_text,
            replace_range_bytes: None,
            keep_open_after_insert: false,
            package_meta: None,
        }
    }
}

/// Applies an interactive popup filter box `query` onto an active [`PackageImportContext`],
/// preserving the original surgical byte replacement span and closing-quote state.
fn effective_package_context(ctx: &PackageImportContext, query: &str) -> PackageImportContext {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return ctx.clone();
    }

    let mut next = ctx.clone();

    if let Some(after_at) = trimmed.strip_prefix('@') {
        if let Some((raw_ns, after_slash)) = after_at.split_once('/') {
            next.namespace = raw_ns.to_ascii_lowercase();
            next.has_slash = true;
            if let Some((raw_name, raw_ver)) = after_slash.split_once(':') {
                next.name_prefix = raw_name.to_owned();
                next.version_prefix = Some(raw_ver.to_owned());
            } else {
                next.name_prefix = after_slash.to_owned();
                next.version_prefix = None;
            }
        } else {
            next.namespace = after_at.to_ascii_lowercase();
            next.has_slash = false;
            next.name_prefix.clear();
            next.version_prefix = None;
        }
        return next;
    }

    if ctx.has_slash {
        // Handle `name:version` queries (for example `cetz:0.3` from identifier extraction)
        // before bare version-only filters.
        if let Some((raw_name, raw_ver)) = trimmed.split_once(':') {
            next.name_prefix = raw_name.to_owned();
            next.version_prefix = Some(raw_ver.to_owned());
        } else if ctx.version_prefix.is_some() {
            next.version_prefix = Some(trimmed.to_owned());
        } else {
            next.name_prefix = trimmed.to_owned();
        }
        return next;
    }

    if let Some((raw_ns, after_slash)) = trimmed.split_once('/') {
        next.namespace = raw_ns.to_ascii_lowercase();
        next.has_slash = true;
        if let Some((raw_name, raw_ver)) = after_slash.split_once(':') {
            next.name_prefix = raw_name.to_owned();
            next.version_prefix = Some(raw_ver.to_owned());
        } else {
            next.name_prefix = after_slash.to_owned();
            next.version_prefix = None;
        }
    } else {
        next.namespace = trimmed.to_ascii_lowercase();
    }

    next
}

/// Builds a surgical [`TypstAssistAcceptance`] when clicking a version chip in the docs pane.
fn build_version_chip_acceptance(
    namespace: &str,
    name: &str,
    version: &str,
    has_closing_quote: bool,
    replace_range_bytes: Option<(usize, usize)>,
) -> TypstAssistAcceptance {
    let spec = format!("@{namespace}/{name}:{version}");
    let insert_text = if has_closing_quote {
        spec
    } else {
        format!("{spec}\"")
    };
    TypstAssistAcceptance {
        insert_text,
        replace_range_bytes,
        keep_open: false,
    }
}

/// Truncates `text` cleanly to at most `max_chars` characters with `"..."` when shortened.
fn truncate_subtitle(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let trimmed = collected.trim_end();
        format!("{trimmed}...")
    } else {
        collected
    }
}

/// Formats a [`BibEntry`] as `"author (year): title"` for popup rows and docs preview.
fn format_bib_summary(entry: &BibEntry) -> String {
    let author = match entry.authors.as_slice() {
        [] => "Unknown author".to_owned(),
        [only] => only.trim().to_owned(),
        [first, second] => format!("{} & {}", first.trim(), second.trim()),
        [first, ..] => format!("{} et al.", first.trim()),
    };
    let year = entry
        .year
        .as_deref()
        .map(str::trim)
        .filter(|y| !y.is_empty());
    let title = entry
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());

    let mut out = author;
    if let Some(y) = year {
        out.push_str(" (");
        out.push_str(y);
        out.push(')');
    }
    if let Some(t) = title {
        out.push_str(": ");
        out.push_str(t);
    }
    out
}

/// Converts VS Code / TextMate snippet tabstops (`$0`, `$1`, `${1:default}`, `${1|a,b|}`, `\$`)
/// into clean insertable Typst text while preserving bare `$` math delimiters.
fn expand_snippet_placeholders(template: &str) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'}' | b'\\') {
                out.push(next as char);
                i += 2;
                continue;
            }
        }
        if b == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(close_rel) = find_matching_brace(&template[i + 2..]) {
                    let inner = &template[i + 2..i + 2 + close_rel];
                    let digits_end = inner.bytes().take_while(u8::is_ascii_digit).count();
                    if digits_end > 0 {
                        let rest = &inner[digits_end..];
                        if let Some(default_val) = rest.strip_prefix(':') {
                            out.push_str(&expand_snippet_placeholders(default_val));
                        } else if let Some(choices) =
                            rest.strip_prefix('|').and_then(|s| s.strip_suffix('|'))
                            && let Some(first_choice) = choices.split(',').next()
                        {
                            out.push_str(first_choice);
                        }
                        i = i + 2 + close_rel + 1;
                        continue;
                    }
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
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

fn find_matching_brace(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut depth = 1usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Human-readable short badge for the active [`TypstCursorContext`].
const fn cursor_ctx_badge(ctx: TypstCursorContext) -> &'static str {
    match ctx {
        TypstCursorContext::Markup => "Markup",
        TypstCursorContext::MathInline => "Inline Math",
        TypstCursorContext::MathDisplay => "Display Math",
        TypstCursorContext::Code => "Code",
        TypstCursorContext::Raw => "Raw",
        TypstCursorContext::Comment => "Comment",
        TypstCursorContext::String => "String",
    }
}

/// Ranks workspace bibliography entries against `query` (with optional leading `@` stripped).
fn match_bib_entries<'a>(entries: &'a [BibEntry], query: &str, limit: usize) -> Vec<&'a BibEntry> {
    if entries.is_empty() || limit == 0 {
        return Vec::new();
    }
    let needle = query
        .trim()
        .strip_prefix('@')
        .unwrap_or_else(|| query.trim())
        .to_ascii_lowercase();

    let mut ranked: Vec<(u8, usize, &'a BibEntry)> = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        if needle.is_empty() {
            ranked.push((0, idx, entry));
            continue;
        }
        let key_lower = entry.key.to_ascii_lowercase();
        let tier = if key_lower == needle {
            Some(0)
        } else if key_lower.starts_with(&needle) {
            Some(1)
        } else if key_lower.contains(&needle) {
            Some(2)
        } else if entry
            .authors
            .iter()
            .any(|a| a.to_ascii_lowercase().contains(&needle))
            || entry
                .title
                .as_deref()
                .is_some_and(|t| t.to_ascii_lowercase().contains(&needle))
            || entry
                .year
                .as_deref()
                .is_some_and(|y| y.to_ascii_lowercase().contains(&needle))
        {
            Some(3)
        } else {
            None
        };
        if let Some(t) = tier {
            ranked.push((t, idx, entry));
        }
    }
    ranked.sort_by_key(|(tier, idx, _)| (*tier, *idx));
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, _, e)| e).collect()
}

/// Merges deduplicated package completions (when inside `#import "@..."`), live LSP items,
/// context-aware Typst snippets, workspace bibliography citations, and offline Typst commands.
fn merge_assist_items(state: &TypstAssistState) -> Vec<MergedAssistItem> {
    // When inside a `@preview` / `@local` package import string literal, surface ONLY relevant
    // package and version candidates so unrelated `#set` / `#show` rules never pollute results.
    if let Some(ref pkg_ctx) = state.package_ctx {
        let effective_ctx = effective_package_context(pkg_ctx, &state.query);
        let candidates = search_typst_packages(&effective_ctx, MAX_PACKAGE_COMPLETIONS);
        return candidates
            .iter()
            .map(|cand| MergedAssistItem::from_package(cand, &effective_ctx))
            .collect();
    }

    let mut merged = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let trimmed = state.query.trim();
    let query_lower = trimmed.to_ascii_lowercase();

    // 1. Live `tinymist lsp` completions (preserving `is_snippet` badge `"lsp:snip"` vs `"lsp"`).
    for item in &state.lsp_items {
        if !query_lower.is_empty() && !item.label.to_ascii_lowercase().contains(&query_lower) {
            continue;
        }
        let key = item.label.to_ascii_lowercase();
        if seen.insert(key) {
            merged.push(MergedAssistItem::from_lsp(item));
        }
    }

    // 2. Context-aware Typst snippets (built-in + workspace `.code-snippets`).
    //    `@`-prefixed Greek triggers are strictly `SnippetScope::Math` so `@ref` in markup
    //    is never hijacked.
    let snippets = match_typst_snippets(
        trimmed,
        state.cursor_ctx,
        &state.user_snippets,
        MAX_SNIPPET_COMPLETIONS,
    );
    for snippet in snippets {
        let dedup_key = format!("snip:{}", snippet.id.to_ascii_lowercase());
        if seen.insert(dedup_key) {
            merged.push(MergedAssistItem::from_snippet(&snippet));
        }
    }

    // 3. Workspace bibliography citations (`@bibkey`) when query starts with `@` or in markup.
    let allow_bib = trimmed.starts_with('@') || state.cursor_ctx.is_prose_or_markup();
    if allow_bib && !state.bib_entries.is_empty() {
        for entry in match_bib_entries(&state.bib_entries, trimmed, MAX_BIB_COMPLETIONS) {
            let at_key = format!("@{}", entry.key.to_ascii_lowercase());
            if seen.insert(at_key) {
                merged.push(MergedAssistItem::from_bib(entry));
            }
        }
    }

    // 4. Built-in `complete_typst_prefix` command catalog.
    if trimmed.is_empty() {
        for entry in typst_command_catalog().iter().take(MAX_OFFLINE_COMPLETIONS) {
            let key = entry.name.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push(MergedAssistItem::from_doc(entry));
            }
        }
    } else {
        for entry in complete_typst_prefix(trimmed, MAX_OFFLINE_COMPLETIONS) {
            let key = entry.name.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push(MergedAssistItem::from_doc(entry));
            }
        }
    }

    merged
}

/// Renders the floating VS Code-style Typst Autocomplete, Package Registry & Command Help popup.
pub(crate) fn typst_assist_popup(
    assist: Signal<TypstAssistState>,
    on_insert: impl Fn(TypstAssistAcceptance) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let items_sig = computed(move || assist.with(merge_assist_items));

    let selected_item = computed(move || {
        let items = items_sig.get();
        if items.is_empty() {
            return None;
        }
        let idx = assist
            .with(|a| a.selected_index)
            .min(items.len().saturating_sub(1));
        items.into_iter().nth(idx)
    });

    let accept_item = move |acceptance: TypstAssistAcceptance| {
        let keep_open = acceptance.keep_open;
        on_insert(acceptance);
        if !keep_open {
            on_close();
        }
    };

    // Keyboard navigation while the Typst Autocomplete & Command Help popup is mounted:
    // Up / Down move selection; Tab accepts the highlighted item.
    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    on_key_with("down", nav_opts, move |_| {
        let count = items_sig.with_untracked(Vec::len);
        if count > 0 {
            assist.update(|a| {
                a.selected_index = (a.selected_index + 1) % count;
            });
        }
    });
    on_key_with("up", nav_opts, move |_| {
        let count = items_sig.with_untracked(Vec::len);
        if count > 0 {
            assist.update(|a| {
                a.selected_index = a.selected_index.checked_sub(1).unwrap_or(count - 1);
            });
        }
    });
    on_key_with(
        "tab",
        KeyOptions {
            repeat: false,
            ..nav_opts
        },
        move |_| {
            if let Some(item) = selected_item.get_untracked() {
                accept_item(item.to_acceptance());
            }
        },
    );

    view()
        .test_id("typst-assist-popup")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .px(px(16.0))
        .pb(px(40.0))
        .items_center()
        .justify_end()
        .child(
            button()
                .accessibility_label("Dismiss Typst Autocomplete")
                .on_press(on_close)
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .w_full()
                .max_w(px(700.0))
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .overflow_hidden()
                // Header Bar
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(when(
                            move || assist.with(|a| a.package_ctx.is_some()),
                            move || icon_view(Icon::Package, 15.0),
                        ))
                        .child(when(
                            move || assist.with(|a| a.package_ctx.is_none()),
                            move || icon_view(Icon::Code, 15.0),
                        ))
                        .child(
                            text(move || {
                                if assist.with(|a| a.package_ctx.is_some()) {
                                    "Typst Package Autocomplete"
                                } else {
                                    "Typst Autocomplete & Command Help"
                                }
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            assist.with(|a| {
                                if let Some(ref pctx) = a.package_ctx {
                                    if pctx.version_prefix.is_some() {
                                        format!("@{}/{} versions", pctx.namespace, pctx.name_prefix)
                                    } else if pctx.has_slash {
                                        format!("@{}/", pctx.namespace)
                                    } else {
                                        "Namespaces".to_owned()
                                    }
                                } else {
                                    cursor_ctx_badge(a.cursor_ctx).to_owned()
                                }
                            })
                        }))
                        .child(pill_badge(move || {
                            assist.with(|a| {
                                let q = a.query.trim();
                                if a.package_ctx.is_some() {
                                    if q.is_empty() {
                                        format!("Universe: {}", typst_universe_package_count())
                                    } else {
                                        format!("filter: {q}")
                                    }
                                } else if q.is_empty() {
                                    "All commands".to_owned()
                                } else {
                                    format!("filter: {q}")
                                }
                            })
                        }))
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            format!("{} item(s)", items_sig.with(Vec::len))
                        }))
                        .child(close_action_button(
                            "Close",
                            "Close Typst Autocomplete & Help (Esc)",
                            on_close,
                        )),
                )
                // Interactive Filter Input
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(icon_view(Icon::Search, 14.0))
                        .child(
                            input()
                                .value(move || assist.with(|a| a.query.clone()))
                                .on_change(move |next: &str| {
                                    assist.update(|a| {
                                        a.query = next.to_owned();
                                        a.selected_index = 0;
                                    });
                                })
                                .on_submit(move |_: &str| {
                                    if let Some(item) = selected_item.get_untracked() {
                                        accept_item(item.to_acceptance());
                                    }
                                })
                                .placeholder(
                                    "Filter @preview/@local packages, Typst commands, snippets, or @citations...",
                                )
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .auto_focus(true)
                                .flex_1()
                                .h(px(28.0))
                                .px(px(6.0))
                                .text_xs()
                                .text_color(move || theme().foreground),
                        ),
                )
                // Two-Column Body: Left completion list + Right Documentation & Version Picker Viewer
                .child(
                    view()
                        .flex_row()
                        .h(px(336.0))
                        // Left Column: Scrollable Completion List (292px)
                        .child(
                            scroll()
                                .smooth_wheel(true)
                                .w(px(292.0))
                                .h_full()
                                .border_r_1()
                                .border_color(move || theme().border)
                                .child(
                                    view()
                                        .flex_col()
                                        .p_2()
                                        .gap_1()
                                        .child(when(
                                            move || items_sig.with(Vec::is_empty),
                                            move || {
                                                text(move || {
                                                    if assist.with(|a| a.package_ctx.is_some()) {
                                                        "No matching Typst packages."
                                                    } else {
                                                        "No matching Typst completions."
                                                    }
                                                })
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground)
                                            },
                                        ))
                                        .child(each(
                                            move || {
                                                items_sig
                                                    .get()
                                                    .into_iter()
                                                    .enumerate()
                                                    .collect::<Vec<_>>()
                                            },
                                            |(idx, item)| {
                                                (
                                                    *idx,
                                                    item.kind_pill.clone(),
                                                    item.trigger_pill.clone(),
                                                    item.version_pill.clone(),
                                                    item.cached_badge,
                                                    item.label.clone(),
                                                )
                                            },
                                            move |row_sig, _pos| {
                                                let (row_idx, item) = row_sig.get_untracked();
                                                let accept_on_double = item.to_acceptance();
                                                let accept_on_btn = item.to_acceptance();
                                                let a11y_row = format!(
                                                    "Select {} ({})",
                                                    item.label, item.kind_pill
                                                );
                                                let a11y_insert =
                                                    format!("Insert {}", item.label);
                                                let trigger_pill = item.trigger_pill;
                                                let version_pill = item.version_pill;
                                                let cached_badge = item.cached_badge;
                                                let subtitle = item.subtitle;

                                                let mut main_row = view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .min_w(px(0.0))
                                                    .w_full()
                                                    .child(pill_badge(item.kind_pill));

                                                if let Some(trig) = trigger_pill {
                                                    main_row = main_row.child(
                                                        view()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(move || theme().secondary)
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .child(
                                                                text(trig)
                                                                    .text_xs()
                                                                    .font_family(
                                                                        DEFAULT_CODE_FONT_STACK,
                                                                    )
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().primary
                                                                    }),
                                                            ),
                                                    );
                                                }

                                                main_row = main_row.child(
                                                    text(item.label)
                                                        .text_xs()
                                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                                        .text_color(move || {
                                                            theme().popover_foreground
                                                        })
                                                        .min_w(px(0.0))
                                                        .flex_1(),
                                                );

                                                if let Some(ver) = version_pill {
                                                    main_row = main_row.child(
                                                        view()
                                                            .px(px(4.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(move || theme().muted)
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .child(
                                                                text(ver)
                                                                    .text_size(px(10.0))
                                                                    .font_family(
                                                                        DEFAULT_CODE_FONT_STACK,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    );
                                                }

                                                if cached_badge {
                                                    main_row = main_row.child(
                                                        view()
                                                            .px(px(4.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(move || theme().secondary)
                                                            .border_1()
                                                            .border_color(move || theme().primary)
                                                            .child(
                                                                text("Cached")
                                                                    .text_size(px(9.0))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().primary
                                                                    }),
                                                            ),
                                                    );
                                                }

                                                let mut row_content = view()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .min_w(px(0.0))
                                                    .flex_1()
                                                    .child(main_row);

                                                if let Some(sub) = subtitle {
                                                    let compact_sub = truncate_subtitle(&sub, 46);
                                                    row_content = row_content.child(
                                                        text(compact_sub)
                                                            .text_size(px(10.0))
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            })
                                                            .min_w(px(0.0)),
                                                    );
                                                }

                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                let was_selected = assist.with(|a| {
                                                                    a.selected_index == row_idx
                                                                });
                                                                if was_selected {
                                                                    accept_item(
                                                                        accept_on_double.clone(),
                                                                    );
                                                                } else {
                                                                    assist.update(|a| {
                                                                        a.selected_index = row_idx;
                                                                    });
                                                                }
                                                            })
                                                            .accessibility_label(a11y_row)
                                                            .cursor(Cursor::Pointer)
                                                            .selected(move || {
                                                                assist.with(|a| {
                                                                    a.selected_index == row_idx
                                                                })
                                                            })
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .px(px(6.0))
                                                            .py(px(5.0))
                                                            .rounded(px(6.0))
                                                            .border_curve(BorderCurve::Continuous)
                                                            .flex_row()
                                                            .items_center()
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .selected_style(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .active(|s| s.opacity(0.84))
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(row_content),
                                                    )
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                accept_item(accept_on_btn.clone());
                                                            })
                                                            .accessibility_label(a11y_insert)
                                                            .tooltip(bar_tooltip(
                                                                "Insert completion",
                                                            ))
                                                            .cursor(Cursor::Pointer)
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded(px(5.0))
                                                            .border_curve(BorderCurve::Continuous)
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .active(|s| s.opacity(0.84))
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(icon_view_tinted(
                                                                Icon::Plus,
                                                                12.0,
                                                                move || theme().foreground,
                                                            )),
                                                    )
                                            },
                                        )),
                                ),
                        )
                        // Right Column: Scrollable Documentation, Package Metadata & Version Picker
                        .child(
                            scroll().smooth_wheel(true).flex_1().h_full().child(
                                view()
                                    .flex_col()
                                    .p_3()
                                    .gap_2()
                                    // Live LSP Hover section (with optional Periscope SVG preview)
                                    .child(when(
                                        move || {
                                            assist.with(|a| {
                                                a.package_ctx.is_none()
                                                    && a.lsp_hover.as_ref().is_some_and(|h| {
                                                        !h.contents.trim().is_empty()
                                                            || h.periscope_svg_uri
                                                                .as_deref()
                                                                .is_some_and(|u| {
                                                                    !u.trim().is_empty()
                                                                })
                                                    })
                                            })
                                        },
                                        move || {
                                            view()
                                                .p_2()
                                                .gap_2()
                                                .rounded(px(8.0))
                                                .bg(move || theme().secondary)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .flex_col()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text("LIVE TINYMIST LSP HOVER")
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || theme().primary),
                                                        )
                                                        .child(when(
                                                            move || {
                                                                assist.with(|a| {
                                                                    a.lsp_hover
                                                                        .as_ref()
                                                                        .and_then(|h| {
                                                                            h.periscope_svg_uri
                                                                                .as_deref()
                                                                        })
                                                                        .is_some_and(|u| {
                                                                            !u.trim().is_empty()
                                                                        })
                                                                })
                                                            },
                                                            move || pill_badge("Periscope SVG"),
                                                        )),
                                                )
                                                // Live Periscope SVG preview cleanly above docs summary
                                                .child(when(
                                                    move || {
                                                        assist.with(|a| {
                                                            a.lsp_hover
                                                                .as_ref()
                                                                .and_then(|h| {
                                                                    h.periscope_svg_uri.as_deref()
                                                                })
                                                                .is_some_and(|u| {
                                                                    !u.trim().is_empty()
                                                                })
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .w_full()
                                                            .p_2()
                                                            .rounded(px(6.0))
                                                            .border_curve(BorderCurve::Continuous)
                                                            .bg(white())
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                image(move || {
                                                                    assist.with(|a| {
                                                                        a.lsp_hover
                                                                            .as_ref()
                                                                            .and_then(|h| {
                                                                                h.periscope_svg_uri
                                                                                    .clone()
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                })
                                                                .w_full()
                                                                .h(px(92.0))
                                                                .max_h(px(128.0))
                                                                .object_fit(ResizeMode::Contain),
                                                            )
                                                    },
                                                ))
                                                .child(when(
                                                    move || {
                                                        assist.with(|a| {
                                                            a.lsp_hover.as_ref().is_some_and(|h| {
                                                                !h.contents.trim().is_empty()
                                                            })
                                                        })
                                                    },
                                                    move || {
                                                        text(move || {
                                                            assist.with(|a| {
                                                                a.lsp_hover
                                                                    .as_ref()
                                                                    .map(|h| h.contents.clone())
                                                                    .unwrap_or_default()
                                                            })
                                                        })
                                                        .text_xs()
                                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                                        .text_color(move || {
                                                            theme().secondary_foreground
                                                        })
                                                    },
                                                ))
                                        },
                                    ))
                                    // Selected completion documentation panel
                                    .child(when(
                                        move || selected_item.with(Option::is_some),
                                        move || {
                                            view()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            text(move || {
                                                                selected_item
                                                                    .get()
                                                                    .map(|i| {
                                                                        if let Some(meta) =
                                                                            i.package_meta
                                                                        {
                                                                            meta.spec
                                                                        } else {
                                                                            i.label
                                                                        }
                                                                    })
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                theme().popover_foreground
                                                            }),
                                                        )
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.kind_pill)
                                                                .unwrap_or_default()
                                                        }))
                                                        .child(when(
                                                            move || {
                                                                selected_item.with(|opt| {
                                                                    opt.as_ref().is_some_and(|i| {
                                                                        i.trigger_pill.is_some()
                                                                    })
                                                                })
                                                            },
                                                            move || {
                                                                pill_badge(move || {
                                                                    selected_item
                                                                        .get()
                                                                        .and_then(|i| {
                                                                            i.trigger_pill
                                                                        })
                                                                        .unwrap_or_default()
                                                                })
                                                            },
                                                        ))
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.category_label)
                                                                .unwrap_or_default()
                                                        }))
                                                        .child(pill_badge(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.source_label)
                                                                .unwrap_or("")
                                                        })),
                                                )
                                                // Called vs Latest Version Status Banner (VS Code Tinymist parity)
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref().is_some_and(|i| {
                                                                i.package_meta.as_ref().is_some_and(
                                                                    |m| {
                                                                        !m.is_namespace_pick
                                                                            && !m
                                                                                .latest_version
                                                                                .is_empty()
                                                                    },
                                                                )
                                                            })
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .w_full()
                                                            .px(px(8.0))
                                                            .py(px(5.0))
                                                            .rounded(px(6.0))
                                                            .bg(move || theme().secondary)
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .flex_row()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .and_then(|m| {
                                                                                        m.called_version
                                                                                            .as_ref()
                                                                                    })
                                                                                    .is_some()
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    pill_badge(move || {
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                                    .and_then(|m| {
                                                                                        m.called_version
                                                                                    })
                                                                                    .map(|v| {
                                                                                        format!(
                                                                                            "Called: v{v}"
                                                                                        )
                                                                                    })
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                },
                                                            ))
                                                            .child(pill_badge(move || {
                                                                selected_item
                                                                    .get()
                                                                    .and_then(|i| i.package_meta)
                                                                    .map(|m| {
                                                                        format!(
                                                                            "Latest: v{}",
                                                                            m.latest_version
                                                                        )
                                                                    })
                                                                    .unwrap_or_default()
                                                            }))
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .and_then(|m| {
                                                                                        m.called_version
                                                                                            .as_ref()
                                                                                    })
                                                                                    .is_some()
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    let status_color = move || {
                                                                        let th = theme();
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                            })
                                                                            .map_or(
                                                                                th.muted_foreground,
                                                                                |m| match m
                                                                                    .called_version
                                                                                    .as_deref()
                                                                                {
                                                                                    Some(called)
                                                                                        if called
                                                                                            == m.latest_version =>
                                                                                    {
                                                                                        th.color("success")
                                                                                            .unwrap_or(th.primary)
                                                                                    }
                                                                                    Some(called)
                                                                                        if m.all_versions
                                                                                            .iter()
                                                                                            .any(|v| v == called) =>
                                                                                    {
                                                                                        th.color("warning")
                                                                                            .unwrap_or(th.primary)
                                                                                    }
                                                                                    Some(_) => {
                                                                                        th.destructive
                                                                                    }
                                                                                    None => {
                                                                                        th.muted_foreground
                                                                                    }
                                                                                },
                                                                            )
                                                                    };
                                                                    view()
                                                                        .px(px(6.0))
                                                                        .py(px(1.5))
                                                                        .rounded(px(4.0))
                                                                        .border_curve(
                                                                            BorderCurve::Continuous,
                                                                        )
                                                                        .bg(move || {
                                                                            status_color()
                                                                                .opacity(0.14)
                                                                        })
                                                                        .border_1()
                                                                        .border_color(move || {
                                                                            status_color()
                                                                                .opacity(0.40)
                                                                        })
                                                                        .child(
                                                                            text(move || {
                                                                                selected_item
                                                                                    .get()
                                                                                    .and_then(|i| {
                                                                                        i.package_meta
                                                                                    })
                                                                                    .map(|m| {
                                                                                        match m
                                                                                            .called_version
                                                                                            .as_deref()
                                                                                        {
                                                                                            Some(called)
                                                                                                if called
                                                                                                    == m.latest_version =>
                                                                                            {
                                                                                                "Up to date"
                                                                                                    .to_owned()
                                                                                            }
                                                                                            Some(called)
                                                                                                if m.all_versions
                                                                                                    .iter()
                                                                                                    .any(|v| v == called) =>
                                                                                            {
                                                                                                "Update available"
                                                                                                    .to_owned()
                                                                                            }
                                                                                            Some(_) => {
                                                                                                "Version not in index"
                                                                                                    .to_owned()
                                                                                            }
                                                                                            None => {
                                                                                                String::new()
                                                                                            }
                                                                                        }
                                                                                    })
                                                                                    .unwrap_or_default()
                                                                            })
                                                                            .text_size(px(10.5))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(status_color),
                                                                        )
                                                                },
                                                            ))
                                                    },
                                                ))
                                                // Package Metadata Row (License, Author, Updated, Categories)
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref().is_some_and(|i| {
                                                                i.package_meta.as_ref().is_some_and(
                                                                    |m| {
                                                                        !m.license.is_empty()
                                                                            || !m.author.is_empty()
                                                                            || m.updated_date.is_some()
                                                                            || !m.categories.is_empty()
                                                                    },
                                                                )
                                                            })
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .flex_row()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .is_some_and(
                                                                                        |m| {
                                                                                            !m.license
                                                                                                .is_empty()
                                                                                        },
                                                                                    )
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    pill_badge(move || {
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                                    .map(|m| {
                                                                                        format!(
                                                                                            "License: {}",
                                                                                            m.license
                                                                                        )
                                                                                    })
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .is_some_and(
                                                                                        |m| {
                                                                                            !m.author
                                                                                                .is_empty()
                                                                                        },
                                                                                    )
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    pill_badge(move || {
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                                    .map(|m| {
                                                                                        format!(
                                                                                            "Author: {}",
                                                                                            m.author
                                                                                        )
                                                                                    })
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .and_then(|m| {
                                                                                        m.updated_date
                                                                                            .as_ref()
                                                                                    })
                                                                                    .is_some()
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    pill_badge(move || {
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                                    .and_then(|m| {
                                                                                        m.updated_date
                                                                                    })
                                                                                    .map(|d| {
                                                                                        format!(
                                                                                            "Updated: {d}"
                                                                                        )
                                                                                    })
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || {
                                                                    selected_item.with(|opt| {
                                                                        opt.as_ref().is_some_and(
                                                                            |i| {
                                                                                i.package_meta
                                                                                    .as_ref()
                                                                                    .is_some_and(
                                                                                        |m| {
                                                                                            !m.categories
                                                                                                .is_empty()
                                                                                        },
                                                                                    )
                                                                            },
                                                                        )
                                                                    })
                                                                },
                                                                move || {
                                                                    pill_badge(move || {
                                                                        selected_item
                                                                            .get()
                                                                            .and_then(|i| {
                                                                                i.package_meta
                                                                                    .map(|m| {
                                                                                        m.categories
                                                                                            .join(", ")
                                                                                    })
                                                                            })
                                                                            .unwrap_or_default()
                                                                    })
                                                                },
                                                            ))
                                                    },
                                                ))
                                                // Interactive Version Selector Chips for Packages
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref().is_some_and(|i| {
                                                                i.package_meta.as_ref().is_some_and(
                                                                    |m| !m.all_versions.is_empty(),
                                                                )
                                                            })
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                text("VERSIONS (CLICK TO INSERT)")
                                                                    .text_size(px(10.0))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                view()
                                                                    .flex_row()
                                                                    .flex_wrap()
                                                                    .gap_1()
                                                                    .child(each(
                                                                        move || {
                                                                            selected_item
                                                                                .get()
                                                                                .and_then(|item| {
                                                                                    let range = item
                                                                                        .replace_range_bytes;
                                                                                    let meta = item
                                                                                        .package_meta?;
                                                                                    Some(
                                                                                        meta.all_versions
                                                                                            .into_iter()
                                                                                            .take(MAX_VERSION_CHIPS)
                                                                                            .map(|ver| {
                                                                                                let is_active = ver == meta.version;
                                                                                                (
                                                                                                    meta.namespace.clone(),
                                                                                                    meta.name.clone(),
                                                                                                    ver,
                                                                                                    is_active,
                                                                                                    meta.has_closing_quote,
                                                                                                    range,
                                                                                                )
                                                                                            })
                                                                                            .collect::<Vec<_>>(),
                                                                                    )
                                                                                })
                                                                                .unwrap_or_default()
                                                                        },
                                                                        |(
                                                                            ns,
                                                                            name,
                                                                            ver,
                                                                            is_active,
                                                                            _,
                                                                            _,
                                                                        )| {
                                                                            (
                                                                                ns.clone(),
                                                                                name.clone(),
                                                                                ver.clone(),
                                                                                *is_active,
                                                                            )
                                                                        },
                                                                        move |chip_sig, _pos| {
                                                                            let (
                                                                                ns,
                                                                                name,
                                                                                ver,
                                                                                is_active,
                                                                                has_closing_quote,
                                                                                range,
                                                                            ) = chip_sig
                                                                                .get_untracked();
                                                                            let a11y_ver = format!(
                                                                                "Insert @{ns}/{name}:{ver}"
                                                                            );
                                                                            let acceptance =
                                                                                build_version_chip_acceptance(
                                                                                    &ns,
                                                                                    &name,
                                                                                    &ver,
                                                                                    has_closing_quote,
                                                                                    range,
                                                                                );
                                                                            button()
                                                                                .on_press(
                                                                                    move || {
                                                                                        accept_item(
                                                                                            acceptance
                                                                                                .clone(),
                                                                                        );
                                                                                    },
                                                                                )
                                                                                .accessibility_label(
                                                                                    a11y_ver,
                                                                                )
                                                                                .cursor(
                                                                                    Cursor::Pointer,
                                                                                )
                                                                                .px(px(6.0))
                                                                                .py(px(2.0))
                                                                                .rounded(px(5.0))
                                                                                .border_curve(
                                                                                    BorderCurve::Continuous,
                                                                                )
                                                                                .border_1()
                                                                                .border_color(
                                                                                    move || {
                                                                                        if is_active
                                                                                        {
                                                                                            theme().primary
                                                                                        } else {
                                                                                            theme().border
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .bg(move || {
                                                                                    if is_active {
                                                                                        theme().primary
                                                                                    } else {
                                                                                        theme().secondary
                                                                                    }
                                                                                })
                                                                                .hover(move |s| {
                                                                                    s.bg(move || {
                                                                                        if is_active {
                                                                                            theme().primary.opacity(0.88)
                                                                                        } else {
                                                                                            theme().accent
                                                                                        }
                                                                                    })
                                                                                })
                                                                                .active(|s| {
                                                                                    s.opacity(0.84)
                                                                                })
                                                                                .focus_visible(
                                                                                    |s| {
                                                                                        s.outline(
                                                                                            px(2.0),
                                                                                        )
                                                                                        .outline_color(
                                                                                            move || {
                                                                                                theme().ring
                                                                                            },
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .child(
                                                                                    text(ver)
                                                                                        .text_size(
                                                                                            px(10.0),
                                                                                        )
                                                                                        .font_family(
                                                                                            DEFAULT_CODE_FONT_STACK,
                                                                                        )
                                                                                        .font_weight(
                                                                                            if is_active
                                                                                            {
                                                                                                FontWeight::SEMIBOLD
                                                                                            } else {
                                                                                                FontWeight::NORMAL
                                                                                            },
                                                                                        )
                                                                                        .text_color(
                                                                                            move || {
                                                                                                if is_active
                                                                                                {
                                                                                                    theme().primary_foreground
                                                                                                } else {
                                                                                                    theme().secondary_foreground
                                                                                                }
                                                                                            },
                                                                                        ),
                                                                                )
                                                                        },
                                                                    )),
                                                            )
                                                    },
                                                ))
                                                // Monospace Signature Box (non-package items)
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref().is_some_and(|i| {
                                                                i.package_meta.is_none()
                                                            })
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .p_2()
                                                            .rounded(px(6.0))
                                                            .bg(move || theme().muted)
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .child(
                                                                text(move || {
                                                                    selected_item
                                                                        .get()
                                                                        .map(|i| i.signature)
                                                                        .unwrap_or_default()
                                                                })
                                                                .text_xs()
                                                                .font_family(
                                                                    DEFAULT_CODE_FONT_STACK,
                                                                )
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                            )
                                                    },
                                                ))
                                                // Summary & Detailed Help
                                                .child(
                                                    text(move || {
                                                        selected_item
                                                            .get()
                                                            .map(|i| i.summary)
                                                            .unwrap_or_default()
                                                    })
                                                    .text_xs()
                                                    .text_color(move || theme().popover_foreground),
                                                )
                                                .child(when(
                                                    move || {
                                                        selected_item.with(|opt| {
                                                            opt.as_ref()
                                                                .is_some_and(|i| !i.details.is_empty())
                                                        })
                                                    },
                                                    move || {
                                                        text(move || {
                                                            selected_item
                                                                .get()
                                                                .map(|i| i.details)
                                                                .unwrap_or_default()
                                                        })
                                                        .text_xs()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        })
                                                    },
                                                ))
                                                // Runnable Example Box
                                                .child(
                                                    text("EXAMPLE")
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                )
                                                .child(
                                                    view()
                                                        .p_2()
                                                        .rounded(px(6.0))
                                                        .bg(move || theme().background)
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .child(
                                                            text(move || {
                                                                selected_item
                                                                    .get()
                                                                    .map(|i| i.example)
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().foreground
                                                            }),
                                                        ),
                                                )
                                                // Primary Insert Action
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .pt_1()
                                                        .child(action_button(
                                                            move || {
                                                                selected_item.with(|opt| {
                                                                    match opt
                                                                        .as_ref()
                                                                        .and_then(|i| {
                                                                            i.package_meta.as_ref()
                                                                        }) {
                                                                        Some(meta)
                                                                            if meta.is_namespace_pick =>
                                                                        {
                                                                            "Browse Namespace"
                                                                        }
                                                                        Some(_) => "Insert Package",
                                                                        None => "Insert Command",
                                                                    }
                                                                })
                                                            },
                                                            ButtonVariant::Primary,
                                                            move || {
                                                                if let Some(item) =
                                                                    selected_item.get_untracked()
                                                                {
                                                                    accept_item(
                                                                        item.to_acceptance(),
                                                                    );
                                                                }
                                                            },
                                                        )),
                                                )
                                        },
                                    ))
                                    .child(when(
                                        move || selected_item.with(Option::is_none),
                                        move || {
                                            text("Type a package name, Typst prefix, snippet trigger, or @citation above to inspect documentation and insert.")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground)
                                        },
                                    )),
                            ),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ecclesia_typst::{SnippetScope, detect_package_import_context};

    use super::*;

    fn sample_bib() -> Vec<BibEntry> {
        vec![BibEntry {
            key: "knuth1984".to_owned(),
            entry_type: "book".to_owned(),
            title: Some("The TeXbook".to_owned()),
            authors: vec!["Donald E. Knuth".to_owned()],
            year: Some("1984".to_owned()),
            fields: BTreeMap::new(),
        }]
    }

    #[test]
    fn default_state_uses_markup_cursor_context() {
        let state = TypstAssistState::default();
        assert_eq!(state.cursor_ctx, TypstCursorContext::Markup);
        assert!(state.bib_entries.is_empty());
        assert!(state.user_snippets.is_empty());
        assert!(state.package_ctx.is_none());
    }

    #[test]
    fn lsp_items_distinguish_snippet_badge() {
        let state = TypstAssistState {
            lsp_items: vec![
                LspCompletionItem {
                    label: "figure".to_owned(),
                    kind: "Snippet".to_owned(),
                    insert_text: "#figure(${1:body})$0".to_owned(),
                    is_snippet: true,
                    ..Default::default()
                },
                LspCompletionItem {
                    label: "heading".to_owned(),
                    kind: "Function".to_owned(),
                    insert_text: "#heading".to_owned(),
                    is_snippet: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let merged = merge_assist_items(&state);
        assert_eq!(merged[0].kind_pill, "lsp:snip");
        assert_eq!(merged[0].insert_text, "#figure(body)");
        assert_eq!(merged[1].kind_pill, "lsp");
    }

    #[test]
    fn math_greek_snippets_never_hijack_markup_citations() {
        // In Markup mode, `@a` must NOT match `@a` Greek snippet, and `@knu` matches bib entry.
        let markup_state = TypstAssistState {
            query: "@a".to_owned(),
            cursor_ctx: TypstCursorContext::Markup,
            bib_entries: sample_bib(),
            ..Default::default()
        };
        let markup_items = merge_assist_items(&markup_state);
        assert!(
            !markup_items
                .iter()
                .any(|i| i.kind_pill == "snip" && i.trigger_pill.as_deref() == Some("@a")),
            "@a Greek snippet must not appear in Markup context"
        );

        let bib_state = TypstAssistState {
            query: "@knu".to_owned(),
            cursor_ctx: TypstCursorContext::Markup,
            bib_entries: sample_bib(),
            ..Default::default()
        };
        let bib_items = merge_assist_items(&bib_state);
        let bib = bib_items
            .iter()
            .find(|i| i.kind_pill == "bib")
            .expect("expected bibliography match");
        assert_eq!(bib.label, "@knuth1984");
        assert_eq!(bib.summary, "Donald E. Knuth (1984): The TeXbook");

        // In MathInline mode, `@a` MUST match the Greek alpha snippet with trigger pill `@a`.
        let math_state = TypstAssistState {
            query: "@a".to_owned(),
            cursor_ctx: TypstCursorContext::MathInline,
            ..Default::default()
        };
        let math_items = merge_assist_items(&math_state);
        let alpha = math_items
            .iter()
            .find(|i| i.kind_pill == "snip" && i.trigger_pill.as_deref() == Some("@a"))
            .expect("expected @a Greek snippet in math mode");
        assert_eq!(alpha.insert_text, "alpha ");
    }

    #[test]
    fn user_snippets_and_placeholder_expansion_work() {
        let user = vec![OwnedTypstSnippet {
            id: "custom-expectation".to_owned(),
            triggers: vec!["EEV".to_owned()],
            body: "bb(E)[${1:X}]$0".to_owned(),
            scope: SnippetScope::Math,
            category: "Custom".to_owned(),
            description: "Expectation operator".to_owned(),
        }];
        let state = TypstAssistState {
            query: "EEV".to_owned(),
            cursor_ctx: TypstCursorContext::MathDisplay,
            user_snippets: user,
            ..Default::default()
        };
        let merged = merge_assist_items(&state);
        let item = merged
            .iter()
            .find(|i| i.trigger_pill.as_deref() == Some("EEV"))
            .expect("expected custom snippet");
        assert_eq!(item.kind_pill, "snip");
        assert_eq!(item.insert_text, "bb(E)[X]");
        assert_eq!(expand_snippet_placeholders("\\$${1}\\$${0}"), "$$");
    }

    #[test]
    fn package_import_mode_surfaces_only_ranked_packages_with_surgical_range() {
        let src = "#import \"@preview/cet\"";
        let ctx = detect_package_import_context(src, src.len() - 1)
            .expect("expected package import context");
        let state = TypstAssistState {
            open: true,
            query: String::new(),
            cursor_ctx: TypstCursorContext::String,
            package_ctx: Some(ctx.clone()),
            ..Default::default()
        };

        let merged = merge_assist_items(&state);
        assert!(!merged.is_empty());
        assert!(
            merged
                .iter()
                .all(|i| matches!(i.kind_pill.as_str(), "pkg" | "local" | "ver")),
            "package import mode must not include general Typst rules or snippets"
        );
        assert_eq!(merged[0].label, "cetz");
        assert!(merged[0].version_pill.is_some());
        assert!(merged[0].example.starts_with("#import \"@preview/cetz:"));

        let acceptance = merged[0].to_acceptance();
        assert_eq!(
            acceptance.replace_range_bytes,
            Some((ctx.replace_start_byte, ctx.replace_end_byte))
        );
        assert!(!acceptance.keep_open);
        assert!(acceptance.insert_text.starts_with("@preview/cetz:"));
        assert!(!acceptance.insert_text.ends_with('"'));

        // Typing into the popup filter box overrides the package filter live.
        let filtered_state = TypstAssistState {
            query: "fletcher".to_owned(),
            ..state
        };
        let filtered = merge_assist_items(&filtered_state);
        assert!(!filtered.is_empty());
        assert_eq!(filtered[0].label, "fletcher");
    }

    #[test]
    fn package_namespace_and_version_picker_modes_produce_clean_acceptances() {
        // 1. Namespace picker (`#import "@"`): `@preview/` keeps popup open.
        let ns_src = "#import \"@\"";
        let ns_ctx = detect_package_import_context(ns_src, ns_src.len() - 1).unwrap();
        let ns_state = TypstAssistState {
            open: true,
            package_ctx: Some(ns_ctx.clone()),
            ..Default::default()
        };
        let ns_items = merge_assist_items(&ns_state);
        assert!(!ns_items.is_empty());
        assert_eq!(ns_items[0].label, "@preview/");
        let ns_accept = ns_items[0].to_acceptance();
        assert_eq!(ns_accept.insert_text, "@preview/");
        assert_eq!(
            ns_accept.replace_range_bytes,
            Some((ns_ctx.replace_start_byte, ns_ctx.replace_end_byte))
        );
        assert!(ns_accept.keep_open);

        // 2. Version picker (`#import "@preview/cetz:0.3"`): `ver` badges & surgical range.
        let ver_src = "#import \"@preview/cetz:0.3\"";
        let ver_ctx = detect_package_import_context(ver_src, ver_src.len() - 1).unwrap();
        let ver_state = TypstAssistState {
            open: true,
            query: "cetz:0.3".to_owned(),
            package_ctx: Some(ver_ctx.clone()),
            ..Default::default()
        };
        let ver_items = merge_assist_items(&ver_state);
        assert!(!ver_items.is_empty());
        assert!(ver_items.iter().all(|i| i.kind_pill == "ver"));
        assert!(
            ver_items
                .iter()
                .all(|i| i.insert_text.starts_with("@preview/cetz:0.3"))
        );
        let ver_accept = ver_items[0].to_acceptance();
        assert_eq!(
            ver_accept.replace_range_bytes,
            Some((ver_ctx.replace_start_byte, ver_ctx.replace_end_byte))
        );
        assert!(!ver_accept.keep_open);

        // 3. Version chip click builder respects closing quote presence.
        let chip_closed =
            build_version_chip_acceptance("preview", "cetz", "0.4.2", true, Some((9, 21)));
        assert_eq!(chip_closed.insert_text, "@preview/cetz:0.4.2");
        assert_eq!(chip_closed.replace_range_bytes, Some((9, 21)));
        assert!(!chip_closed.keep_open);

        let chip_open =
            build_version_chip_acceptance("preview", "cetz", "0.4.2", false, Some((9, 21)));
        assert_eq!(chip_open.insert_text, "@preview/cetz:0.4.2\"");
    }
}
