//! Editor integration, universal `pygments-rs` highlighting, and real-time word count (`T7`).

pub mod pygments_hl;
pub mod word_count;

pub use pygments_hl::{
    PLAIN_TEXT_LANGUAGE, PygmentsHighlighter, PygmentsLanguageInfo, all_pygments_languages,
    detect_language, ensure_pygments_highlighter, export_highlighted, highlight_code_lines,
    highlight_code_tokens, map_token, register_all_pygments_languages, resolve_pygments_language,
    search_pygments_languages,
};
pub use word_count::DocumentMetrics;

/// Returns the number of public Pygments lexers embedded in `pygments-rs`.
#[must_use]
pub fn bundled_pygments_lexer_count() -> usize {
    pygments_rs::all_lexers().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pygments_rs_exposes_all_597_lexers() {
        assert!(bundled_pygments_lexer_count() >= 597);
    }
}
