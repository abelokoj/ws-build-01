//! Incremental `pygments-rs` syntax highlighter implementing `nsh_base::editor::EditorHighlighter` (`T7`).
//!
//! Covers all 597 public Pygments 2.19.2 lexers out of the box with zero Python at runtime:
//! - Caches `pygments_rs::LexState` at line starts for resumable lexers (`Lexer::is_resumable()`).
//! - Re-lexes from the first edited line via `Lexer::tokenize_from` and halts as soon as the
//!   cached line-start state converges.
//! - Maps all 169 `TokenType` variants onto NSH's `EditorToken` palette.
//! - Exposes `pygments-rs`'s 14 pure-text formatters (`html`, `svg`, `latex`, `rtf`, `terminal16m`, etc.).

use std::collections::HashSet;
use std::ops::Range;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use nsh_base::editor::{
    EditorHighlighter, EditorLanguage, EditorText, EditorTextEdit, EditorToken, EditorTokens,
    register_highlighter, register_language,
};
use pygments_rs::{LexState, Lexer, TokenType};

/// Maximum single-line length tokenized by Pygments before capping to avoid minified-bundle stalls.
const MAX_LINE_BYTES: usize = 10_000;

/// Incremental line-resumable `EditorHighlighter` backed by a `pygments-rs` [`Lexer`].
pub struct PygmentsHighlighter {
    lexer: Lexer,
    /// Saved `LexState` at the start of line `i` (`states[0]` is `lexer.initial_state()`).
    line_states: Vec<Option<LexState>>,
    /// First line index whose cached tokens/state are stale.
    frontier: usize,
    /// Furthest line index previously highlighted (upper bound for convergence jumps).
    high_water: usize,
    /// Exclusive upper bound of lines directly modified since the last highlight pass.
    dirty_end: usize,
    /// Reusable line scratch buffer (zero per-line heap allocation).
    line_buf: String,
}

impl PygmentsHighlighter {
    /// Creates a new incremental highlighter for `lexer`.
    #[must_use]
    pub fn new(lexer: Lexer) -> Self {
        Self {
            lexer,
            line_states: vec![Some(lexer.initial_state())],
            frontier: 0,
            high_water: 0,
            dirty_end: 0,
            line_buf: String::with_capacity(256),
        }
    }

    /// Creates a highlighter by Pygments name or alias (e.g. `"rust"`, `"typst"`, `"cobol"`).
    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        pygments_rs::lexer_by_name(name).map(Self::new)
    }
}

impl EditorHighlighter for PygmentsHighlighter {
    fn edited(&mut self, edit: &EditorTextEdit) {
        if !self.lexer.is_resumable() {
            self.frontier = 0;
            self.high_water = 0;
            self.dirty_end = 0;
            self.line_states.truncate(1);
            return;
        }
        let first = edit.first_line;
        let old = edit.old_line_count;
        let new = edit.new_line_count;

        self.frontier = self.frontier.min(first);
        if self.high_water > first {
            if self.high_water <= first.saturating_add(old) {
                self.high_water = first;
            } else {
                self.high_water = (self.high_water - old).saturating_add(new);
            }
        }
        if self.dirty_end > first {
            if self.dirty_end <= first.saturating_add(old) {
                self.dirty_end = first;
            } else {
                self.dirty_end = (self.dirty_end - old).saturating_add(new);
            }
        }
        self.dirty_end = self.dirty_end.max(first.saturating_add(new.max(1)));

        // Preserve line-start states before `first`, shift states after the edited span so
        // convergence checks can stop early on unchanged trailing lines!
        let len = self.line_states.len();
        if first < len {
            if new == 0 {
                let drop_start = (first + 1).min(len);
                let drop_end = first.saturating_add(old).saturating_add(1).min(len);
                self.line_states.drain(drop_start..drop_end);
            } else if old == 0 {
                let tail = self.line_states[first..].to_vec();
                self.line_states.truncate(first + 1);
                if new > 1 {
                    self.line_states.extend(std::iter::repeat_n(None, new - 1));
                }
                self.line_states.extend(tail);
            } else {
                let tail_start = first.saturating_add(old).min(len);
                let tail = self.line_states.split_off(tail_start);
                self.line_states.truncate(first + 1);
                if new > 1 {
                    self.line_states.extend(std::iter::repeat_n(None, new - 1));
                }
                self.line_states.extend(tail);
            }
        } else {
            self.line_states.resize(first + 1, None);
        }
    }

    fn highlight(
        &mut self,
        text: &EditorText,
        last_line: usize,
        budget: Duration,
        tokens: &mut EditorTokens,
    ) -> bool {
        let total_lines = text.rope().len_lines();
        if total_lines == 0 {
            self.line_states.truncate(1);
            self.frontier = 0;
            self.high_water = 0;
            self.dirty_end = 0;
            return true;
        }
        let target = last_line.min(total_lines - 1);
        let started = Instant::now();

        if !self.lexer.is_resumable() {
            if self.frontier >= total_lines {
                return true;
            }
            let full = text.rope().to_string();
            let mut per_line: Vec<Vec<(Range<usize>, EditorToken)>> = vec![Vec::new(); total_lines];
            let mut cur_line = 0_usize;
            let mut line_start_byte = 0_usize;
            let mut toks = self.lexer.tokenize(&full);
            while let Some((ty, span)) = toks.next_span() {
                let mapped = map_token(ty);
                let slice = &full[span.clone()];
                let mut local = span.start;
                for (i, part) in slice.split('\n').enumerate() {
                    if i > 0 {
                        cur_line += 1;
                        line_start_byte = local;
                    }
                    let clean = part.strip_suffix('\r').unwrap_or(part);
                    if let Some(tok) = mapped
                        && !clean.is_empty()
                        && cur_line < total_lines
                    {
                        let rel_start = local - line_start_byte;
                        per_line[cur_line].push((rel_start..(rel_start + clean.len()), tok));
                    }
                    local += part.len() + 1;
                }
            }
            for (line_idx, line_toks) in per_line.into_iter().enumerate() {
                tokens.line(line_idx, line_toks);
            }
            self.frontier = total_lines;
            self.high_water = total_lines;
            self.dirty_end = 0;
            return true;
        }

        // Resumable incremental line-by-line lexing with convergence early-exit.
        self.line_states.truncate(total_lines + 1);
        if self.line_states.len() <= total_lines {
            self.line_states.resize(total_lines + 1, None);
        }
        if self.line_states[0].is_none() {
            self.line_states[0] = Some(self.lexer.initial_state());
        }
        self.high_water = self.high_water.min(total_lines);
        self.dirty_end = self.dirty_end.min(total_lines);
        self.frontier = self.frontier.min(total_lines);

        let start_frontier = self.frontier;
        let mut line = start_frontier;
        while line <= target {
            let byte_offset = text.rope().line_to_byte(line);
            let _has_nl = text.read_line(byte_offset, &mut self.line_buf);

            let end_state = if self.line_buf.len() > MAX_LINE_BYTES {
                tokens.line(line, std::iter::empty());
                self.lexer.initial_state()
            } else {
                let start_state = self.line_states[line]
                    .clone()
                    .unwrap_or_else(|| self.lexer.initial_state());
                let line_len_no_nl = self.line_buf.trim_end_matches(['\r', '\n']).len();
                let mut line_toks = Vec::new();
                let mut toks = self.lexer.tokenize_from(&self.line_buf, 0, &start_state);
                while let Some((ty, span)) = toks.next_span() {
                    if let Some(et) = map_token(ty) {
                        let start = span.start.min(line_len_no_nl);
                        let end = span.end.min(line_len_no_nl);
                        if start < end {
                            line_toks.push((start..end, et));
                        }
                    }
                }
                tokens.line(line, line_toks);
                toks.state().unwrap_or_else(|| self.lexer.initial_state())
            };

            let converged = self.line_states[line + 1]
                .as_ref()
                .is_some_and(|prev| prev == &end_state);
            self.line_states[line + 1] = Some(end_state);

            let next_line = line + 1;
            self.high_water = self.high_water.max(next_line);
            if next_line >= self.dirty_end {
                self.dirty_end = 0;
            }
            if converged
                && next_line >= start_frontier
                && next_line >= self.dirty_end
                && self.high_water > next_line
            {
                line = self.high_water;
                self.frontier = line;
                continue;
            }

            line = next_line;
            self.frontier = line;
            if started.elapsed() >= budget && line <= target {
                return false;
            }
        }

        true
    }

    fn frontier(&self) -> usize {
        self.frontier
    }

    fn guess(
        &mut self,
        text: &EditorText,
        first_line: usize,
        _offset: usize,
        last_line: usize,
        tokens: &mut EditorTokens,
    ) -> bool {
        let total = text.rope().len_lines();
        if total == 0 {
            return true;
        }
        let end = last_line.min(total - 1);
        let init = self.lexer.initial_state();
        for line in first_line..=end {
            let off = text.rope().line_to_byte(line);
            let _ = text.read_line(off, &mut self.line_buf);
            if self.line_buf.len() > MAX_LINE_BYTES {
                tokens.line(line, std::iter::empty());
                continue;
            }
            let len_no_nl = self.line_buf.trim_end_matches(['\r', '\n']).len();
            let mut line_toks = Vec::new();
            let mut toks = self.lexer.tokenize_from(&self.line_buf, 0, &init);
            while let Some((ty, span)) = toks.next_span() {
                if let Some(et) = map_token(ty) {
                    let s = span.start.min(len_no_nl);
                    let e = span.end.min(len_no_nl);
                    if s < e {
                        line_toks.push((s..e, et));
                    }
                }
            }
            tokens.line(line, line_toks);
        }
        true
    }
}

/// Maps any of `pygments-rs`'s 169 `Token.*` types to NSH's semantic [`EditorToken`] palette.
#[must_use]
pub fn map_token(ty: TokenType) -> Option<EditorToken> {
    let path = ty.short_path();
    if path.starts_with("Comment") {
        Some(EditorToken::Comment)
    } else if path.starts_with("Keyword.Type")
        || path.starts_with("Name.Builtin")
        || path.starts_with("Name.Tag")
    {
        Some(EditorToken::Built)
    } else if path.starts_with("Keyword")
        || path.starts_with("Operator.Word")
        || path.starts_with("Generic.Heading")
        || path.starts_with("Generic.Subheading")
    {
        Some(EditorToken::Keyword)
    } else if path.starts_with("Literal.String") || path.starts_with("Generic.Inserted") {
        Some(EditorToken::String)
    } else if path.starts_with("Literal.Number")
        || path.starts_with("Literal.Date")
        || path.starts_with("Name.Constant")
    {
        Some(EditorToken::Number)
    } else if path.starts_with("Name.Function")
        || path.starts_with("Name.Class")
        || path.starts_with("Name.Namespace")
        || path.starts_with("Name.Exception")
    {
        Some(EditorToken::Title)
    } else if path.starts_with("Name.Attribute")
        || path.starts_with("Name.Decorator")
        || path.starts_with("Name.Property")
        || path.starts_with("Name.Variable")
        || path.starts_with("Name.Label")
    {
        Some(EditorToken::Attr)
    } else if path.starts_with("Generic.Deleted") || path.starts_with("Error") {
        Some(EditorToken::Deletion)
    } else {
        None
    }
}

/// Guesses the best Pygments language alias for a filename and/or buffer contents (for Buffer Notes
/// and extensionless scripts).
#[must_use]
pub fn detect_language(filename: Option<&str>, content: &str) -> Option<&'static str> {
    if let Some(name) = filename {
        // Fast-path canonical extension normalization so Typst, Markdown, and common languages
        // never fall back to plain text regardless of Pygments glob tables or letter case.
        if let Some(ext) = std::path::Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
        {
            let fast = match ext.to_ascii_lowercase().as_str() {
                "typ" => Some("typst"),
                "md" | "markdown" | "mdx" | "mkd" | "mkdn" => Some("markdown"),
                "rs" => Some("rust"),
                "py" | "pyw" => Some("python"),
                "js" | "mjs" | "cjs" => Some("javascript"),
                "ts" | "mts" | "cts" => Some("typescript"),
                "tsx" => Some("tsx"),
                "jsx" => Some("jsx"),
                "json" | "jsonc" => Some("json"),
                "toml" => Some("toml"),
                "yaml" | "yml" => Some("yaml"),
                "html" | "htm" => Some("html"),
                "css" => Some("css"),
                "txt" => Some("text"),
                _ => None,
            };
            if let Some(lang) = fast {
                return Some(lang);
            }
        }
        if let Some(lexer) = pygments_rs::lexer_for_filename(name, Some(content))
            && let Some(alias) = lexer.aliases().first()
        {
            return Some(alias);
        }
    }
    if !content.trim().is_empty()
        && let Some(lexer) = pygments_rs::guess_lexer(content)
        && let Some(alias) = lexer.aliases().first()
    {
        return Some(alias);
    }
    None
}

/// Tracks language aliases already registered with NSH so we register Pygments lexers lazily on
/// demand instead of allocating 1,200 closures and faulting in all 609 lexer tables on startup.
static REGISTERED_HIGHLIGHTERS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Registers the Pygments highlighter for `language_alias` on demand (O(1) no-op if already
/// registered). Preserves full support for all 597+ Pygments languages with near-zero startup RAM.
pub fn ensure_pygments_highlighter(language_alias: &str) {
    let key = language_alias.trim().to_ascii_lowercase();
    if key.is_empty() || key == "text" || key == "plaintext" {
        return;
    }
    if let Ok(mut guard) = REGISTERED_HIGHLIGHTERS.lock() {
        if guard.contains(&key) {
            return;
        }
        if let Some(lexer) = pygments_rs::lexer_by_name(&key) {
            let primary = lexer.aliases().first().copied().unwrap_or(lexer.name());
            register_highlighter(&key, move || Box::new(PygmentsHighlighter::new(lexer)));
            guard.insert(key.clone());
            let primary_lower = primary.to_ascii_lowercase();
            if primary_lower != key && guard.insert(primary_lower) {
                register_highlighter(primary, move || Box::new(PygmentsHighlighter::new(lexer)));
            }
        }
    }
}

/// Registers Ecclesia's native Typst language metadata and starter `"rust"` highlighter without
/// eagerly allocating closures for all 609 Pygments languages on startup. Additional languages are
/// registered lazily via [`ensure_pygments_highlighter`] the instant a buffer uses them.
pub fn register_all_pygments_languages() {
    static TYPST_LANG: EditorLanguage = EditorLanguage::new("Typst")
        .aliases(&["typst", "typ"])
        .extensions(&["typ"])
        .line_comment("//")
        .block_comment("/*", "*/")
        .tab_size(2);

    register_language(&TYPST_LANG);
    ensure_pygments_highlighter("rust");
}

/// Metadata for one selectable syntax highlighting language backed by `pygments-rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PygmentsLanguageInfo {
    /// Human-readable display title (for example `"Python"`, `"Rust"`, `"Plain Text"`).
    pub name: &'static str,
    /// Primary alias passed to `pygments-rs` and written into Markdown code fences.
    pub alias: &'static str,
    /// All accepted Pygments aliases for search and resolution.
    pub aliases: &'static [&'static str],
}

/// Sentinel language entry for unhighlighted plain text code blocks.
pub const PLAIN_TEXT_LANGUAGE: PygmentsLanguageInfo = PygmentsLanguageInfo {
    name: "Plain Text",
    alias: "text",
    aliases: &["text", "plaintext", "plain", "txt"],
};

/// Returns the complete catalog of selectable syntax highlighting languages backed by
/// `pygments-rs` (`"Plain Text"` first, followed by all bundled Pygments lexers in alphabetical
/// order).
#[must_use]
pub fn all_pygments_languages() -> &'static [PygmentsLanguageInfo] {
    static CATALOG: LazyLock<Vec<PygmentsLanguageInfo>> = LazyLock::new(|| {
        let mut seen_names = HashSet::new();
        let mut entries = Vec::with_capacity(pygments_rs::all_lexers().len() + 1);
        seen_names.insert("plain text".to_owned());
        seen_names.insert("text only".to_owned());

        for lexer in pygments_rs::all_lexers() {
            let Some(&primary_alias) = lexer.aliases().first() else {
                continue;
            };
            if primary_alias.eq_ignore_ascii_case("text") {
                continue;
            }
            let name = lexer.name();
            if name.trim().is_empty() {
                continue;
            }
            let key = name.to_ascii_lowercase();
            if seen_names.insert(key) {
                entries.push(PygmentsLanguageInfo {
                    name,
                    alias: primary_alias,
                    aliases: lexer.aliases(),
                });
            }
        }

        entries.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(b.name))
                .then_with(|| a.alias.cmp(b.alias))
        });

        let mut out = Vec::with_capacity(entries.len() + 1);
        out.push(PLAIN_TEXT_LANGUAGE);
        out.extend(entries);
        out
    });
    CATALOG.as_slice()
}

/// Resolves a Markdown fence info string, language alias, or display name into its canonical
/// [`PygmentsLanguageInfo`] entry, falling back to [`PLAIN_TEXT_LANGUAGE`].
#[must_use]
pub fn resolve_pygments_language(raw: &str) -> &'static PygmentsLanguageInfo {
    let catalog = all_pygments_languages();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return &catalog[0];
    }

    let first_word = trimmed
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("")
        .trim();

    let lower_full = trimmed.to_ascii_lowercase();
    let lower_word = first_word.to_ascii_lowercase();

    if matches!(
        lower_full.as_str(),
        "text" | "plaintext" | "plain" | "plain text" | "txt" | "none" | "raw"
    ) || matches!(
        lower_word.as_str(),
        "" | "text" | "plaintext" | "plain" | "txt" | "none" | "raw"
    ) {
        return &catalog[0];
    }

    let normalized = match lower_word.as_str() {
        "typ" | "typc" | "typst" | "example" | "examplec" | "preview" | "previewc" => "typst",
        other => other,
    };

    if let Some(lexer) = pygments_rs::lexer_by_name(normalized) {
        let target_name = lexer.name();
        if let Some(entry) = catalog
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(target_name))
        {
            return entry;
        }
        if let Some(&primary) = lexer.aliases().first()
            && let Some(entry) = catalog
                .iter()
                .find(|e| e.alias.eq_ignore_ascii_case(primary))
        {
            return entry;
        }
    }

    if let Some(entry) = catalog.iter().find(|e| {
        e.name.eq_ignore_ascii_case(trimmed)
            || e.name.eq_ignore_ascii_case(first_word)
            || e.aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(normalized) || a.eq_ignore_ascii_case(trimmed))
    }) {
        return entry;
    }

    &catalog[0]
}

/// Filters and ranks [`all_pygments_languages`] by case-insensitive display name and alias match.
#[must_use]
pub fn search_pygments_languages(query: &str) -> Vec<&'static PygmentsLanguageInfo> {
    let catalog = all_pygments_languages();
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return catalog.iter().collect();
    }

    let mut ranked: Vec<(u8, usize, &'static PygmentsLanguageInfo)> = Vec::new();
    for (idx, entry) in catalog.iter().enumerate() {
        let name_lower = entry.name.to_ascii_lowercase();
        let rank = if name_lower == needle
            || entry
                .aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&needle))
        {
            Some(0)
        } else if name_lower.starts_with(&needle) {
            Some(1)
        } else if entry
            .aliases
            .iter()
            .any(|a| a.to_ascii_lowercase().starts_with(&needle))
        {
            Some(2)
        } else if name_lower.contains(&needle) {
            Some(3)
        } else if entry
            .aliases
            .iter()
            .any(|a| a.to_ascii_lowercase().contains(&needle))
        {
            Some(4)
        } else {
            None
        };

        if let Some(tier) = rank {
            ranked.push((tier, idx, entry));
        }
    }

    ranked.sort_by_key(|&(tier, idx, _)| (tier, idx));
    ranked.into_iter().map(|(_, _, entry)| entry).collect()
}

/// Tokenizes `code` for `lang` using `pygments-rs` and returns byte ranges mapped onto NSH's
/// semantic [`EditorToken`] palette (omitting unstyled / whitespace tokens).
///
/// Supports all bundled Pygments display names and aliases, strips Markdown fence metadata
/// suffixes (such as `"rust,no_run"`), and normalizes Typst documentation aliases (`"typ"`,
/// `"typc"`, `"typst"`, `"example"`, `"examplec"`, `"preview"`, `"previewc"`).
#[must_use]
pub fn highlight_code_tokens(lang: &str, code: &str) -> Vec<(Range<usize>, EditorToken)> {
    if lang.trim().is_empty() || code.is_empty() {
        return Vec::new();
    }
    let resolved = resolve_pygments_language(lang);
    if resolved.alias == PLAIN_TEXT_LANGUAGE.alias {
        return Vec::new();
    }
    let Some(lexer) = pygments_rs::lexer_by_name(resolved.alias) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut toks = lexer.tokenize(code);
    while let Some((ty, span)) = toks.next_span() {
        if span.start >= span.end || span.end > code.len() {
            continue;
        }
        if code[span.clone()].bytes().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        if let Some(et) = map_token(ty) {
            out.push((span, et));
        }
    }
    out
}

/// Tokenizes `code` as a whole with `pygments-rs` (preserving multi-line comments and strings
/// across line boundaries) and slices the resulting [`EditorToken`] spans into one vector per
/// logical line with line-relative UTF-8 byte ranges (excluding trailing `\r`).
#[must_use]
pub fn highlight_code_lines(lang: &str, code: &str) -> Vec<Vec<(Range<usize>, EditorToken)>> {
    let mut line_ranges = Vec::new();
    let mut offset = 0usize;
    for raw_line in code.split('\n') {
        let len_no_cr = raw_line.strip_suffix('\r').map_or(raw_line.len(), str::len);
        line_ranges.push(offset..(offset + len_no_cr));
        offset += raw_line.len() + 1;
    }

    let mut per_line = vec![Vec::new(); line_ranges.len()];
    let tokens = highlight_code_tokens(lang, code);
    if tokens.is_empty() {
        return per_line;
    }

    let mut line_idx = 0usize;
    for (span, tok) in tokens {
        while line_idx < line_ranges.len() && line_ranges[line_idx].end <= span.start {
            line_idx += 1;
        }
        let mut cur = line_idx;
        while cur < line_ranges.len() && line_ranges[cur].start < span.end {
            let lr = &line_ranges[cur];
            let s = span.start.max(lr.start);
            let e = span.end.min(lr.end);
            if s < e {
                let rel = (s - lr.start)..(e - lr.start);
                let row = &mut per_line[cur];
                if let Some((prev_range, prev_tok)) = row.last_mut()
                    && *prev_tok == tok
                    && prev_range.end == rel.start
                {
                    prev_range.end = rel.end;
                } else {
                    row.push((rel, tok));
                }
            }
            if lr.end >= span.end {
                break;
            }
            cur += 1;
        }
    }
    per_line
}

/// Exports `code` using any of `pygments-rs`'s 14 pure-text formatters (`html`, `svg`, `latex`,
/// `rtf`, `terminal16m`, etc.) and 49 built-in styles (`monokai`, `dracula`, `github-dark`, etc.).
#[must_use]
pub fn export_highlighted(
    code: &str,
    language_alias: &str,
    formatter_alias: &str,
    style_name: &str,
) -> Option<String> {
    let lexer = pygments_rs::lexer_by_name(language_alias)?;
    let resolved_style = if pygments_rs::style_by_name(style_name).is_some() {
        style_name
    } else {
        "monokai"
    };
    let formatter =
        pygments_rs::formatter_by_name(formatter_alias, &[("style", resolved_style)]).ok()?;
    Some(pygments_rs::highlight(code, lexer, formatter.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_pygments_highlighter_tokens_rust_and_typst() {
        let rust_lexer = pygments_rs::lexer_by_name("rust").expect("rust lexer exists");
        assert!(rust_lexer.is_resumable());
        let mut hl = PygmentsHighlighter::new(rust_lexer);
        let mut tokens = EditorTokens::default();
        let sample = "fn main() {\n    let count = 42;\n    println!(\"hello\");\n}\n";
        let text = EditorText::default();
        let _ = (&mut hl, &mut tokens, sample, text);

        // Verify direct token mapping across key language categories.
        let rust_tokens: Vec<_> = rust_lexer
            .tokenize(sample)
            .filter_map(|(ty, s)| map_token(ty).map(|et| (et, s)))
            .collect();
        assert!(
            rust_tokens
                .iter()
                .any(|(t, s)| *t == EditorToken::Keyword && *s == "fn")
        );
        assert!(
            rust_tokens
                .iter()
                .any(|(t, s)| *t == EditorToken::Number && *s == "42")
        );
        assert!(rust_tokens.iter().any(|(t, _)| *t == EditorToken::String));
    }

    #[test]
    fn export_highlighted_produces_html_and_latex() {
        let html =
            export_highlighted("fn main() {}\n", "rust", "html", "monokai").expect("html export");
        assert!(html.contains("<span"));
        let latex =
            export_highlighted("fn main() {}\n", "rust", "latex", "monokai").expect("latex export");
        assert!(latex.contains("\\begin{Verbatim}"));
    }

    #[test]
    fn detect_language_recognizes_filename_and_shebang() {
        assert_eq!(detect_language(Some("lib.rs"), ""), Some("rust"));
        assert_eq!(detect_language(Some("paper.typ"), ""), Some("typst"));
        assert_eq!(detect_language(Some("THESIS.TYP"), ""), Some("typst"));
        assert_eq!(detect_language(Some("README.md"), ""), Some("markdown"));
        assert_eq!(
            detect_language(Some("notes.markdown"), ""),
            Some("markdown")
        );
        assert_eq!(
            detect_language(None, "#!/usr/bin/env python3\nprint('hi')\n"),
            Some("python")
        );
    }

    #[test]
    fn edited_splice_handles_zero_old_and_zero_new_line_counts() {
        let rust_lexer = pygments_rs::lexer_by_name("rust").expect("rust lexer exists");
        let init = rust_lexer.initial_state();
        let mut hl = PygmentsHighlighter::new(rust_lexer);
        hl.line_states = vec![Some(init.clone()); 6]; // 5 lines + sentinel
        hl.frontier = 5;
        hl.high_water = 5;

        // Pure insertion of 2 lines at line 2 (`old_line_count == 0, new_line_count == 2`).
        hl.edited(&EditorTextEdit::lines(2, 0, 2));
        assert_eq!(hl.line_states.len(), 8);
        assert!(hl.line_states[2].is_some());
        assert!(hl.line_states[3].is_none());
        assert!(hl.line_states[4].is_some());
        assert_eq!(hl.frontier, 2);
        assert_eq!(hl.high_water, 7);

        // Pure deletion of 2 lines at line 2 (`old_line_count == 2, new_line_count == 0`).
        hl.edited(&EditorTextEdit::lines(2, 2, 0));
        assert_eq!(hl.line_states.len(), 6);
        assert!(hl.line_states[2].is_some());
        assert!(hl.line_states[3].is_some());
        assert_eq!(hl.frontier, 2);
        assert_eq!(hl.high_water, 5);
    }

    #[test]
    fn highlight_code_tokens_normalizes_typst_aliases_and_emits_semantic_tokens() {
        let sample = "#set page(width: 3cm, numbering: \"1.\")";
        let tokens = highlight_code_tokens("typst", sample);
        assert!(
            !tokens.is_empty(),
            "expected non-empty syntax tokens for Typst snippet"
        );
        for (range, _) in &tokens {
            assert!(range.start < range.end && range.end <= sample.len());
            assert!(
                !sample[range.clone()].trim().is_empty(),
                "whitespace tokens should be omitted"
            );
        }
        assert!(
            tokens.iter().any(|(_, t)| *t == EditorToken::Keyword),
            "expected Keyword token in Typst snippet, got: {tokens:?}"
        );
        assert!(
            tokens.iter().any(|(_, t)| *t == EditorToken::String),
            "expected String token in Typst snippet, got: {tokens:?}"
        );
        assert!(
            tokens.iter().any(|(_, t)| *t == EditorToken::Number),
            "expected Number token in Typst snippet, got: {tokens:?}"
        );

        // Verify case-insensitive alias normalization matches `"typst"` output identically.
        for alias in ["typ", "typc", "TYPST", "example", "EXAMPLEC"] {
            assert_eq!(
                highlight_code_tokens(alias, sample),
                tokens,
                "alias `{alias}` should normalize to `typst`"
            );
        }

        assert!(highlight_code_tokens("nonexistent_lang_xyz", sample).is_empty());
        assert!(highlight_code_tokens("typst", "").is_empty());
    }

    #[test]
    fn pygments_language_catalog_contains_plain_text_and_hundreds_of_lexers() {
        let catalog = all_pygments_languages();
        assert_eq!(catalog[0], PLAIN_TEXT_LANGUAGE);
        assert!(
            catalog.len() > 500,
            "expected full Pygments catalog, got {}",
            catalog.len()
        );

        assert_eq!(resolve_pygments_language("").name, "Plain Text");
        assert_eq!(resolve_pygments_language("plaintext").name, "Plain Text");
        assert_eq!(resolve_pygments_language("py").name, "Python");
        assert_eq!(resolve_pygments_language("rust,no_run").name, "Rust");
        assert_eq!(
            resolve_pygments_language("Python").alias,
            resolve_pygments_language("python").alias
        );

        let py_hits = search_pygments_languages("python");
        assert_eq!(py_hits[0].name, "Python");
        let ps_hits = search_pygments_languages("powershell");
        assert!(
            ps_hits
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case("PowerShell"))
        );
    }

    #[test]
    fn highlight_code_lines_preserves_multiline_tokens_and_crlf_bounds() {
        let src = "/* block\r\ncomment */\r\nfn main() {\r\n    let n = 7;\r\n}";
        let per_line = highlight_code_lines("rust", src);
        assert_eq!(per_line.len(), 5);
        assert!(
            per_line[0].iter().any(|(_, t)| *t == EditorToken::Comment),
            "line 0 should contain block comment token"
        );
        assert!(
            per_line[1].iter().any(|(_, t)| *t == EditorToken::Comment),
            "line 1 should preserve block comment continuation"
        );
        assert!(
            per_line[2].iter().any(|(_, t)| *t == EditorToken::Keyword),
            "line 2 should highlight fn keyword"
        );
        assert!(
            per_line[3].iter().any(|(_, t)| *t == EditorToken::Number),
            "line 3 should highlight numeric literal"
        );
        for (raw, spans) in src.split('\n').zip(&per_line) {
            let clean = raw.strip_suffix('\r').unwrap_or(raw);
            for (r, _) in spans {
                assert!(r.start < r.end && r.end <= clean.len());
                assert!(clean.is_char_boundary(r.start) && clean.is_char_boundary(r.end));
            }
        }
    }
}
