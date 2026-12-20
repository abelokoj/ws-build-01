//! Unified syntax highlighting compositor, rainbow brackets, code folding, structural outline,
//! sticky-scroll scopes, and syntax-aware prose word count for Ecclesia Editor.

#![forbid(unsafe_code)]

pub mod compositor;
pub mod prose;
pub mod structure;

pub use compositor::{
    BracketMatch, ColorLiteral, HighlightLayer, HighlightSpan, SemanticModifier, SemanticTokenKind,
    SyntaxStyleKind, compose_highlights, detect_color_literals, find_rainbow_brackets,
};
pub use prose::{ProseMetrics, WordGoal, analyze_prose};
pub use structure::{
    BreadcrumbItem, FoldKind, FoldRange, OutlineSymbol, SymbolKind, compute_breadcrumbs,
    compute_fold_ranges, compute_sticky_scopes, extract_outline,
};
