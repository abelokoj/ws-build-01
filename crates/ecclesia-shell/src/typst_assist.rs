//! VS Code-style Typst Autocomplete and Command Documentation & Help Popup.
//!
//! Merges four live completion & documentation sources into one ranked, keyboard-navigable popup:
//! 1. Live `tinymist lsp` completions (distinguishing `"lsp·snip"` vs `"lsp"`),
//! 2. Context-aware `TypstSnippets` / `typst-math` + workspace `.code-snippets` via
//!    [`ecclesia_typst::match_typst_snippets`] (with `@`-Greek strictly scoped to math mode),
//! 3. Workspace bibliography citations (`@bibkey` from `.bib` / Hayagriva `.yml`),
//! 4. Ecclesia's instant offline Typst command catalog (`ecclesia_typst::complete_typst_prefix`),
//!
//! plus live Tinymist Periscope SVG hover previews in the right documentation pane.

use std::collections::HashSet;

use ecclesia_typst::{
    BibEntry, LspCompletionItem, LspHoverInfo, OwnedTypstSnippet, TypstCursorContext,
    TypstDocEntry, complete_typst_prefix, match_typst_snippets, typst_command_catalog,
};
use ecclesia_ui::controls::{ButtonVariant, action_button, close_action_button, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Maximum context-aware Typst snippets merged per popup query.
const MAX_SNIPPET_COMPLETIONS: usize = 12;

/// Maximum workspace bibliography citations merged per popup query.
const MAX_BIB_COMPLETIONS: usize = 12;

/// Maximum offline catalog completions merged alongside live `tinymist lsp` items.
const MAX_OFFLINE_COMPLETIONS: usize = 14;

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
        }
    }
}

/// Normalized completion + documentation row merging live LSP, snippets, citations, and docs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MergedAssistItem {
    label: String,
    kind_pill: String,
    trigger_pill: Option<String>,
    subtitle: Option<String>,
    category_label: String,
    source_label: &'static str,
    signature: String,
    summary: String,
    details: String,
    example: String,
    insert_text: String,
}

impl MergedAssistItem {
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
            "lsp·snip".to_owned()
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
            subtitle: None,
            category_label,
            source_label,
            signature,
            summary,
            details: String::new(),
            example: insert_text.clone(),
            insert_text,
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
            format!("Triggers: {aliases} · Scope: {:?}", snippet.scope)
        } else {
            format!("Trigger: {primary_trigger} · Scope: {:?}", snippet.scope)
        };
        Self {
            label,
            kind_pill: "snip".to_owned(),
            trigger_pill: Some(primary_trigger),
            subtitle: None,
            category_label: snippet.category.clone(),
            source_label: "Typst Snippet",
            signature: aliases,
            summary: snippet.description.clone(),
            details,
            example: expanded.clone(),
            insert_text: expanded,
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
            subtitle: Some(citation_line.clone()),
            category_label: entry_kind.clone(),
            source_label: "Bibliography",
            signature: format!("{cite}  [{entry_kind}]"),
            summary: citation_line,
            details: detail_parts.join("\n"),
            example: format!("As demonstrated in {cite}, ..."),
            insert_text: cite,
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
            subtitle: None,
            category_label: entry.category.to_owned(),
            source_label: "Typst Reference",
            signature: entry.signature.to_owned(),
            summary: entry.summary.to_owned(),
            details: entry.details.to_owned(),
            example: entry.example.to_owned(),
            insert_text,
        }
    }
}

/// Formats a [`BibEntry`] as `"author (year) — title"` for popup rows and docs preview.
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
        out.push_str(" — ");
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

/// Merges deduplicated live LSP items, context-aware Typst snippets, workspace bibliography
/// citations, and offline Typst command completions.
fn merge_assist_items(state: &TypstAssistState) -> Vec<MergedAssistItem> {
    let mut merged = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let trimmed = state.query.trim();
    let query_lower = trimmed.to_ascii_lowercase();

    // 1. Live `tinymist lsp` completions (preserving `is_snippet` badge `"lsp·snip"` vs `"lsp"`).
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

/// Renders the floating VS Code-style Typst Autocomplete & Command Documentation popup.
pub(crate) fn typst_assist_popup(
    assist: Signal<TypstAssistState>,
    on_insert: impl Fn(String) + Copy + 'static,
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

    // Keyboard navigation while the Typst Autocomplete & Command Help popup is mounted:
    // Up / Down move selection; Tab accepts the highlighted command snippet.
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
                on_insert(item.insert_text);
                on_close();
            }
        },
    );

    view()
        .absolute()
        .bottom(px(40.0))
        .left_0()
        .right_0()
        .items_center()
        .child(
            view()
                .w(px(680.0))
                .rounded(px(12.0))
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
                        .child(icon_view(Icon::Code, 15.0))
                        .child(
                            text("Typst Autocomplete & Command Help")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            cursor_ctx_badge(assist.with(|a| a.cursor_ctx))
                        }))
                        .child(pill_badge(move || {
                            let q = assist.with(|a| a.query.clone());
                            if q.trim().is_empty() {
                                "All commands".to_owned()
                            } else {
                                format!("filter: {q}")
                            }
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
                                        on_insert(item.insert_text);
                                        on_close();
                                    }
                                })
                                .placeholder(
                                    "Filter Typst commands, snippets (FRAC, @a), or @citations...",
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
                // Two-Column Body: Left completion list + Right Command Documentation Viewer
                .child(
                    view()
                        .flex_row()
                        .h(px(320.0))
                        // Left Column: Scrollable Completion List (280px)
                        .child(
                            scroll()
                                .smooth_wheel(true)
                                .w(px(280.0))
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
                                                text("No matching Typst completions.")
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
                                                    item.label.clone(),
                                                )
                                            },
                                            move |row_sig, _pos| {
                                                let (row_idx, item) = row_sig.get_untracked();
                                                let insert_on_double = item.insert_text.clone();
                                                let insert_on_btn = item.insert_text.clone();
                                                let a11y_row = format!(
                                                    "Select {} ({})",
                                                    item.label, item.kind_pill
                                                );
                                                let a11y_insert =
                                                    format!("Insert {}", item.label);
                                                let trigger_pill = item.trigger_pill;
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

                                                let mut row_content = view()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .min_w(px(0.0))
                                                    .flex_1()
                                                    .child(main_row);

                                                if let Some(sub) = subtitle {
                                                    let compact_sub: String =
                                                        sub.chars().take(48).collect();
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
                                                                    on_insert(
                                                                        insert_on_double.clone(),
                                                                    );
                                                                    on_close();
                                                                } else {
                                                                    assist.update(|a| {
                                                                        a.selected_index = row_idx;
                                                                    });
                                                                }
                                                            })
                                                            .accessibility_label(a11y_row)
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
                                                                on_insert(insert_on_btn.clone());
                                                                on_close();
                                                            })
                                                            .accessibility_label(a11y_insert)
                                                            .px(px(5.0))
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(
                                                                text("+")
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    )
                                            },
                                        )),
                                ),
                        )
                        // Right Column: Scrollable Command Documentation & Live Periscope Hover Viewer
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
                                                a.lsp_hover.as_ref().is_some_and(|h| {
                                                    !h.contents.trim().is_empty()
                                                        || h.periscope_svg_uri
                                                            .as_deref()
                                                            .is_some_and(|u| !u.trim().is_empty())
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
                                                            .bg(move || theme().background)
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
                                    // Selected command documentation panel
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
                                                                    .map(|i| i.label)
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
                                                // Monospace Signature Box
                                                .child(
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
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().foreground
                                                            }),
                                                        ),
                                                )
                                                // Summary & Detailed Parameter Help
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
                                                            "Insert Command",
                                                            ButtonVariant::Primary,
                                                            move || {
                                                                if let Some(item) =
                                                                    selected_item.get_untracked()
                                                                {
                                                                    on_insert(item.insert_text);
                                                                    on_close();
                                                                }
                                                            },
                                                        )),
                                                )
                                        },
                                    ))
                                    .child(when(
                                        move || selected_item.with(Option::is_none),
                                        move || {
                                            text("Type a Typst prefix, snippet trigger, or @citation above to inspect documentation and insert.")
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

    use ecclesia_typst::SnippetScope;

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
        assert_eq!(merged[0].kind_pill, "lsp·snip");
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
        assert_eq!(bib.summary, "Donald E. Knuth (1984) — The TeXbook");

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
}
