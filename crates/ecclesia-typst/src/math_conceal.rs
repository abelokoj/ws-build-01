//! Pure-Rust inline Typst math concealing engine and color swatch detector.
//!
//! Delivers full feature parity with `supersurviveur/typst-math` (resolving
//! upstream comment-nesting, raw-block, UTF-16 column, `#sym.*` boundary,
//! multiline-span, string-literal, and longest-match bugs) with zero external
//! dependencies beyond `std` and `serde`. Every emitted [`MathConcealSpan`]
//! satisfies NSH `EditorDecoration::label` invariants: strictly single-line,
//! non-empty, non-overlapping, and sorted by `(line, start_col_utf16)`.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Concealing complexity level controlling which Typst math constructs are replaced.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash, Serialize, Deserialize,
)]
pub enum MathConcealMode {
    /// Disable inline math concealing entirely.
    Off,
    /// Conceal Typst `sym.*` symbols, math shorthands, line breaks, and optional spaces/quotes.
    Basic,
    /// `Basic` plus `cal`/`frak`/`bb` math alphabets and superscript/subscript attachments.
    Medium,
    /// `Medium` plus single-letter combining accents, `abs`, `norm`, and `sqrt`.
    #[default]
    Complex,
}

/// Semantic category for concealed Typst math tokens, used for syntax-aware label styling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MathSymCategory {
    /// Keyword-like math operators and quantifiers (`dif`, `qed`, `Re`, `Im`, `forall`, `exists`).
    Keyword,
    /// Mathematical constants and numeric glyphs (`infinity`, `oo`, `degree`, `percent`).
    Number,
    /// Comparison, equality, order, and relation symbols (`eq.not`, `lt.eq`, `approx`, `subset.eq`).
    Comparison,
    /// Binary/unary operators, arrows, harpoons, and differential symbols (`plus.minus`, `arrow.r`).
    Operator,
    /// Lowercase Greek, Hebrew, and special math letters (`alpha`, `aleph`, `ell`, `planck`).
    Letter,
    /// Uppercase Greek letters and big n-ary operators (`Gamma`, `Omega`, `sum`, `integral`).
    BigLetter,
    /// Number sets and set-theoretic symbols (`RR`, `NN`, `ZZ`, `emptyset`, `union`, `sect`).
    Set,
    /// Typst explicit whitespace and invisible joiner symbols (`space.quad`, `space.thin`, `zws`).
    Space,
    /// String literal quotes inside math expressions.
    StringLit,
    /// Delimiters, shapes, punctuation, and general symbols.
    #[default]
    Default,
}

/// Visual rendering style hint mapped onto NSH `EditorDecoration::label`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MathSpanStyle {
    /// Standard inline Unicode symbol replacement.
    #[default]
    Normal,
    /// Tall n-ary big operator (`∫`, `∬`, `∭`, `∮`, `∑`, `∏`, `⋃`, `⋂`, etc.).
    BigOperator,
    /// Differential symbol (`dif` -> upright `d` with tight optical kerning toward its variable).
    Differential,
    /// Superscript attachment (`^...`).
    Superscript,
    /// Subscript attachment (`_...`).
    Subscript,
    /// Styled visible whitespace pill (`space.*`).
    SpacePill,
    /// Hidden delimiter or quote rendered with an empty replacement string.
    Hidden,
}

/// Nesting depth and vertical placement tier of a math conceal span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MathScriptLevel {
    /// Main baseline expression (`1.0x`).
    #[default]
    Baseline,
    /// Level-1 superscript (`x^2`, `e^(-x)`, `integral^infinity`).
    Sup1,
    /// Level-1 subscript (`x_0`, `integral_0`, `sum_(i=1)`).
    Sub1,
    /// Level-2 superscript inside a superscript (`2` in `e^(-x^2)`, `n` in `2^(2^n)`).
    SupSup,
    /// Level-2 subscript inside a superscript (`1` in `e^(a_1)`).
    SupSub,
    /// Level-2 superscript inside a subscript (`2` in `x_(a^2)`).
    SubSup,
    /// Level-2 subscript inside a subscript (`k` in `x_(i_k)`).
    SubSub,
}

impl MathScriptLevel {
    /// Transitions into a child superscript (`is_sup = true`) or subscript (`is_sup = false`).
    #[must_use]
    pub const fn push(self, is_sup: bool) -> Self {
        match (self, is_sup) {
            (Self::Baseline, true) => Self::Sup1,
            (Self::Baseline, false) => Self::Sub1,
            (Self::Sup1 | Self::SupSup | Self::SupSub, true) => Self::SupSup,
            (Self::Sup1 | Self::SupSup | Self::SupSub, false) => Self::SupSub,
            (Self::Sub1 | Self::SubSup | Self::SubSub, true) => Self::SubSup,
            (Self::Sub1 | Self::SubSup | Self::SubSub, false) => Self::SubSub,
        }
    }

    /// Returns `true` when this level sits on the superscript side of its parent.
    #[must_use]
    pub const fn is_superscript(self) -> bool {
        matches!(self, Self::Sup1 | Self::SupSup | Self::SubSup)
    }

    /// Returns `true` when this level is a second-order nested script (`SupSup`/`SupSub`/`SubSup`/`SubSub`).
    #[must_use]
    pub const fn is_nested(self) -> bool {
        matches!(
            self,
            Self::SupSup | Self::SupSub | Self::SubSup | Self::SubSub
        )
    }
}

/// Kind of mathematical base to which a script attaches, guiding limit elevation and kerning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MathLimitBase {
    /// Regular variable, symbol, or parenthesized base (`x_i^2`, `e^(-x^2)`).
    #[default]
    Normal,
    /// Slanted integral operator (`∫`, `∬`, `∭`, `∮`, ...): lower limit tucks left and upper limit
    /// shifts slightly right to hug the italic hooks.
    SlantedIntegral,
    /// Tall upright n-ary operator (`∑`, `∏`, `⋃`, `⋂`, `⋀`, `⋁`, ...): tall limit elevation with
    /// horizontal centering for paired limits.
    UprightBigOp,
}

/// Typographic positioning metadata attached to a [`MathConcealSpan`] for GPU script layout,
/// nested exponents (`e^(-x^2)`), and paired vertical limit stacking (`integral_0^infinity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct MathScriptLayout {
    /// Nesting tier (`Baseline`, `Sup1`, `Sub1`, `SupSup`, `SupSub`, `SubSup`, `SubSub`).
    pub level: MathScriptLevel,
    /// Kind of base the script attaches to (`Normal`, `SlantedIntegral`, `UprightBigOp`).
    pub base: MathLimitBase,
    /// `true` on the first span of the second half of a paired `_sub^sup` / `^sup_sub` attachment
    /// so the renderer pulls it horizontally back over its peer limit.
    pub paired_stack_start: bool,
    /// `true` on the last span of a paired second limit when it may need right-margin padding to
    /// clear a wider first limit.
    pub paired_stack_end: bool,
    /// Estimated advance width in milli-ems (`1000 = 1.0 em` of base editor font) of the first
    /// limit when `paired_stack_start` or `paired_stack_end` is `true`.
    pub peer_width_milli_em: u16,
    /// Estimated advance width in milli-ems (`1000 = 1.0 em` of base editor font) of this second
    /// limit when `paired_stack_start` or `paired_stack_end` is `true`.
    pub own_width_milli_em: u16,
}

/// User-defined custom symbol override checked prior to the built-in Typst `sym.*` table.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomMathSymbol {
    /// Typst symbol identifier without leading `sym.` (e.g., `"myop"` or `"arrow.custom"`).
    pub name: String,
    /// Inline replacement string rendered in place of the identifier.
    pub symbol: String,
    /// Semantic styling category applied to the replacement label.
    pub category: MathSymCategory,
}

/// Configuration for the inline Typst math concealing engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MathConcealConfig {
    /// Master switch enabling or disabling concealing.
    pub enabled: bool,
    /// Concealing complexity tier (`Off`, `Basic`, `Medium`, `Complex`).
    pub mode: MathConcealMode,
    /// Conceal `#sym.<name>` expressions in markup outside `$...$` math blocks.
    pub render_outside_math: bool,
    /// Render Typst `space.*` and joiner symbols as [`MathSpanStyle::SpacePill`] labels.
    pub render_spaces: bool,
    /// Hide unnecessary grouping parentheses (e.g., around fraction operands and nested scripts).
    pub hide_unnecessary_delimiters: bool,
    /// Hide surrounding `"` quotes on string literals inside math blocks.
    pub hide_string_quotes: bool,
    /// Number of lines above and below active cursors/selections to reveal raw source.
    pub reveal_offset: u32,
    /// Symbol or shorthand names excluded from concealing (e.g., `"alpha"`, `"->"`).
    pub blacklist: Vec<String>,
    /// Custom symbol definitions checked before the built-in symbol table.
    pub custom_symbols: Vec<CustomMathSymbol>,
}

impl Default for MathConcealConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: MathConcealMode::Complex,
            render_outside_math: true,
            render_spaces: false,
            hide_unnecessary_delimiters: false,
            hide_string_quotes: false,
            reveal_offset: 0,
            blacklist: Vec::new(),
            custom_symbols: Vec::new(),
        }
    }
}

/// A single-line inline math conceal decoration span aligned to UTF-16 editor columns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MathConcealSpan {
    /// 0-based line index in the source buffer.
    pub line: u32,
    /// 0-based inclusive start column measured in UTF-16 code units.
    pub start_col_utf16: u32,
    /// 0-based exclusive end column measured in UTF-16 code units.
    pub end_col_utf16: u32,
    /// Inclusive UTF-8 byte offset in the source buffer.
    pub byte_start: usize,
    /// Exclusive UTF-8 byte offset in the source buffer.
    pub byte_end: usize,
    /// Replacement Unicode string rendered inline.
    pub replacement: String,
    /// Semantic styling category for the replacement label.
    pub category: MathSymCategory,
    /// Visual presentation style for the replacement label.
    pub style: MathSpanStyle,
    /// Multi-level script elevation and paired limit stacking layout metadata.
    #[serde(default)]
    pub script: MathScriptLayout,
}

/// A parsed Typst color literal (`rgb`, `luma`, `oklch`) with its single-line UTF-16 span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstColorSwatch {
    /// 0-based line index in the source buffer.
    pub line: u32,
    /// 0-based inclusive start column measured in UTF-16 code units.
    pub start_col_utf16: u32,
    /// 0-based exclusive end column measured in UTF-16 code units.
    pub end_col_utf16: u32,
    /// Inclusive UTF-8 byte offset in the source buffer.
    pub byte_start: usize,
    /// Exclusive UTF-8 byte offset in the source buffer.
    pub byte_end: usize,
    /// Red channel in `0..=255`.
    pub r: u8,
    /// Green channel in `0..=255`.
    pub g: u8,
    /// Blue channel in `0..=255`.
    pub b: u8,
    /// Alpha channel in `0..=255`.
    pub a: u8,
}

/// Strictly lexicographically sorted static table of core Typst `sym.*` symbols.
///
/// Binary searched via [`lookup_math_symbol`] in `O(log N)` time with zero startup allocation.
const TYPST_MATH_SYMBOLS: &[(&str, &str, MathSymCategory)] = &[
    // --- Uppercase double-struck sets, Greek uppercase, and Re/Im ---
    ("AA", "𝔸", MathSymCategory::Set),
    ("Alpha", "Α", MathSymCategory::BigLetter),
    ("BB", "𝔹", MathSymCategory::Set),
    ("Beta", "Β", MathSymCategory::BigLetter),
    ("CC", "ℂ", MathSymCategory::Set),
    ("Chi", "Χ", MathSymCategory::BigLetter),
    ("DD", "𝔻", MathSymCategory::Set),
    ("Delta", "Δ", MathSymCategory::BigLetter),
    ("Digamma", "Ϝ", MathSymCategory::BigLetter),
    ("EE", "𝔼", MathSymCategory::Set),
    ("Epsilon", "Ε", MathSymCategory::BigLetter),
    ("Eta", "Η", MathSymCategory::BigLetter),
    ("FF", "𝔽", MathSymCategory::Set),
    ("GG", "𝔾", MathSymCategory::Set),
    ("Gamma", "Γ", MathSymCategory::BigLetter),
    ("HH", "ℍ", MathSymCategory::Set),
    ("II", "𝕀", MathSymCategory::Set),
    ("Im", "ℑ", MathSymCategory::Keyword),
    ("Iota", "Ι", MathSymCategory::BigLetter),
    ("JJ", "𝕁", MathSymCategory::Set),
    ("KK", "𝕂", MathSymCategory::Set),
    ("Kai", "Ϗ", MathSymCategory::BigLetter),
    ("Kappa", "Κ", MathSymCategory::BigLetter),
    ("LL", "𝕃", MathSymCategory::Set),
    ("Lambda", "Λ", MathSymCategory::BigLetter),
    ("MM", "𝕄", MathSymCategory::Set),
    ("Mu", "Μ", MathSymCategory::BigLetter),
    ("NN", "ℕ", MathSymCategory::Set),
    ("Nu", "Ν", MathSymCategory::BigLetter),
    ("OO", "𝕆", MathSymCategory::Set),
    ("Omega", "Ω", MathSymCategory::BigLetter),
    ("Omega.inv", "℧", MathSymCategory::BigLetter),
    ("Omicron", "Ο", MathSymCategory::BigLetter),
    ("PP", "ℙ", MathSymCategory::Set),
    ("Phi", "Φ", MathSymCategory::BigLetter),
    ("Pi", "Π", MathSymCategory::BigLetter),
    ("Psi", "Ψ", MathSymCategory::BigLetter),
    ("QQ", "ℚ", MathSymCategory::Set),
    ("RR", "ℝ", MathSymCategory::Set),
    ("Re", "ℜ", MathSymCategory::Keyword),
    ("Rho", "Ρ", MathSymCategory::BigLetter),
    ("SS", "𝕊", MathSymCategory::Set),
    ("Sigma", "Σ", MathSymCategory::BigLetter),
    ("TT", "𝕋", MathSymCategory::Set),
    ("Tau", "Τ", MathSymCategory::BigLetter),
    ("Theta", "Θ", MathSymCategory::BigLetter),
    ("UU", "𝕌", MathSymCategory::Set),
    ("Upsilon", "Υ", MathSymCategory::BigLetter),
    ("VV", "𝕍", MathSymCategory::Set),
    ("WW", "𝕎", MathSymCategory::Set),
    ("XX", "𝕏", MathSymCategory::Set),
    ("Xi", "Ξ", MathSymCategory::BigLetter),
    ("YY", "𝕐", MathSymCategory::Set),
    ("ZZ", "ℤ", MathSymCategory::Set),
    ("Zeta", "Ζ", MathSymCategory::BigLetter),
    // --- Lowercase symbols (strictly sorted by ASCII/UTF-8 byte order) ---
    ("acute", "´", MathSymCategory::Default),
    ("acute.double", "˝", MathSymCategory::Default),
    ("alef", "א", MathSymCategory::Letter),
    ("aleph", "א", MathSymCategory::Letter),
    ("alpha", "α", MathSymCategory::Letter),
    ("amp", "&", MathSymCategory::Default),
    ("amp.inv", "⅋", MathSymCategory::Operator),
    ("and", "∧", MathSymCategory::Operator),
    ("and.big", "⋀", MathSymCategory::BigLetter),
    ("and.curly", "⋏", MathSymCategory::Operator),
    ("and.dot", "⟑", MathSymCategory::Operator),
    ("and.double", "⩓", MathSymCategory::Operator),
    ("angle", "∠", MathSymCategory::Operator),
    ("angle.acute", "⦟", MathSymCategory::Operator),
    ("angle.arc", "∡", MathSymCategory::Operator),
    ("angle.arc.rev", "⦛", MathSymCategory::Operator),
    ("angle.l", "⟨", MathSymCategory::Default),
    ("angle.obtuse", "⦦", MathSymCategory::Operator),
    ("angle.r", "⟩", MathSymCategory::Default),
    ("angle.rev", "⦣", MathSymCategory::Operator),
    ("angle.right", "∟", MathSymCategory::Operator),
    ("angle.right.arc", "⊾", MathSymCategory::Operator),
    ("angle.right.dot", "⦝", MathSymCategory::Operator),
    ("angle.right.rev", "⯾", MathSymCategory::Operator),
    ("angle.right.sq", "⦜", MathSymCategory::Operator),
    ("angle.s", "⦞", MathSymCategory::Operator),
    ("angle.spatial", "⟀", MathSymCategory::Operator),
    ("angle.spheric", "∢", MathSymCategory::Operator),
    ("angle.spheric.rev", "⦠", MathSymCategory::Operator),
    ("angle.spheric.t", "⦡", MathSymCategory::Operator),
    ("angstrom", "Å", MathSymCategory::Letter),
    ("approx", "≈", MathSymCategory::Comparison),
    ("approx.eq", "≊", MathSymCategory::Comparison),
    ("approx.not", "≉", MathSymCategory::Comparison),
    ("arrow.b", "↓", MathSymCategory::Operator),
    ("arrow.b.bar", "↧", MathSymCategory::Operator),
    ("arrow.b.curve", "⤵", MathSymCategory::Operator),
    ("arrow.b.dashed", "⇣", MathSymCategory::Operator),
    ("arrow.b.double", "⇓", MathSymCategory::Operator),
    ("arrow.b.quad", "⟱", MathSymCategory::Operator),
    ("arrow.b.stop", "⤓", MathSymCategory::Operator),
    ("arrow.b.turn", "↳", MathSymCategory::Operator),
    ("arrow.b.twohead", "↡", MathSymCategory::Operator),
    ("arrow.bl", "↙", MathSymCategory::Operator),
    ("arrow.br", "↘", MathSymCategory::Operator),
    ("arrow.ccw", "↺", MathSymCategory::Operator),
    ("arrow.ccw.half", "↶", MathSymCategory::Operator),
    ("arrow.cw", "↻", MathSymCategory::Operator),
    ("arrow.cw.half", "↷", MathSymCategory::Operator),
    ("arrow.l", "←", MathSymCategory::Operator),
    ("arrow.l.bar", "↤", MathSymCategory::Operator),
    ("arrow.l.curve", "⤶", MathSymCategory::Operator),
    ("arrow.l.dashed", "⇠", MathSymCategory::Operator),
    ("arrow.l.dotted", "⬸", MathSymCategory::Operator),
    ("arrow.l.double", "⇐", MathSymCategory::Operator),
    ("arrow.l.double.bar", "⤆", MathSymCategory::Operator),
    ("arrow.l.double.long", "⟸", MathSymCategory::Operator),
    ("arrow.l.double.long.bar", "⟽", MathSymCategory::Operator),
    ("arrow.l.double.not", "⇍", MathSymCategory::Operator),
    ("arrow.l.hook", "↩", MathSymCategory::Operator),
    ("arrow.l.long", "⟵", MathSymCategory::Operator),
    ("arrow.l.long.bar", "⟻", MathSymCategory::Operator),
    ("arrow.l.long.squiggly", "⬳", MathSymCategory::Operator),
    ("arrow.l.loop", "↫", MathSymCategory::Operator),
    ("arrow.l.not", "↚", MathSymCategory::Operator),
    ("arrow.l.open", "⇽", MathSymCategory::Operator),
    ("arrow.l.r", "↔", MathSymCategory::Operator),
    ("arrow.l.r.double", "⇔", MathSymCategory::Operator),
    ("arrow.l.r.double.long", "⟺", MathSymCategory::Operator),
    ("arrow.l.r.double.not", "⇎", MathSymCategory::Operator),
    ("arrow.l.r.long", "⟷", MathSymCategory::Operator),
    ("arrow.l.r.not", "↮", MathSymCategory::Operator),
    ("arrow.l.r.open", "⇿", MathSymCategory::Operator),
    ("arrow.l.r.wave", "↭", MathSymCategory::Operator),
    ("arrow.l.squiggly", "⇜", MathSymCategory::Operator),
    ("arrow.l.stop", "⇤", MathSymCategory::Operator),
    ("arrow.l.tail", "↢", MathSymCategory::Operator),
    ("arrow.l.triple", "⇚", MathSymCategory::Operator),
    ("arrow.l.turn", "↰", MathSymCategory::Operator),
    ("arrow.l.twohead", "↞", MathSymCategory::Operator),
    ("arrow.l.wave", "↜", MathSymCategory::Operator),
    ("arrow.ne", "↗", MathSymCategory::Operator),
    ("arrow.ne.double", "⇗", MathSymCategory::Operator),
    ("arrow.ne.sw", "⤡", MathSymCategory::Operator),
    ("arrow.nw", "↖", MathSymCategory::Operator),
    ("arrow.nw.double", "⇖", MathSymCategory::Operator),
    ("arrow.nw.se", "⤢", MathSymCategory::Operator),
    ("arrow.r", "→", MathSymCategory::Operator),
    ("arrow.r.bar", "↦", MathSymCategory::Operator),
    ("arrow.r.curve", "⤷", MathSymCategory::Operator),
    ("arrow.r.dashed", "⇢", MathSymCategory::Operator),
    ("arrow.r.dotted", "⤑", MathSymCategory::Operator),
    ("arrow.r.double", "⇒", MathSymCategory::Operator),
    ("arrow.r.double.bar", "⤇", MathSymCategory::Operator),
    ("arrow.r.double.long", "⟹", MathSymCategory::Operator),
    ("arrow.r.double.long.bar", "⟾", MathSymCategory::Operator),
    ("arrow.r.double.not", "⇏", MathSymCategory::Operator),
    ("arrow.r.hook", "↪", MathSymCategory::Operator),
    ("arrow.r.long", "⟶", MathSymCategory::Operator),
    ("arrow.r.long.bar", "⟼", MathSymCategory::Operator),
    ("arrow.r.long.squiggly", "⟿", MathSymCategory::Operator),
    ("arrow.r.loop", "↬", MathSymCategory::Operator),
    ("arrow.r.not", "↛", MathSymCategory::Operator),
    ("arrow.r.open", "⇾", MathSymCategory::Operator),
    ("arrow.r.squiggly", "⇝", MathSymCategory::Operator),
    ("arrow.r.stop", "⇥", MathSymCategory::Operator),
    ("arrow.r.tail", "↣", MathSymCategory::Operator),
    ("arrow.r.triple", "⇛", MathSymCategory::Operator),
    ("arrow.r.turn.l", "↵", MathSymCategory::Operator),
    ("arrow.r.twohead", "↠", MathSymCategory::Operator),
    ("arrow.r.twohead.bar", "⤅", MathSymCategory::Operator),
    ("arrow.r.twohead.tail", "⤖", MathSymCategory::Operator),
    ("arrow.r.wave", "↝", MathSymCategory::Operator),
    ("arrow.se", "↘", MathSymCategory::Operator),
    ("arrow.se.double", "⇘", MathSymCategory::Operator),
    ("arrow.sw", "↙", MathSymCategory::Operator),
    ("arrow.sw.double", "⇙", MathSymCategory::Operator),
    ("arrow.t", "↑", MathSymCategory::Operator),
    ("arrow.t.b", "↕", MathSymCategory::Operator),
    ("arrow.t.b.double", "⇕", MathSymCategory::Operator),
    ("arrow.t.bar", "↥", MathSymCategory::Operator),
    ("arrow.t.curve", "⤴", MathSymCategory::Operator),
    ("arrow.t.dashed", "⇡", MathSymCategory::Operator),
    ("arrow.t.double", "⇑", MathSymCategory::Operator),
    ("arrow.t.quad", "⟰", MathSymCategory::Operator),
    ("arrow.t.stop", "⤒", MathSymCategory::Operator),
    ("arrow.t.turn", "↱", MathSymCategory::Operator),
    ("arrow.t.twohead", "↟", MathSymCategory::Operator),
    ("arrow.tl", "↖", MathSymCategory::Operator),
    ("arrow.tr", "↗", MathSymCategory::Operator),
    ("arrow.zigzag", "↯", MathSymCategory::Operator),
    ("arrows.bb", "⇊", MathSymCategory::Operator),
    ("arrows.bt", "⇵", MathSymCategory::Operator),
    ("arrows.ll", "⇇", MathSymCategory::Operator),
    ("arrows.lll", "⬱", MathSymCategory::Operator),
    ("arrows.lr", "⇆", MathSymCategory::Operator),
    ("arrows.rl", "⇄", MathSymCategory::Operator),
    ("arrows.rr", "⇉", MathSymCategory::Operator),
    ("arrows.rrr", "⇶", MathSymCategory::Operator),
    ("arrows.tb", "⇅", MathSymCategory::Operator),
    ("arrows.tt", "⇈", MathSymCategory::Operator),
    ("ast", "∗", MathSymCategory::Operator),
    ("ast.basic", "*", MathSymCategory::Operator),
    ("ast.circle", "⊛", MathSymCategory::Operator),
    ("ast.double", "⁑", MathSymCategory::Operator),
    ("ast.low", "⁎", MathSymCategory::Operator),
    ("ast.op", "∗", MathSymCategory::Operator),
    ("ast.small", "﹡", MathSymCategory::Operator),
    ("ast.square", "⧆", MathSymCategory::Operator),
    ("ast.triple", "⁂", MathSymCategory::Operator),
    ("asymp", "≍", MathSymCategory::Comparison),
    ("asymp.not", "≭", MathSymCategory::Comparison),
    ("at", "@", MathSymCategory::Default),
    ("backslash", "\\", MathSymCategory::Operator),
    ("backslash.circle", "⦸", MathSymCategory::Operator),
    ("backslash.not", "⧷", MathSymCategory::Operator),
    ("bag.l", "⟅", MathSymCategory::Default),
    ("bag.r", "⟆", MathSymCategory::Default),
    ("ballot", "☐", MathSymCategory::Default),
    ("ballot.check", "☑", MathSymCategory::Default),
    ("ballot.check.heavy", "🗹", MathSymCategory::Default),
    ("ballot.cross", "☒", MathSymCategory::Default),
    ("bar.h", "―", MathSymCategory::Default),
    ("bar.v", "|", MathSymCategory::Default),
    ("bar.v.broken", "¦", MathSymCategory::Default),
    ("bar.v.circle", "⦶", MathSymCategory::Default),
    ("bar.v.double", "‖", MathSymCategory::Default),
    ("bar.v.triple", "⦀", MathSymCategory::Default),
    ("because", "∵", MathSymCategory::Keyword),
    ("bet", "ב", MathSymCategory::Letter),
    ("beta", "β", MathSymCategory::Letter),
    ("beta.alt", "ϐ", MathSymCategory::Letter),
    ("beth", "ב", MathSymCategory::Letter),
    ("bitcoin", "₿", MathSymCategory::Default),
    ("bot", "⊥", MathSymCategory::Keyword),
    ("bowtie", "⋈", MathSymCategory::Comparison),
    ("brace.b", "⏟", MathSymCategory::Default),
    ("brace.l", "{", MathSymCategory::Default),
    ("brace.l.stroked", "⦃", MathSymCategory::Default),
    ("brace.r", "}", MathSymCategory::Default),
    ("brace.r.stroked", "⦄", MathSymCategory::Default),
    ("brace.t", "⏞", MathSymCategory::Default),
    ("bracket.b", "⎵", MathSymCategory::Default),
    ("bracket.l", "[", MathSymCategory::Default),
    ("bracket.l.double", "⟦", MathSymCategory::Default),
    ("bracket.l.stroked", "⟦", MathSymCategory::Default),
    ("bracket.l.tick.b", "⦏", MathSymCategory::Default),
    ("bracket.l.tick.t", "⦍", MathSymCategory::Default),
    ("bracket.r", "]", MathSymCategory::Default),
    ("bracket.r.double", "⟧", MathSymCategory::Default),
    ("bracket.r.stroked", "⟧", MathSymCategory::Default),
    ("bracket.r.tick.b", "⦎", MathSymCategory::Default),
    ("bracket.r.tick.t", "⦐", MathSymCategory::Default),
    ("bracket.t", "⎴", MathSymCategory::Default),
    ("breve", "˘", MathSymCategory::Default),
    ("bullet", "•", MathSymCategory::Operator),
    ("bullet.o", "◦", MathSymCategory::Operator),
    ("caret", "‸", MathSymCategory::Default),
    ("caron", "ˇ", MathSymCategory::Default),
    ("cedilla", "¸", MathSymCategory::Default),
    ("ceil.l", "⌈", MathSymCategory::Default),
    ("ceil.r", "⌉", MathSymCategory::Default),
    ("cent", "¢", MathSymCategory::Default),
    ("checkmark", "✓", MathSymCategory::Default),
    ("checkmark.heavy", "✔", MathSymCategory::Default),
    ("checkmark.light", "🗸", MathSymCategory::Default),
    ("chevron.l", "⟨", MathSymCategory::Default),
    ("chevron.l.closed", "⦉", MathSymCategory::Default),
    ("chevron.l.curly", "‹", MathSymCategory::Default),
    ("chevron.l.dot", "⦑", MathSymCategory::Default),
    ("chevron.l.double", "⟪", MathSymCategory::Default),
    ("chevron.r", "⟩", MathSymCategory::Default),
    ("chevron.r.closed", "⦊", MathSymCategory::Default),
    ("chevron.r.curly", "›", MathSymCategory::Default),
    ("chevron.r.dot", "⦒", MathSymCategory::Default),
    ("chevron.r.double", "⟫", MathSymCategory::Default),
    ("chi", "χ", MathSymCategory::Letter),
    ("circle.b", "◒", MathSymCategory::Default),
    ("circle.div", "⊘", MathSymCategory::Operator),
    ("circle.dot", "⊙", MathSymCategory::Operator),
    ("circle.dotted", "◌", MathSymCategory::Default),
    ("circle.filled", "●", MathSymCategory::Default),
    ("circle.filled.big", "⬤", MathSymCategory::Default),
    ("circle.filled.small", "∙", MathSymCategory::Default),
    ("circle.filled.tiny", "⦁", MathSymCategory::Default),
    ("circle.l", "◐", MathSymCategory::Default),
    ("circle.minus", "⊖", MathSymCategory::Operator),
    ("circle.nested", "⊚", MathSymCategory::Default),
    ("circle.plus", "⊕", MathSymCategory::Operator),
    ("circle.r", "◑", MathSymCategory::Default),
    ("circle.stroked", "○", MathSymCategory::Default),
    ("circle.stroked.big", "◯", MathSymCategory::Default),
    ("circle.stroked.small", "⚬", MathSymCategory::Default),
    ("circle.stroked.tiny", "∘", MathSymCategory::Default),
    ("circle.t", "◓", MathSymCategory::Default),
    ("circle.times", "⊗", MathSymCategory::Operator),
    ("co", "∐", MathSymCategory::BigLetter),
    ("colon", ":", MathSymCategory::Default),
    ("colon.double", "∷", MathSymCategory::Comparison),
    ("colon.double.eq", "⩴", MathSymCategory::Comparison),
    ("colon.eq", "≔", MathSymCategory::Comparison),
    ("colon.tri", "⫶", MathSymCategory::Default),
    ("comma", ",", MathSymCategory::Default),
    ("complement", "∁", MathSymCategory::Set),
    ("compose", "∘", MathSymCategory::Operator),
    ("compose.o", "∘", MathSymCategory::Operator),
    ("convolve", "∗", MathSymCategory::Operator),
    ("convolve.o", "⊛", MathSymCategory::Operator),
    ("copyright", "©", MathSymCategory::Default),
    ("copyright.sound", "℗", MathSymCategory::Default),
    ("corner.l.b", "⌞", MathSymCategory::Default),
    ("corner.l.t", "⌜", MathSymCategory::Default),
    ("corner.r.b", "⌟", MathSymCategory::Default),
    ("corner.r.t", "⌝", MathSymCategory::Default),
    ("crossmark", "✗", MathSymCategory::Default),
    ("crossmark.heavy", "✘", MathSymCategory::Default),
    ("currency", "¤", MathSymCategory::Default),
    ("dagger", "†", MathSymCategory::Operator),
    ("dagger.double", "‡", MathSymCategory::Operator),
    ("dagger.inv", "⸸", MathSymCategory::Operator),
    ("dagger.triple", "⹋", MathSymCategory::Operator),
    ("dalet", "ד", MathSymCategory::Letter),
    ("daleth", "ד", MathSymCategory::Letter),
    ("dash.circle", "⊝", MathSymCategory::Operator),
    ("dash.colon", "∹", MathSymCategory::Comparison),
    ("dash.em", "—", MathSymCategory::Default),
    ("dash.em.three", "⸻", MathSymCategory::Default),
    ("dash.em.two", "⸺", MathSymCategory::Default),
    ("dash.en", "–", MathSymCategory::Default),
    ("dash.fig", "‒", MathSymCategory::Default),
    ("dash.wave", "〜", MathSymCategory::Default),
    ("dash.wave.double", "〰", MathSymCategory::Default),
    ("degree", "°", MathSymCategory::Number),
    ("delta", "δ", MathSymCategory::Letter),
    ("diaer", "¨", MathSymCategory::Default),
    ("diameter", "⌀", MathSymCategory::Default),
    ("diamond", "◇", MathSymCategory::Default),
    ("diamond.filled", "◆", MathSymCategory::Default),
    ("diamond.filled.medium", "⬥", MathSymCategory::Default),
    ("diamond.filled.small", "⬩", MathSymCategory::Default),
    ("diamond.stroked", "◇", MathSymCategory::Default),
    ("diamond.stroked.dot", "◈", MathSymCategory::Default),
    ("diamond.stroked.medium", "⬦", MathSymCategory::Default),
    ("diamond.stroked.small", "⋄", MathSymCategory::Default),
    ("die.five", "⚄", MathSymCategory::Default),
    ("die.four", "⚃", MathSymCategory::Default),
    ("die.one", "⚀", MathSymCategory::Default),
    ("die.six", "⚅", MathSymCategory::Default),
    ("die.three", "⚂", MathSymCategory::Default),
    ("die.two", "⚁", MathSymCategory::Default),
    ("dif", "d", MathSymCategory::Keyword),
    ("diff", "∂", MathSymCategory::Operator),
    ("digamma", "ϝ", MathSymCategory::Letter),
    ("div", "÷", MathSymCategory::Operator),
    ("div.circle", "⨸", MathSymCategory::Operator),
    ("divides", "∣", MathSymCategory::Comparison),
    ("divides.not", "∤", MathSymCategory::Comparison),
    ("divides.struck", "⫮", MathSymCategory::Comparison),
    ("dollar", "$", MathSymCategory::Default),
    ("dot", "·", MathSymCategory::Operator),
    ("dot.basic", ".", MathSymCategory::Default),
    ("dot.c", "·", MathSymCategory::Operator),
    ("dot.circle", "⊙", MathSymCategory::Operator),
    ("dot.circle.big", "⨀", MathSymCategory::BigLetter),
    ("dot.double", "¨", MathSymCategory::Operator),
    ("dot.op", "⋅", MathSymCategory::Operator),
    ("dot.quad", "⃜", MathSymCategory::Operator),
    ("dot.square", "⊡", MathSymCategory::Operator),
    ("dot.triple", "⃛", MathSymCategory::Operator),
    ("dotless.i", "ı", MathSymCategory::Letter),
    ("dotless.j", "ȷ", MathSymCategory::Letter),
    ("dots", "…", MathSymCategory::Comparison),
    ("dots.c", "⋯", MathSymCategory::Comparison),
    ("dots.down", "⋱", MathSymCategory::Comparison),
    ("dots.h", "…", MathSymCategory::Comparison),
    ("dots.h.c", "⋯", MathSymCategory::Comparison),
    ("dots.up", "⋰", MathSymCategory::Comparison),
    ("dots.v", "⋮", MathSymCategory::Comparison),
    ("earth", "♁", MathSymCategory::Default),
    ("earth.alt", "⊕", MathSymCategory::Default),
    ("ell", "ℓ", MathSymCategory::Letter),
    ("ellipse.filled.h", "⬬", MathSymCategory::Default),
    ("ellipse.filled.v", "⬮", MathSymCategory::Default),
    ("ellipse.stroked.h", "⬭", MathSymCategory::Default),
    ("ellipse.stroked.v", "⬯", MathSymCategory::Default),
    ("emptyset", "∅", MathSymCategory::Set),
    ("emptyset.arrow.l", "⦴", MathSymCategory::Set),
    ("emptyset.arrow.r", "⦳", MathSymCategory::Set),
    ("emptyset.bar", "⦱", MathSymCategory::Set),
    ("emptyset.circle", "⦲", MathSymCategory::Set),
    ("emptyset.rev", "⦰", MathSymCategory::Set),
    ("epsilon", "ε", MathSymCategory::Letter),
    ("epsilon.alt", "ϵ", MathSymCategory::Letter),
    ("eq", "=", MathSymCategory::Comparison),
    ("eq.circle", "⊜", MathSymCategory::Comparison),
    ("eq.colon", "≕", MathSymCategory::Comparison),
    ("eq.def", "≝", MathSymCategory::Comparison),
    ("eq.delta", "≜", MathSymCategory::Comparison),
    ("eq.dots", "≑", MathSymCategory::Comparison),
    ("eq.dots.down", "≒", MathSymCategory::Comparison),
    ("eq.dots.up", "≓", MathSymCategory::Comparison),
    ("eq.equi", "≚", MathSymCategory::Comparison),
    ("eq.est", "≙", MathSymCategory::Comparison),
    ("eq.gt", "⋝", MathSymCategory::Comparison),
    ("eq.lt", "⋜", MathSymCategory::Comparison),
    ("eq.m", "≞", MathSymCategory::Comparison),
    ("eq.not", "≠", MathSymCategory::Comparison),
    ("eq.prec", "⋞", MathSymCategory::Comparison),
    ("eq.quad", "≣", MathSymCategory::Comparison),
    ("eq.quest", "≟", MathSymCategory::Comparison),
    ("eq.star", "≛", MathSymCategory::Comparison),
    ("eq.succ", "⋟", MathSymCategory::Comparison),
    ("eq.triple", "≡", MathSymCategory::Comparison),
    ("eq.triple.not", "≢", MathSymCategory::Comparison),
    ("equiv", "≡", MathSymCategory::Comparison),
    ("equiv.not", "≢", MathSymCategory::Comparison),
    ("errorbar.circle.filled", "⧳", MathSymCategory::Default),
    ("errorbar.circle.stroked", "⧲", MathSymCategory::Default),
    ("errorbar.diamond.filled", "⧱", MathSymCategory::Default),
    ("errorbar.diamond.stroked", "⧰", MathSymCategory::Default),
    ("errorbar.square.filled", "⧯", MathSymCategory::Default),
    ("errorbar.square.stroked", "⧮", MathSymCategory::Default),
    ("eta", "η", MathSymCategory::Letter),
    ("euler", "ℇ", MathSymCategory::Letter),
    ("euro", "€", MathSymCategory::Default),
    ("excl", "!", MathSymCategory::Default),
    ("excl.double", "‼", MathSymCategory::Default),
    ("excl.inv", "¡", MathSymCategory::Default),
    ("excl.quest", "⁉", MathSymCategory::Default),
    ("exists", "∃", MathSymCategory::Keyword),
    ("exists.not", "∄", MathSymCategory::Keyword),
    ("fence.dotted", "⦙", MathSymCategory::Default),
    ("fence.l", "⧘", MathSymCategory::Default),
    ("fence.l.double", "⧚", MathSymCategory::Default),
    ("fence.r", "⧙", MathSymCategory::Default),
    ("fence.r.double", "⧛", MathSymCategory::Default),
    ("flat", "♭", MathSymCategory::Operator),
    ("floor.l", "⌊", MathSymCategory::Default),
    ("floor.r", "⌋", MathSymCategory::Default),
    ("floral", "❦", MathSymCategory::Default),
    ("floral.l", "☙", MathSymCategory::Default),
    ("floral.r", "❧", MathSymCategory::Default),
    ("forall", "∀", MathSymCategory::Keyword),
    ("forces", "⊩", MathSymCategory::Comparison),
    ("forces.not", "⊮", MathSymCategory::Comparison),
    ("franc", "₣", MathSymCategory::Default),
    ("frown", "⌢", MathSymCategory::Comparison),
    ("gamma", "γ", MathSymCategory::Letter),
    ("gimel", "ג", MathSymCategory::Letter),
    ("gradient", "∇", MathSymCategory::Operator),
    ("grave", "`", MathSymCategory::Default),
    ("gt", ">", MathSymCategory::Comparison),
    ("gt.approx", "⪆", MathSymCategory::Comparison),
    ("gt.curly", "≻", MathSymCategory::Comparison),
    ("gt.dot", "⋗", MathSymCategory::Comparison),
    ("gt.eq", "≥", MathSymCategory::Comparison),
    ("gt.eq.lt", "⋛", MathSymCategory::Comparison),
    ("gt.eq.not", "≱", MathSymCategory::Comparison),
    ("gt.eq.slant", "⩾", MathSymCategory::Comparison),
    ("gt.equiv", "≧", MathSymCategory::Comparison),
    ("gt.gt", "≫", MathSymCategory::Comparison),
    ("gt.lt", "≷", MathSymCategory::Comparison),
    ("gt.lt.not", "≹", MathSymCategory::Comparison),
    ("gt.napprox", "⪊", MathSymCategory::Comparison),
    ("gt.neq", "⪈", MathSymCategory::Comparison),
    ("gt.not", "≯", MathSymCategory::Comparison),
    ("gt.tilde", "≳", MathSymCategory::Comparison),
    ("gt.tilde.not", "≵", MathSymCategory::Comparison),
    ("gt.tri", "⊳", MathSymCategory::Comparison),
    ("gt.tri.eq", "⊵", MathSymCategory::Comparison),
    ("gt.tri.eq.not", "⋭", MathSymCategory::Comparison),
    ("gt.tri.not", "⋫", MathSymCategory::Comparison),
    ("gt.triple", "⋙", MathSymCategory::Comparison),
    ("harpoon.bl", "⇃", MathSymCategory::Operator),
    ("harpoon.br", "⇂", MathSymCategory::Operator),
    ("harpoon.lb", "↽", MathSymCategory::Operator),
    ("harpoon.lb.bar", "⥞", MathSymCategory::Operator),
    ("harpoon.lb.stop", "⥖", MathSymCategory::Operator),
    ("harpoon.lt", "↼", MathSymCategory::Operator),
    ("harpoon.lt.bar", "⥚", MathSymCategory::Operator),
    ("harpoon.lt.stop", "⥒", MathSymCategory::Operator),
    ("harpoon.rb", "⇁", MathSymCategory::Operator),
    ("harpoon.rb.bar", "⥟", MathSymCategory::Operator),
    ("harpoon.rb.stop", "⥗", MathSymCategory::Operator),
    ("harpoon.rt", "⇀", MathSymCategory::Operator),
    ("harpoon.rt.bar", "⥛", MathSymCategory::Operator),
    ("harpoon.rt.stop", "⥓", MathSymCategory::Operator),
    ("harpoon.tl", "↿", MathSymCategory::Operator),
    ("harpoon.tr", "↾", MathSymCategory::Operator),
    ("harpoons.blbr", "⥥", MathSymCategory::Operator),
    ("harpoons.bltr", "⥯", MathSymCategory::Operator),
    ("harpoons.ltlb", "⥢", MathSymCategory::Operator),
    ("harpoons.ltrb", "⇋", MathSymCategory::Operator),
    ("harpoons.ltrt", "⥦", MathSymCategory::Operator),
    ("harpoons.rblb", "⥨", MathSymCategory::Operator),
    ("harpoons.rtlb", "⇌", MathSymCategory::Operator),
    ("harpoons.rtlt", "⥦", MathSymCategory::Operator),
    ("harpoons.rtrb", "⥤", MathSymCategory::Operator),
    ("harpoons.tlbr", "⥮", MathSymCategory::Operator),
    ("harpoons.tltr", "⥣", MathSymCategory::Operator),
    ("hash", "#", MathSymCategory::Default),
    ("hat", "^", MathSymCategory::Default),
    ("hermitian", "⊹", MathSymCategory::Operator),
    ("hexagon.filled", "⬢", MathSymCategory::Default),
    ("hexagon.stroked", "⬡", MathSymCategory::Default),
    ("hourglass.filled", "⧗", MathSymCategory::Default),
    ("hourglass.stroked", "⧖", MathSymCategory::Default),
    ("hyph", "‐", MathSymCategory::Default),
    ("hyph.minus", "-", MathSymCategory::Default),
    ("hyph.nobreak", "\u{2011}", MathSymCategory::Space),
    ("hyph.point", "‧", MathSymCategory::Default),
    ("hyph.soft", "\u{00AD}", MathSymCategory::Space),
    ("image", "⊷", MathSymCategory::Comparison),
    ("in", "∈", MathSymCategory::Set),
    ("in.not", "∉", MathSymCategory::Set),
    ("in.rev", "∋", MathSymCategory::Set),
    ("in.rev.not", "∌", MathSymCategory::Set),
    ("in.rev.small", "∍", MathSymCategory::Set),
    ("in.small", "∊", MathSymCategory::Set),
    ("increment", "∆", MathSymCategory::Operator),
    ("infinity", "∞", MathSymCategory::Number),
    ("integral", "∫", MathSymCategory::BigLetter),
    ("integral.arrow.hook", "⨗", MathSymCategory::BigLetter),
    ("integral.ccw", "⨑", MathSymCategory::BigLetter),
    ("integral.cont", "∮", MathSymCategory::BigLetter),
    ("integral.cont.ccw", "∳", MathSymCategory::BigLetter),
    ("integral.cont.cw", "∲", MathSymCategory::BigLetter),
    ("integral.cw", "∱", MathSymCategory::BigLetter),
    ("integral.dash", "⨍", MathSymCategory::BigLetter),
    ("integral.dash.double", "⨎", MathSymCategory::BigLetter),
    ("integral.double", "∬", MathSymCategory::BigLetter),
    ("integral.inter", "⨙", MathSymCategory::BigLetter),
    ("integral.quad", "⨌", MathSymCategory::BigLetter),
    ("integral.sect", "⨙", MathSymCategory::BigLetter),
    ("integral.slash", "⨏", MathSymCategory::BigLetter),
    ("integral.square", "⨖", MathSymCategory::BigLetter),
    ("integral.surf", "∯", MathSymCategory::BigLetter),
    ("integral.times", "⨘", MathSymCategory::BigLetter),
    ("integral.triple", "∭", MathSymCategory::BigLetter),
    ("integral.union", "⨚", MathSymCategory::BigLetter),
    ("integral.vol", "∰", MathSymCategory::BigLetter),
    ("inter", "∩", MathSymCategory::Set),
    ("inter.big", "⋂", MathSymCategory::BigLetter),
    ("inter.dot", "⩀", MathSymCategory::Set),
    ("inter.double", "⋒", MathSymCategory::Set),
    ("inter.sq", "⊓", MathSymCategory::Set),
    ("inter.sq.big", "⨅", MathSymCategory::BigLetter),
    ("interleave", "⫴", MathSymCategory::Operator),
    ("interleave.big", "⫼", MathSymCategory::BigLetter),
    ("interrobang", "‽", MathSymCategory::Default),
    ("interrobang.inv", "⸘", MathSymCategory::Default),
    ("iota", "ι", MathSymCategory::Letter),
    ("join", "⋈", MathSymCategory::Comparison),
    ("join.l", "⋉", MathSymCategory::Comparison),
    ("join.r", "⋊", MathSymCategory::Comparison),
    ("jupiter", "♃", MathSymCategory::Default),
    ("kai", "ϗ", MathSymCategory::Letter),
    ("kappa", "κ", MathSymCategory::Letter),
    ("kappa.alt", "ϰ", MathSymCategory::Letter),
    ("kelvin", "K", MathSymCategory::Letter),
    ("lambda", "λ", MathSymCategory::Letter),
    ("laplace", "∆", MathSymCategory::BigLetter),
    ("lat", "⪫", MathSymCategory::Comparison),
    ("lat.eq", "⪭", MathSymCategory::Comparison),
    ("lira", "₺", MathSymCategory::Default),
    ("lozenge", "◊", MathSymCategory::Default),
    ("lozenge.divides", "⟠", MathSymCategory::Default),
    ("lozenge.filled", "⧫", MathSymCategory::Default),
    ("lozenge.filled.medium", "⬧", MathSymCategory::Default),
    ("lozenge.filled.small", "⬪", MathSymCategory::Default),
    ("lozenge.stroked", "◊", MathSymCategory::Default),
    ("lozenge.stroked.medium", "⬨", MathSymCategory::Default),
    ("lozenge.stroked.small", "⬫", MathSymCategory::Default),
    ("lt", "<", MathSymCategory::Comparison),
    ("lt.approx", "⪅", MathSymCategory::Comparison),
    ("lt.curly", "≺", MathSymCategory::Comparison),
    ("lt.dot", "⋖", MathSymCategory::Comparison),
    ("lt.eq", "≤", MathSymCategory::Comparison),
    ("lt.eq.gt", "⋚", MathSymCategory::Comparison),
    ("lt.eq.not", "≰", MathSymCategory::Comparison),
    ("lt.eq.slant", "⩽", MathSymCategory::Comparison),
    ("lt.equiv", "≦", MathSymCategory::Comparison),
    ("lt.gt", "≶", MathSymCategory::Comparison),
    ("lt.gt.not", "≸", MathSymCategory::Comparison),
    ("lt.lt", "≪", MathSymCategory::Comparison),
    ("lt.napprox", "⪉", MathSymCategory::Comparison),
    ("lt.neq", "⪇", MathSymCategory::Comparison),
    ("lt.not", "≮", MathSymCategory::Comparison),
    ("lt.tilde", "≲", MathSymCategory::Comparison),
    ("lt.tilde.not", "≴", MathSymCategory::Comparison),
    ("lt.tri", "⊲", MathSymCategory::Comparison),
    ("lt.tri.eq", "⊴", MathSymCategory::Comparison),
    ("lt.tri.eq.not", "⋬", MathSymCategory::Comparison),
    ("lt.tri.not", "⋪", MathSymCategory::Comparison),
    ("lt.triple", "⋘", MathSymCategory::Comparison),
    ("macron", "¯", MathSymCategory::Default),
    ("maltese", "✠", MathSymCategory::Default),
    ("mars", "♂", MathSymCategory::Default),
    ("mercury", "☿", MathSymCategory::Default),
    ("mho", "℧", MathSymCategory::Letter),
    ("minus", "−", MathSymCategory::Operator),
    ("minus.circle", "⊖", MathSymCategory::Operator),
    ("minus.dot", "∸", MathSymCategory::Operator),
    ("minus.plus", "∓", MathSymCategory::Operator),
    ("minus.square", "⊟", MathSymCategory::Operator),
    ("minus.tilde", "≂", MathSymCategory::Operator),
    ("minus.triangle", "⨺", MathSymCategory::Operator),
    ("miny", "⧿", MathSymCategory::Operator),
    ("models", "⊧", MathSymCategory::Comparison),
    ("moon", "☾", MathSymCategory::Default),
    ("mu", "μ", MathSymCategory::Letter),
    ("multimap", "⊸", MathSymCategory::Operator),
    ("multimap.double", "⧟", MathSymCategory::Operator),
    ("mustache.l", "⎰", MathSymCategory::Default),
    ("mustache.r", "⎱", MathSymCategory::Default),
    ("nabla", "∇", MathSymCategory::Operator),
    ("nand", "⊼", MathSymCategory::Operator),
    ("natural", "♮", MathSymCategory::Operator),
    ("neptune", "♆", MathSymCategory::Default),
    ("nor", "⊽", MathSymCategory::Operator),
    ("not", "¬", MathSymCategory::Operator),
    ("note.eighth", "𝅘𝅥𝅮", MathSymCategory::Default),
    ("note.eighth.alt", "♪", MathSymCategory::Default),
    ("note.eighth.beamed", "♫", MathSymCategory::Default),
    ("note.half", "𝅗𝅥", MathSymCategory::Default),
    ("note.quarter", "𝅘𝅥", MathSymCategory::Default),
    ("note.quarter.alt", "♩", MathSymCategory::Default),
    ("note.sixteenth", "𝅘𝅥𝅯", MathSymCategory::Default),
    ("note.sixteenth.beamed", "♬", MathSymCategory::Default),
    ("note.whole", "𝅝", MathSymCategory::Default),
    ("nothing", "∅", MathSymCategory::Set),
    ("nu", "ν", MathSymCategory::Letter),
    ("numero", "№", MathSymCategory::Number),
    ("ogonek", "˛", MathSymCategory::Default),
    ("ohm", "Ω", MathSymCategory::Letter),
    ("ohm.inv", "℧", MathSymCategory::Letter),
    ("omega", "ω", MathSymCategory::Letter),
    ("omicron", "ο", MathSymCategory::Letter),
    ("oo", "∞", MathSymCategory::Number),
    ("or", "∨", MathSymCategory::Operator),
    ("or.big", "⋁", MathSymCategory::BigLetter),
    ("or.curly", "⋎", MathSymCategory::Operator),
    ("or.dot", "⟇", MathSymCategory::Operator),
    ("or.double", "⩔", MathSymCategory::Operator),
    ("original", "⊶", MathSymCategory::Comparison),
    ("parallel", "∥", MathSymCategory::Comparison),
    ("parallel.circle", "⦷", MathSymCategory::Comparison),
    ("parallel.eq", "⋕", MathSymCategory::Comparison),
    ("parallel.not", "∦", MathSymCategory::Comparison),
    ("parallel.struck", "⫲", MathSymCategory::Comparison),
    ("parallelogram.filled", "▰", MathSymCategory::Default),
    ("parallelogram.stroked", "▱", MathSymCategory::Default),
    ("paren.b", "⏝", MathSymCategory::Default),
    ("paren.l", "(", MathSymCategory::Default),
    ("paren.l.closed", "⦇", MathSymCategory::Default),
    ("paren.l.flat", "⟮", MathSymCategory::Default),
    ("paren.l.stroked", "⦅", MathSymCategory::Default),
    ("paren.r", ")", MathSymCategory::Default),
    ("paren.r.closed", "⦈", MathSymCategory::Default),
    ("paren.r.flat", "⟯", MathSymCategory::Default),
    ("paren.r.stroked", "⦆", MathSymCategory::Default),
    ("paren.t", "⏜", MathSymCategory::Default),
    ("partial", "∂", MathSymCategory::Operator),
    ("pentagon.filled", "⬟", MathSymCategory::Default),
    ("pentagon.stroked", "⬠", MathSymCategory::Default),
    ("percent", "%", MathSymCategory::Number),
    ("permille", "‰", MathSymCategory::Number),
    ("permyriad", "‱", MathSymCategory::Number),
    ("perp", "⊥", MathSymCategory::Comparison),
    ("peso", "₱", MathSymCategory::Default),
    ("phi", "φ", MathSymCategory::Letter),
    ("phi.alt", "ϕ", MathSymCategory::Letter),
    ("pi", "π", MathSymCategory::Letter),
    ("pi.alt", "ϖ", MathSymCategory::Letter),
    ("pilcrow", "¶", MathSymCategory::Default),
    ("pilcrow.rev", "⁋", MathSymCategory::Default),
    ("planck", "ℎ", MathSymCategory::Letter),
    ("planck.reduce", "ℏ", MathSymCategory::Letter),
    ("plus", "+", MathSymCategory::Operator),
    ("plus.circle", "⊕", MathSymCategory::Operator),
    ("plus.circle.arrow", "⟴", MathSymCategory::Operator),
    ("plus.circle.big", "⨁", MathSymCategory::BigLetter),
    ("plus.dot", "∔", MathSymCategory::Operator),
    ("plus.double", "⧺", MathSymCategory::Operator),
    ("plus.minus", "±", MathSymCategory::Operator),
    ("plus.square", "⊞", MathSymCategory::Operator),
    ("plus.triangle", "⨹", MathSymCategory::Operator),
    ("plus.triple", "⧻", MathSymCategory::Operator),
    ("pluto", "♇", MathSymCategory::Default),
    ("pound", "£", MathSymCategory::Default),
    ("prec", "≺", MathSymCategory::Comparison),
    ("prec.approx", "⪷", MathSymCategory::Comparison),
    ("prec.curly.eq", "≼", MathSymCategory::Comparison),
    ("prec.curly.eq.not", "⋠", MathSymCategory::Comparison),
    ("prec.double", "⪻", MathSymCategory::Comparison),
    ("prec.eq", "≼", MathSymCategory::Comparison),
    ("prec.eq.not", "⋠", MathSymCategory::Comparison),
    ("prec.napprox", "⪹", MathSymCategory::Comparison),
    ("prec.neq", "⪱", MathSymCategory::Comparison),
    ("prec.not", "⊀", MathSymCategory::Comparison),
    ("prec.ntilde", "⋨", MathSymCategory::Comparison),
    ("prec.tilde", "≾", MathSymCategory::Comparison),
    ("prime", "′", MathSymCategory::Operator),
    ("prime.double", "″", MathSymCategory::Operator),
    ("prime.double.rev", "‶", MathSymCategory::Operator),
    ("prime.quad", "⁗", MathSymCategory::Operator),
    ("prime.rev", "‵", MathSymCategory::Operator),
    ("prime.triple", "‴", MathSymCategory::Operator),
    ("prime.triple.rev", "‷", MathSymCategory::Operator),
    ("product", "∏", MathSymCategory::BigLetter),
    ("product.co", "∐", MathSymCategory::BigLetter),
    ("prop", "∝", MathSymCategory::Comparison),
    ("proportion", "∷", MathSymCategory::Comparison),
    ("psi", "ψ", MathSymCategory::Letter),
    ("qed", "∎", MathSymCategory::Keyword),
    ("quest", "?", MathSymCategory::Default),
    ("quest.double", "⁇", MathSymCategory::Default),
    ("quest.excl", "⁈", MathSymCategory::Default),
    ("quest.inv", "¿", MathSymCategory::Default),
    ("quote.angle.l.double", "«", MathSymCategory::Default),
    ("quote.angle.l.single", "‹", MathSymCategory::Default),
    ("quote.angle.r.double", "»", MathSymCategory::Default),
    ("quote.angle.r.single", "›", MathSymCategory::Default),
    ("quote.double", "\"", MathSymCategory::Default),
    ("quote.high.double", "‟", MathSymCategory::Default),
    ("quote.high.single", "‛", MathSymCategory::Default),
    ("quote.l.double", "“", MathSymCategory::Default),
    ("quote.l.single", "‘", MathSymCategory::Default),
    ("quote.low.double", "„", MathSymCategory::Default),
    ("quote.low.single", "‚", MathSymCategory::Default),
    ("quote.r.double", "”", MathSymCategory::Default),
    ("quote.r.single", "’", MathSymCategory::Default),
    ("quote.single", "'", MathSymCategory::Default),
    ("ratio", "∶", MathSymCategory::Comparison),
    ("rect.filled.h", "▬", MathSymCategory::Default),
    ("rect.filled.v", "▮", MathSymCategory::Default),
    ("rect.stroked.h", "▭", MathSymCategory::Default),
    ("rect.stroked.v", "▯", MathSymCategory::Default),
    ("refmark", "※", MathSymCategory::Default),
    ("rest.eighth", "𝄾", MathSymCategory::Default),
    ("rest.half", "𝄼", MathSymCategory::Default),
    ("rest.quarter", "𝄽", MathSymCategory::Default),
    ("rest.sixteenth", "𝄿", MathSymCategory::Default),
    ("rest.whole", "𝄻", MathSymCategory::Default),
    ("rho", "ρ", MathSymCategory::Letter),
    ("rho.alt", "ϱ", MathSymCategory::Letter),
    ("ring", "˚", MathSymCategory::Default),
    ("ruble", "₽", MathSymCategory::Default),
    ("rupee", "₹", MathSymCategory::Default),
    ("saturn", "♄", MathSymCategory::Default),
    ("sect", "∩", MathSymCategory::Set),
    ("sect.and", "⩄", MathSymCategory::Set),
    ("sect.big", "⋂", MathSymCategory::BigLetter),
    ("sect.dot", "⩀", MathSymCategory::Set),
    ("sect.double", "⋒", MathSymCategory::Set),
    ("sect.sq", "⊓", MathSymCategory::Set),
    ("sect.sq.big", "⨅", MathSymCategory::BigLetter),
    ("sect.sq.double", "⩎", MathSymCategory::Set),
    ("section", "§", MathSymCategory::Default),
    ("semi", ";", MathSymCategory::Default),
    ("semi.rev", "⁏", MathSymCategory::Default),
    ("sharp", "♯", MathSymCategory::Operator),
    ("shell.b", "⏡", MathSymCategory::Default),
    ("shell.l", "〔", MathSymCategory::Default),
    ("shell.l.filled", "⦗", MathSymCategory::Default),
    ("shell.l.stroked", "〘", MathSymCategory::Default),
    ("shell.r", "〕", MathSymCategory::Default),
    ("shell.r.filled", "⦘", MathSymCategory::Default),
    ("shell.r.stroked", "〙", MathSymCategory::Default),
    ("shell.t", "⏠", MathSymCategory::Default),
    ("shin", "ש", MathSymCategory::Letter),
    ("sigma", "σ", MathSymCategory::Letter),
    ("sigma.alt", "ς", MathSymCategory::Letter),
    ("slash", "/", MathSymCategory::Operator),
    ("slash.big", "⧸", MathSymCategory::Operator),
    ("slash.double", "⫽", MathSymCategory::Operator),
    ("slash.triple", "⫻", MathSymCategory::Operator),
    ("smash", "⨳", MathSymCategory::Operator),
    ("smile", "⌣", MathSymCategory::Comparison),
    ("smt", "⪪", MathSymCategory::Comparison),
    ("smt.eq", "⪬", MathSymCategory::Comparison),
    ("space", "\u{0020}", MathSymCategory::Space),
    ("space.en", "\u{2000}", MathSymCategory::Space),
    ("space.fig", "\u{2007}", MathSymCategory::Space),
    ("space.hair", "\u{200A}", MathSymCategory::Space),
    ("space.med", "\u{205F}", MathSymCategory::Space),
    ("space.nobreak", "\u{00A0}", MathSymCategory::Space),
    ("space.nobreak.narrow", "\u{202F}", MathSymCategory::Space),
    ("space.punct", "\u{2008}", MathSymCategory::Space),
    ("space.quad", "\u{2001}", MathSymCategory::Space),
    ("space.quarter", "\u{2005}", MathSymCategory::Space),
    ("space.sixth", "\u{2006}", MathSymCategory::Space),
    ("space.thin", "\u{2009}", MathSymCategory::Space),
    ("space.third", "\u{2004}", MathSymCategory::Space),
    ("square.b", "⬓", MathSymCategory::Default),
    ("square.br", "◪", MathSymCategory::Default),
    ("square.filled", "■", MathSymCategory::Default),
    ("square.filled.big", "⬛", MathSymCategory::Default),
    ("square.filled.medium", "◼", MathSymCategory::Default),
    ("square.filled.small", "◾", MathSymCategory::Default),
    ("square.filled.tiny", "▪", MathSymCategory::Default),
    ("square.l", "◧", MathSymCategory::Default),
    ("square.r", "◨", MathSymCategory::Default),
    ("square.stroked", "□", MathSymCategory::Default),
    ("square.stroked.big", "⬜", MathSymCategory::Default),
    ("square.stroked.dotted", "⬚", MathSymCategory::Default),
    ("square.stroked.medium", "◻", MathSymCategory::Default),
    ("square.stroked.rounded", "▢", MathSymCategory::Default),
    ("square.stroked.small", "◽", MathSymCategory::Default),
    ("square.stroked.tiny", "▫", MathSymCategory::Default),
    ("square.t", "⬒", MathSymCategory::Default),
    ("square.tl", "◩", MathSymCategory::Default),
    ("star", "⋆", MathSymCategory::Operator),
    ("star.filled", "★", MathSymCategory::Default),
    ("star.op", "⋆", MathSymCategory::Operator),
    ("star.stroked", "☆", MathSymCategory::Default),
    ("subset", "⊂", MathSymCategory::Set),
    ("subset.dot", "⪽", MathSymCategory::Set),
    ("subset.double", "⋐", MathSymCategory::Set),
    ("subset.eq", "⊆", MathSymCategory::Set),
    ("subset.eq.not", "⊈", MathSymCategory::Set),
    ("subset.eq.sq", "⊑", MathSymCategory::Set),
    ("subset.eq.sq.not", "⋢", MathSymCategory::Set),
    ("subset.neq", "⊊", MathSymCategory::Set),
    ("subset.not", "⊄", MathSymCategory::Set),
    ("subset.sq", "⊏", MathSymCategory::Set),
    ("subset.sq.neq", "⋤", MathSymCategory::Set),
    ("succ", "≻", MathSymCategory::Comparison),
    ("succ.approx", "⪸", MathSymCategory::Comparison),
    ("succ.curly.eq", "≽", MathSymCategory::Comparison),
    ("succ.curly.eq.not", "⋡", MathSymCategory::Comparison),
    ("succ.double", "⪼", MathSymCategory::Comparison),
    ("succ.eq", "≽", MathSymCategory::Comparison),
    ("succ.eq.not", "⋡", MathSymCategory::Comparison),
    ("succ.napprox", "⪺", MathSymCategory::Comparison),
    ("succ.neq", "⪲", MathSymCategory::Comparison),
    ("succ.not", "⊁", MathSymCategory::Comparison),
    ("succ.ntilde", "⋩", MathSymCategory::Comparison),
    ("succ.tilde", "≿", MathSymCategory::Comparison),
    ("suit.club.filled", "♣", MathSymCategory::Default),
    ("suit.club.stroked", "♧", MathSymCategory::Default),
    ("suit.diamond.filled", "♦", MathSymCategory::Default),
    ("suit.diamond.stroked", "♢", MathSymCategory::Default),
    ("suit.heart.filled", "♥", MathSymCategory::Default),
    ("suit.heart.stroked", "♡", MathSymCategory::Default),
    ("suit.spade.filled", "♠", MathSymCategory::Default),
    ("suit.spade.stroked", "♤", MathSymCategory::Default),
    ("sum", "∑", MathSymCategory::BigLetter),
    ("sum.integral", "⨋", MathSymCategory::BigLetter),
    ("sun", "☼", MathSymCategory::Default),
    ("supset", "⊃", MathSymCategory::Set),
    ("supset.dot", "⪾", MathSymCategory::Set),
    ("supset.double", "⋑", MathSymCategory::Set),
    ("supset.eq", "⊇", MathSymCategory::Set),
    ("supset.eq.not", "⊉", MathSymCategory::Set),
    ("supset.eq.sq", "⊒", MathSymCategory::Set),
    ("supset.eq.sq.not", "⋣", MathSymCategory::Set),
    ("supset.neq", "⊋", MathSymCategory::Set),
    ("supset.not", "⊅", MathSymCategory::Set),
    ("supset.sq", "⊐", MathSymCategory::Set),
    ("supset.sq.neq", "⋥", MathSymCategory::Set),
    ("tack.b", "⊤", MathSymCategory::Comparison),
    ("tack.b.big", "⟙", MathSymCategory::Comparison),
    ("tack.l", "⊣", MathSymCategory::Comparison),
    ("tack.l.double", "⫤", MathSymCategory::Comparison),
    ("tack.l.long", "⟞", MathSymCategory::Comparison),
    ("tack.r", "⊢", MathSymCategory::Comparison),
    ("tack.r.double", "⊨", MathSymCategory::Comparison),
    ("tack.r.double.not", "⊭", MathSymCategory::Comparison),
    ("tack.r.long", "⟝", MathSymCategory::Comparison),
    ("tack.r.not", "⊬", MathSymCategory::Comparison),
    ("tack.r.short", "⊦", MathSymCategory::Comparison),
    ("tack.t", "⊥", MathSymCategory::Comparison),
    ("tack.t.big", "⟘", MathSymCategory::Comparison),
    ("tau", "τ", MathSymCategory::Letter),
    ("therefore", "∴", MathSymCategory::Keyword),
    ("theta", "θ", MathSymCategory::Letter),
    ("theta.alt", "ϑ", MathSymCategory::Letter),
    ("tilde", "~", MathSymCategory::Comparison),
    ("tilde.basic", "~", MathSymCategory::Default),
    ("tilde.dot", "⩪", MathSymCategory::Comparison),
    ("tilde.eq", "≃", MathSymCategory::Comparison),
    ("tilde.eq.not", "≄", MathSymCategory::Comparison),
    ("tilde.eq.rev", "⋍", MathSymCategory::Comparison),
    ("tilde.equiv", "≅", MathSymCategory::Comparison),
    ("tilde.equiv.not", "≇", MathSymCategory::Comparison),
    ("tilde.nequiv", "≆", MathSymCategory::Comparison),
    ("tilde.not", "≁", MathSymCategory::Comparison),
    ("tilde.op", "∼", MathSymCategory::Comparison),
    ("tilde.rev", "∽", MathSymCategory::Comparison),
    ("tilde.rev.equiv", "≌", MathSymCategory::Comparison),
    ("tilde.triple", "≋", MathSymCategory::Comparison),
    ("times", "×", MathSymCategory::Operator),
    ("times.big", "⨉", MathSymCategory::BigLetter),
    ("times.circle", "⊗", MathSymCategory::Operator),
    ("times.circle.big", "⨂", MathSymCategory::BigLetter),
    ("times.div", "⋇", MathSymCategory::Operator),
    ("times.l", "⋉", MathSymCategory::Operator),
    ("times.o", "⊗", MathSymCategory::Operator),
    ("times.r", "⋊", MathSymCategory::Operator),
    ("times.square", "⊠", MathSymCategory::Operator),
    ("times.three.l", "⋋", MathSymCategory::Operator),
    ("times.three.r", "⋌", MathSymCategory::Operator),
    ("times.triangle", "⨻", MathSymCategory::Operator),
    ("tiny", "⧾", MathSymCategory::Operator),
    ("top", "⊤", MathSymCategory::Keyword),
    ("trademark", "™", MathSymCategory::Default),
    ("trademark.registered", "®", MathSymCategory::Default),
    ("trademark.service", "℠", MathSymCategory::Default),
    ("triangle.b", "▽", MathSymCategory::Default),
    ("triangle.filled.b", "▼", MathSymCategory::Default),
    ("triangle.filled.bl", "◣", MathSymCategory::Default),
    ("triangle.filled.br", "◢", MathSymCategory::Default),
    ("triangle.filled.l", "◀", MathSymCategory::Default),
    ("triangle.filled.r", "▶", MathSymCategory::Default),
    ("triangle.filled.small.b", "▾", MathSymCategory::Default),
    ("triangle.filled.small.l", "◂", MathSymCategory::Default),
    ("triangle.filled.small.r", "▸", MathSymCategory::Default),
    ("triangle.filled.small.t", "▴", MathSymCategory::Default),
    ("triangle.filled.t", "▲", MathSymCategory::Default),
    ("triangle.filled.tl", "◤", MathSymCategory::Default),
    ("triangle.filled.tr", "◥", MathSymCategory::Default),
    ("triangle.l", "◁", MathSymCategory::Default),
    ("triangle.r", "▷", MathSymCategory::Default),
    ("triangle.stroked.b", "▽", MathSymCategory::Default),
    ("triangle.stroked.bl", "◺", MathSymCategory::Default),
    ("triangle.stroked.br", "◿", MathSymCategory::Default),
    ("triangle.stroked.dot", "◬", MathSymCategory::Default),
    ("triangle.stroked.l", "◁", MathSymCategory::Default),
    ("triangle.stroked.nested", "⟁", MathSymCategory::Default),
    ("triangle.stroked.r", "▷", MathSymCategory::Default),
    ("triangle.stroked.rounded", "🛆", MathSymCategory::Default),
    ("triangle.stroked.small.b", "▿", MathSymCategory::Default),
    ("triangle.stroked.small.l", "◃", MathSymCategory::Default),
    ("triangle.stroked.small.r", "▹", MathSymCategory::Default),
    ("triangle.stroked.small.t", "▵", MathSymCategory::Default),
    ("triangle.stroked.t", "△", MathSymCategory::Default),
    ("triangle.stroked.tl", "◸", MathSymCategory::Default),
    ("triangle.stroked.tr", "◹", MathSymCategory::Default),
    ("triangle.t", "△", MathSymCategory::Default),
    ("underscore", "_", MathSymCategory::Default),
    ("union", "∪", MathSymCategory::Set),
    ("union.arrow", "⊌", MathSymCategory::Set),
    ("union.big", "⋃", MathSymCategory::BigLetter),
    ("union.dot", "⊍", MathSymCategory::Set),
    ("union.dot.big", "⨃", MathSymCategory::BigLetter),
    ("union.double", "⋓", MathSymCategory::Set),
    ("union.minus", "⩁", MathSymCategory::Set),
    ("union.or", "⩅", MathSymCategory::Set),
    ("union.plus", "⊎", MathSymCategory::Set),
    ("union.plus.big", "⨄", MathSymCategory::BigLetter),
    ("union.sq", "⊔", MathSymCategory::Set),
    ("union.sq.big", "⨆", MathSymCategory::BigLetter),
    ("union.sq.double", "⩏", MathSymCategory::Set),
    ("upsilon", "υ", MathSymCategory::Letter),
    ("uranus", "⛢", MathSymCategory::Default),
    ("venus", "♀", MathSymCategory::Default),
    ("weierstrass", "℘", MathSymCategory::Letter),
    ("without", "∖", MathSymCategory::Set),
    ("wj", "\u{2060}", MathSymCategory::Space),
    ("won", "₩", MathSymCategory::Default),
    ("wreath", "≀", MathSymCategory::Operator),
    ("xi", "ξ", MathSymCategory::Letter),
    ("xor", "⊕", MathSymCategory::Operator),
    ("yen", "¥", MathSymCategory::Default),
    ("zeta", "ζ", MathSymCategory::Letter),
    ("znot", "⫬", MathSymCategory::Operator),
    ("zwj", "\u{200D}", MathSymCategory::Space),
    ("zwnj", "\u{200C}", MathSymCategory::Space),
    ("zws", "\u{200B}", MathSymCategory::Space),
];

/// Look up a built-in Typst `sym.*` symbol by its identifier (without the `sym.` prefix).
///
/// Uses binary search over [`TYPST_MATH_SYMBOLS`] in `O(log N)` time with zero heap allocations.
#[must_use]
pub fn lookup_math_symbol(name: &str) -> Option<(&'static str, MathSymCategory)> {
    let idx = TYPST_MATH_SYMBOLS
        .binary_search_by_key(&name, |entry| entry.0)
        .ok()?;
    let (_, glyph, category) = TYPST_MATH_SYMBOLS[idx];
    Some((glyph, category))
}

/// Total number of built-in Typst `sym.*` entries in the static symbol table.
#[must_use]
pub const fn math_symbol_count() -> usize {
    TYPST_MATH_SYMBOLS.len()
}

/// Convert ASCII letters (`A-Z`, `a-z`) in `input` to Unicode Mathematical Script (calligraphic)
/// characters, preserving non-letter characters unchanged.
#[must_use]
pub fn to_calligraphic(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 4);
    for ch in input.chars() {
        let mapped = match ch {
            'A' => '𝒜',
            'B' => 'ℬ',
            'C' => '𝒞',
            'D' => '𝒟',
            'E' => 'ℰ',
            'F' => 'ℱ',
            'G' => '𝒢',
            'H' => 'ℋ',
            'I' => 'ℐ',
            'J' => '𝒥',
            'K' => '𝒦',
            'L' => 'ℒ',
            'M' => 'ℳ',
            'N' => '𝒩',
            'O' => '𝒪',
            'P' => '𝒫',
            'Q' => '𝒬',
            'R' => 'ℛ',
            'S' => '𝒮',
            'T' => '𝒯',
            'U' => '𝒰',
            'V' => '𝒱',
            'W' => '𝒲',
            'X' => '𝒳',
            'Y' => '𝒴',
            'Z' => '𝒵',
            'a' => '𝒶',
            'b' => '𝒷',
            'c' => '𝒸',
            'd' => '𝒹',
            'e' => 'ℯ',
            'f' => '𝒻',
            'g' => 'ℊ',
            'h' => '𝒽',
            'i' => '𝒾',
            'j' => '𝒿',
            'k' => '𝓀',
            'l' => '𝓁',
            'm' => '𝓂',
            'n' => '𝓃',
            'o' => 'ℴ',
            'p' => '𝓅',
            'q' => '𝓆',
            'r' => '𝓇',
            's' => '𝓈',
            't' => '𝓉',
            'u' => '𝓊',
            'v' => '𝓋',
            'w' => '𝓌',
            'x' => '𝓍',
            'y' => '𝓎',
            'z' => '𝓏',
            other => other,
        };
        out.push(mapped);
    }
    out
}

/// Convert ASCII letters (`A-Z`, `a-z`) in `input` to Unicode Mathematical Fraktur characters,
/// preserving non-letter characters unchanged.
#[must_use]
pub fn to_fraktur(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 4);
    for ch in input.chars() {
        let mapped = match ch {
            'A' => '𝔄',
            'B' => '𝔅',
            'C' => 'ℭ',
            'D' => '𝔇',
            'E' => '𝔈',
            'F' => '𝔉',
            'G' => '𝔊',
            'H' => 'ℌ',
            'I' => 'ℑ',
            'J' => '𝔍',
            'K' => '𝔎',
            'L' => '𝔏',
            'M' => '𝔐',
            'N' => '𝔑',
            'O' => '𝔒',
            'P' => '𝔓',
            'Q' => '𝔔',
            'R' => 'ℜ',
            'S' => '𝔖',
            'T' => '𝔗',
            'U' => '𝔘',
            'V' => '𝔙',
            'W' => '𝔚',
            'X' => '𝔛',
            'Y' => '𝔜',
            'Z' => 'ℨ',
            'a'..='z' => {
                let offset = u32::from(ch as u8 - b'a');
                char::from_u32(0x1D51E + offset).unwrap_or(ch)
            }
            other => other,
        };
        out.push(mapped);
    }
    out
}

/// Convert ASCII alphanumeric characters (`A-Z`, `a-z`, `0-9`) in `input` to Unicode Mathematical
/// Double-Struck (blackboard bold) characters, preserving other characters unchanged.
#[must_use]
pub fn to_blackboard_bold(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 4);
    for ch in input.chars() {
        let mapped = match ch {
            'C' => 'ℂ',
            'H' => 'ℍ',
            'N' => 'ℕ',
            'P' => 'ℙ',
            'Q' => 'ℚ',
            'R' => 'ℝ',
            'Z' => 'ℤ',
            'A'..='Z' => {
                let offset = u32::from(ch as u8 - b'A');
                char::from_u32(0x1D538 + offset).unwrap_or(ch)
            }
            'a'..='z' => {
                let offset = u32::from(ch as u8 - b'a');
                char::from_u32(0x1D552 + offset).unwrap_or(ch)
            }
            '0'..='9' => {
                let offset = u32::from(ch as u8 - b'0');
                char::from_u32(0x1D7D8 + offset).unwrap_or(ch)
            }
            other => other,
        };
        out.push(mapped);
    }
    out
}

/// Convert `input` into Unicode superscript characters if every character has a standard Unicode
/// superscript representation. Returns `None` for empty strings or unsupported characters.
#[must_use]
pub fn to_unicode_superscript(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(input.len() * 3);
    for ch in input.chars() {
        let sup = match ch {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            '+' => '⁺',
            '-' | '−' => '⁻',
            '=' => '⁼',
            '(' => '⁽',
            ')' => '⁾',
            ' ' => ' ',
            'a' => 'ᵃ',
            'b' => 'ᵇ',
            'c' => 'ᶜ',
            'd' => 'ᵈ',
            'e' => 'ᵉ',
            'f' => 'ᶠ',
            'g' => 'ᵍ',
            'h' => 'ʰ',
            'i' => 'ⁱ',
            'j' => 'ʲ',
            'k' => 'ᵏ',
            'l' => 'ˡ',
            'm' => 'ᵐ',
            'n' => 'ⁿ',
            'o' => 'ᵒ',
            'p' => 'ᵖ',
            'r' => 'ʳ',
            's' => 'ˢ',
            't' => 'ᵗ',
            'u' => 'ᵘ',
            'v' => 'ᵛ',
            'w' => 'ʷ',
            'x' => 'ˣ',
            'y' => 'ʸ',
            'z' => 'ᶻ',
            'A' => 'ᴬ',
            'B' => 'ᴮ',
            'D' => 'ᴰ',
            'E' => 'ᴱ',
            'G' => 'ᴳ',
            'H' => 'ᴴ',
            'I' => 'ᴵ',
            'J' => 'ᴶ',
            'K' => 'ᴷ',
            'L' => 'ᴸ',
            'M' => 'ᴹ',
            'N' => 'ᴺ',
            'O' => 'ᴼ',
            'P' => 'ᴾ',
            'R' => 'ᴿ',
            'T' => 'ᵀ',
            'U' => 'ᵁ',
            'V' => 'ⱽ',
            'W' => 'ᵂ',
            'α' => 'ᵅ',
            'β' => 'ᵝ',
            'γ' => 'ᵞ',
            'δ' => 'ᵟ',
            'ε' => 'ᵋ',
            'θ' => 'ᶿ',
            'ι' => 'ᶥ',
            'φ' => 'ᵠ',
            'χ' => 'ᵡ',
            _ => return None,
        };
        out.push(sup);
    }
    Some(out)
}

/// Convert `input` into Unicode subscript characters if every character has a standard Unicode
/// subscript representation. Returns `None` for empty strings or unsupported characters.
#[must_use]
pub fn to_unicode_subscript(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(input.len() * 3);
    for ch in input.chars() {
        let sub = match ch {
            '0' => '₀',
            '1' => '₁',
            '2' => '₂',
            '3' => '₃',
            '4' => '₄',
            '5' => '₅',
            '6' => '₆',
            '7' => '₇',
            '8' => '₈',
            '9' => '₉',
            '+' => '₊',
            '-' | '−' => '₋',
            '=' => '₌',
            '(' => '₍',
            ')' => '₎',
            ' ' => ' ',
            'a' => 'ₐ',
            'e' => 'ₑ',
            'h' => 'ₕ',
            'i' => 'ᵢ',
            'j' => 'ⱼ',
            'k' => 'ₖ',
            'l' => 'ₗ',
            'm' => 'ₘ',
            'n' => 'ₙ',
            'o' => 'ₒ',
            'p' => 'ₚ',
            'r' => 'ᵣ',
            's' => 'ₛ',
            't' => 'ₜ',
            'u' => 'ᵤ',
            'v' => 'ᵥ',
            'x' => 'ₓ',
            'β' => 'ᵦ',
            'γ' => 'ᵧ',
            'ρ' => 'ᵨ',
            'φ' => 'ᵩ',
            'χ' => 'ᵪ',
            _ => return None,
        };
        out.push(sub);
    }
    Some(out)
}

/// Multi-character Typst math shorthands ordered longest-first to guarantee maximal munch.
const MATH_SHORTHANDS: &[(&str, &str, MathSymCategory)] = &[
    // 4-char shorthands
    ("<-->", "⟷", MathSymCategory::Operator),
    ("<==>", "⟺", MathSymCategory::Operator),
    ("|-->", "⟼", MathSymCategory::Operator),
    // 3-char shorthands
    ("<=>", "⇔", MathSymCategory::Operator),
    ("<->", "↔", MathSymCategory::Operator),
    ("|->", "↦", MathSymCategory::Operator),
    ("-->", "⟶", MathSymCategory::Operator),
    ("<--", "⟵", MathSymCategory::Operator),
    ("==>", "⟹", MathSymCategory::Operator),
    ("<==", "⟸", MathSymCategory::Operator),
    ("===", "≡", MathSymCategory::Comparison),
    ("...", "…", MathSymCategory::Default),
    ("->>", "↠", MathSymCategory::Operator),
    ("<<-", "↞", MathSymCategory::Operator),
    ("::=", "⩴", MathSymCategory::Comparison),
    ("<<<", "⋘", MathSymCategory::Comparison),
    (">>>", "⋙", MathSymCategory::Comparison),
    // 2-char shorthands
    ("=>", "⇒", MathSymCategory::Operator),
    ("->", "→", MathSymCategory::Operator),
    ("<-", "←", MathSymCategory::Operator),
    ("!=", "≠", MathSymCategory::Comparison),
    ("<=", "≤", MathSymCategory::Comparison),
    (">=", "≥", MathSymCategory::Comparison),
    ("~=", "≃", MathSymCategory::Comparison),
    (":=", "≔", MathSymCategory::Comparison),
    ("=:", "≕", MathSymCategory::Comparison),
    ("[|", "⟦", MathSymCategory::Default),
    ("|]", "⟧", MathSymCategory::Default),
    ("<<", "≪", MathSymCategory::Comparison),
    (">>", "≫", MathSymCategory::Comparison),
    ("~>", "⇝", MathSymCategory::Operator),
    ("<~", "⇜", MathSymCategory::Operator),
    ("||", "‖", MathSymCategory::Default),
];

/// Fast line-start index converting UTF-8 byte offsets into 0-based `(line, col_utf16)` positions.
struct LineIndex<'a> {
    source: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(source: &'a str) -> Self {
        let mut line_starts = vec![0usize];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            source,
            line_starts,
        }
    }

    fn line_and_utf16_col(&self, byte_offset: usize) -> (u32, u32) {
        let clamped = byte_offset.min(self.source.len());
        let line_idx = self
            .line_starts
            .partition_point(|&start| start <= clamped)
            .saturating_sub(1);
        let line_start = self.line_starts[line_idx];
        let col_utf16: u32 = self.source[line_start..clamped]
            .chars()
            .map(|c| c.len_utf16() as u32)
            .sum();
        (line_idx as u32, col_utf16)
    }

    fn push_span(
        &self,
        out: &mut Vec<MathConcealSpan>,
        byte_start: usize,
        byte_end: usize,
        replacement: String,
        category: MathSymCategory,
        style: MathSpanStyle,
    ) {
        self.push_span_with_script(
            out,
            byte_start,
            byte_end,
            replacement,
            category,
            style,
            MathScriptLayout::default(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_span_with_script(
        &self,
        out: &mut Vec<MathConcealSpan>,
        byte_start: usize,
        byte_end: usize,
        replacement: String,
        category: MathSymCategory,
        style: MathSpanStyle,
        script: MathScriptLayout,
    ) {
        if byte_start >= byte_end || byte_end > self.source.len() {
            return;
        }
        let slice = &self.source[byte_start..byte_end];
        if slice.contains(['\n', '\r']) {
            return;
        }
        let (line_start, start_col_utf16) = self.line_and_utf16_col(byte_start);
        let (line_end, end_col_utf16) = self.line_and_utf16_col(byte_end);
        if line_start != line_end || start_col_utf16 >= end_col_utf16 {
            return;
        }
        out.push(MathConcealSpan {
            line: line_start,
            start_col_utf16,
            end_col_utf16,
            byte_start,
            byte_end,
            replacement,
            category,
            style,
            script,
        });
    }
}

/// Skip a `//` line comment starting at `pos`, returning the byte index of `\n` or `bytes.len()`.
fn skip_line_comment(bytes: &[u8], mut pos: usize) -> usize {
    pos += 2;
    while pos < bytes.len() && bytes[pos] != b'\n' {
        pos += 1;
    }
    pos
}

/// Skip a Typst nested `/* ... */` block comment starting at `pos`.
fn skip_block_comment(bytes: &[u8], mut pos: usize) -> usize {
    pos += 2;
    let mut depth: usize = 1;
    while pos < bytes.len() && depth > 0 {
        if pos + 1 < bytes.len() && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
            depth += 1;
            pos += 2;
        } else if pos + 1 < bytes.len() && bytes[pos] == b'*' && bytes[pos + 1] == b'/' {
            depth -= 1;
            pos += 2;
        } else {
            pos += 1;
        }
    }
    pos
}

/// Skip a Typst raw block (3+ backticks) or inline raw span (1 backtick; 2 backticks is empty raw).
fn skip_raw_span(bytes: &[u8], pos: usize) -> usize {
    let mut run = 0usize;
    while pos + run < bytes.len() && bytes[pos + run] == b'`' {
        run += 1;
    }
    if run == 2 {
        // Typst treats `` as an empty inline raw literal.
        return pos + 2;
    }
    let mut cur = pos + run;
    if run == 1 {
        while cur < bytes.len() {
            if bytes[cur] == b'`' {
                return cur + 1;
            }
            cur += 1;
        }
        return bytes.len();
    }
    // Fenced raw block (run >= 3): closes at a run of at least `run` backticks.
    while cur < bytes.len() {
        if bytes[cur] == b'`' {
            let mut close_run = 0usize;
            while cur + close_run < bytes.len() && bytes[cur + close_run] == b'`' {
                close_run += 1;
            }
            if close_run >= run {
                return cur + close_run;
            }
            cur += close_run;
        } else {
            cur += 1;
        }
    }
    bytes.len()
}

/// Advance past a backslash escape (`\x`) in `source`, returning the next UTF-8 char boundary.
fn skip_escape(source: &str, pos: usize) -> usize {
    let after_slash = pos + 1;
    if after_slash >= source.len() {
        return source.len();
    }
    let next_ch = source[after_slash..].chars().next();
    match next_ch {
        Some(ch) => after_slash + ch.len_utf8(),
        None => source.len(),
    }
}

/// Skip a double-quoted string literal starting at `pos` (`source.as_bytes()[pos] == b'"'`),
/// returning the index immediately after the closing `"` (or `None` if unterminated).
fn find_string_end(source: &str, open_quote: usize, limit: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut pos = open_quote + 1;
    while pos < limit {
        match bytes[pos] {
            b'\\' => {
                pos = skip_escape(source, pos).min(limit);
            }
            b'"' => return Some(pos + 1),
            _ => pos += 1,
        }
    }
    None
}

/// Find the matching unescaped closing `$` for a math block whose content begins at `content_start`.
fn find_math_end(source: &str, content_start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut pos = content_start;
    while pos < bytes.len() {
        match bytes[pos] {
            b'/' if pos + 1 < bytes.len() && bytes[pos + 1] == b'/' => {
                pos = skip_line_comment(bytes, pos);
            }
            b'/' if pos + 1 < bytes.len() && bytes[pos + 1] == b'*' => {
                pos = skip_block_comment(bytes, pos);
            }
            b'"' => {
                pos = find_string_end(source, pos, bytes.len())?;
            }
            b'\\' => {
                pos = skip_escape(source, pos);
            }
            b'$' => return Some(pos),
            _ => pos += 1,
        }
    }
    None
}

/// Find the matching closing `)` for `(` at `open_paren`, respecting nested parentheses and strings.
/// Returns `None` if unmatched or if the range crosses a line break.
fn find_single_line_paren_close(source: &str, open_paren: usize, limit: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if open_paren >= limit || bytes[open_paren] != b'(' {
        return None;
    }
    let mut pos = open_paren + 1;
    let mut depth = 1usize;
    while pos < limit {
        match bytes[pos] {
            b'\n' | b'\r' => return None,
            b'\\' => pos = skip_escape(source, pos).min(limit),
            b'"' => {
                let end = find_string_end(source, pos, limit)?;
                if source[pos..end].contains(['\n', '\r']) {
                    return None;
                }
                pos = end;
            }
            b'(' => {
                depth += 1;
                pos += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(pos);
                }
                pos += 1;
            }
            _ => pos += 1,
        }
    }
    None
}

/// Return `true` if `s` contains a comma `,` at parenthesis/bracket/brace depth 0 (outside strings).
fn has_top_level_comma(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut depth = 0usize;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos = skip_escape(s, pos),
            b'"' => {
                pos = find_string_end(s, pos, bytes.len()).unwrap_or(bytes.len());
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                pos += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                pos += 1;
            }
            b',' if depth == 0 => return true,
            _ => pos += 1,
        }
    }
    false
}

/// Scan a dotted Typst identifier (`segment (. segment)*`) starting at `start` (up to `limit`).
///
/// Never consumes a trailing `.` unless immediately followed by an ASCII letter, and stops before
/// `_`, `^`, `-`, `}`, `)`, and whitespace so `alpha_1`, `alpha-beta`, `#sym.alpha.`, and
/// `#{ x + sym.alpha }` never over-consume.
fn scan_dotted_ident(bytes: &[u8], start: usize, limit: usize, allow_underscore: bool) -> usize {
    if start >= limit || !bytes[start].is_ascii_alphabetic() {
        return start;
    }
    let mut pos = start;
    loop {
        while pos < limit
            && (bytes[pos].is_ascii_alphanumeric() || (allow_underscore && bytes[pos] == b'_'))
        {
            pos += 1;
        }
        if pos + 1 < limit && bytes[pos] == b'.' && bytes[pos + 1].is_ascii_alphabetic() {
            pos += 1;
        } else {
            break;
        }
    }
    pos
}

/// Check if `name` is present in `cfg.blacklist`.
fn is_blacklisted(name: &str, cfg: &MathConcealConfig) -> bool {
    cfg.blacklist.iter().any(|entry| entry == name)
}

/// Resolve a Typst symbol name honoring `cfg.blacklist`, then `cfg.custom_symbols`, then the
/// built-in static table.
fn resolve_symbol<'a>(
    name: &str,
    cfg: &'a MathConcealConfig,
) -> Option<(&'a str, MathSymCategory)> {
    if is_blacklisted(name, cfg) {
        return None;
    }
    for custom in &cfg.custom_symbols {
        if custom.name == name {
            return Some((custom.symbol.as_str(), custom.category));
        }
    }
    lookup_math_symbol(name)
}

/// Map a Typst accent function name to its Unicode combining diacritical mark.
fn combining_accent_for(func_name: &str) -> Option<char> {
    match func_name {
        "hat" => Some('\u{0302}'),
        "tilde" => Some('\u{0303}'),
        "dot" => Some('\u{0307}'),
        "dot.double" | "diaer" => Some('\u{0308}'),
        "dot.triple" => Some('\u{20DB}'),
        "dot.quad" => Some('\u{20DC}'),
        "arrow" => Some('\u{20D7}'),
        "overline" => Some('\u{0305}'),
        "macron" | "bar" => Some('\u{0304}'),
        "breve" => Some('\u{0306}'),
        "acute" => Some('\u{0301}'),
        "grave" => Some('\u{0300}'),
        "caron" => Some('\u{030C}'),
        _ => None,
    }
}

/// Classify a Typst symbol identifier as a tall n-ary big operator for elevated limit layout.
fn classify_big_operator(name: &str) -> MathLimitBase {
    if name == "integral" || name.starts_with("integral.") || name == "sum.integral" {
        MathLimitBase::SlantedIntegral
    } else if matches!(name, "sum" | "product" | "product.co" | "co") || name.ends_with(".big") {
        MathLimitBase::UprightBigOp
    } else {
        MathLimitBase::Normal
    }
}

/// Returns `true` when `s` contains a script operator (`^` or `_`) outside string literals and
/// backslash escapes.
fn contains_nested_script(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos = skip_escape(s, pos),
            b'"' => {
                pos = find_string_end(s, pos, bytes.len()).unwrap_or(bytes.len());
            }
            b'^' | b'_' => return true,
            _ => pos += 1,
        }
    }
    false
}

/// Approximate character advance width in `em` of its own font for paired limit stacking.
fn approx_char_em_width(ch: char) -> f32 {
    match ch {
        ' ' => 0.28,
        'i' | 'j' | 'l' | '1' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '′' => 0.36,
        '(' | ')' | '[' | ']' | '/' => 0.38,
        '∞' | '∑' | '∏' | '∀' | '∃' | '→' | '←' | '↔' | '⇒' | '⇔' | '⟶' | '⟵' | '⟺' => {
            0.86
        }
        '+' | '−' | '-' | '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '≃' | '≡' | '∈' | '∉' => {
            0.70
        }
        'm' | 'w' | 'M' | 'W' | 'Ω' | 'Φ' | 'Ψ' | 'Σ' | 'Π' => 0.78,
        _ => 0.56,
    }
}

/// Font scale multiplier matching `ecclesia-shell`'s script sizing for `level` on `base`.
fn script_level_font_scale(level: MathScriptLevel, base: MathLimitBase) -> f32 {
    match level {
        MathScriptLevel::Baseline => 1.0,
        MathScriptLevel::Sup1 | MathScriptLevel::Sub1 => match base {
            MathLimitBase::SlantedIntegral | MathLimitBase::UprightBigOp => 0.66,
            MathLimitBase::Normal => 0.70,
        },
        MathScriptLevel::SupSup
        | MathScriptLevel::SupSub
        | MathScriptLevel::SubSup
        | MathScriptLevel::SubSub => 0.54,
    }
}

/// Estimate the rendered advance width (in milli-ems of the `1.0x` base font) of a slice of
/// emitted script spans so paired upper/lower limits stack cleanly without drift or overlap.
fn estimate_spans_width_milli_em(spans: &[MathConcealSpan]) -> u16 {
    let mut total_em = 0.0_f32;
    for sp in spans {
        if sp.style == MathSpanStyle::Hidden || sp.replacement.is_empty() {
            continue;
        }
        let scale = script_level_font_scale(sp.script.level, sp.script.base);
        let text_em: f32 = sp.replacement.chars().map(approx_char_em_width).sum();
        total_em += text_em * scale;
    }
    (total_em * 1000.0).round().clamp(0.0, 60_000.0) as u16
}

/// Render an inner math expression slice into a concealed plain string (used inside `abs(...)`,
/// `norm(...)`, `sqrt(...)`, and non-nested `^(...)` / `_(...)` groups).
fn render_inline_math_expr(expr: &str, cfg: &MathConcealConfig) -> String {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let bytes = trimmed.as_bytes();
    let mut pos = 0usize;
    let mut out = String::with_capacity(trimmed.len());

    while pos < bytes.len() {
        // String literal inside expression: preserve verbatim (or strip quotes if configured).
        if bytes[pos] == b'"'
            && let Some(end) = find_string_end(trimmed, pos, bytes.len())
        {
            if cfg.hide_string_quotes {
                out.push_str(&trimmed[pos + 1..end - 1]);
            } else {
                out.push_str(&trimmed[pos..end]);
            }
            pos = end;
            continue;
        }

        // Function calls inside inner expressions (e.g. `abs(hat(x))`, `sqrt(cal(A))`).
        if bytes[pos].is_ascii_alphabetic() {
            let ident_end = scan_dotted_ident(bytes, pos, bytes.len(), false);
            let ident = &trimmed[pos..ident_end];
            if ident_end < bytes.len()
                && bytes[ident_end] == b'('
                && let Some(close) = find_single_line_paren_close(trimmed, ident_end, bytes.len())
                && let Some((rendered, _)) =
                    try_render_math_call(ident, &trimmed[ident_end + 1..close], cfg)
            {
                out.push_str(&rendered);
                pos = close + 1;
                continue;
            }
            let lookup_name = ident.strip_prefix("sym.").unwrap_or(ident);
            if let Some((glyph, cat)) = resolve_symbol(lookup_name, cfg)
                && (cat != MathSymCategory::Space || cfg.render_spaces)
            {
                out.push_str(glyph);
                pos = ident_end;
                continue;
            }
            out.push_str(ident);
            pos = ident_end;
            continue;
        }

        // Nested superscript / subscript inside flat inner expressions (e.g. `abs(x^2)`).
        if cfg.mode >= MathConcealMode::Medium && (bytes[pos] == b'^' || bytes[pos] == b'_') {
            let is_sup = bytes[pos] == b'^';
            if let Some((end, rendered, _)) =
                parse_flat_script_fallback(trimmed, pos, bytes.len(), is_sup, cfg)
            {
                out.push_str(&rendered);
                pos = end;
                continue;
            }
        }

        // Shorthands inside inner expressions (matched longest-first before standalone `-`).
        let mut matched_shorthand = false;
        for &(pattern, glyph, _) in MATH_SHORTHANDS {
            if trimmed[pos..].starts_with(pattern) && !is_blacklisted(pattern, cfg) {
                out.push_str(glyph);
                pos += pattern.len();
                matched_shorthand = true;
                break;
            }
        }
        if matched_shorthand {
            continue;
        }

        // Replace ASCII hyphen-minus with true mathematical minus (`U+2212`).
        if bytes[pos] == b'-' {
            out.push('−');
            pos += 1;
            continue;
        }

        if let Some(ch) = trimmed[pos..].chars().next() {
            out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

/// Flat-string fallback used only inside single-span calls like `abs(...)` / `norm(...)` where
/// Unicode super/subscripts are substituted when every character has a Unicode form.
fn parse_flat_script_fallback(
    source: &str,
    pos: usize,
    limit: usize,
    is_sup: bool,
    cfg: &MathConcealConfig,
) -> Option<(usize, String, MathSymCategory)> {
    let (byte_end, resolved_inner, inferred_cat) =
        parse_script_atom_plain(source, pos, limit, cfg)?;
    let replacement = if is_sup {
        to_unicode_superscript(&resolved_inner).unwrap_or(resolved_inner)
    } else {
        to_unicode_subscript(&resolved_inner).unwrap_or(resolved_inner)
    };
    Some((byte_end, replacement, inferred_cat))
}

/// Try rendering a single-argument math function call (`cal`, `frak`, `bb`, combining accents,
/// `abs`, `norm`, `sqrt`) according to `cfg.mode`.
fn try_render_math_call(
    func_name: &str,
    raw_arg: &str,
    cfg: &MathConcealConfig,
) -> Option<(String, MathSymCategory)> {
    if is_blacklisted(func_name, cfg) {
        return None;
    }
    let arg = raw_arg.trim();
    if arg.is_empty() || has_top_level_comma(arg) {
        return None;
    }

    // Medium+ math alphabet transforms.
    if cfg.mode >= MathConcealMode::Medium {
        match func_name {
            "cal" => {
                if !arg.chars().any(|c| c.is_ascii_alphabetic()) {
                    return None;
                }
                let converted = to_calligraphic(arg);
                let cat = if arg.chars().all(|c| !c.is_ascii_uppercase()) {
                    MathSymCategory::Letter
                } else {
                    MathSymCategory::BigLetter
                };
                return Some((converted, cat));
            }
            "frak" => {
                if !arg.chars().any(|c| c.is_ascii_alphabetic()) {
                    return None;
                }
                let converted = to_fraktur(arg);
                let cat = if arg.chars().all(|c| !c.is_ascii_uppercase()) {
                    MathSymCategory::Letter
                } else {
                    MathSymCategory::BigLetter
                };
                return Some((converted, cat));
            }
            "bb" => {
                if !arg.chars().any(|c| c.is_ascii_alphanumeric()) {
                    return None;
                }
                return Some((to_blackboard_bold(arg), MathSymCategory::Set));
            }
            _ => {}
        }
    }

    // Complex mode: single-letter combining accents, abs, norm, sqrt.
    if cfg.mode >= MathConcealMode::Complex {
        if let Some(combining) = combining_accent_for(func_name) {
            let base = resolve_single_letter_accent_base(arg, cfg)?;
            let mut out = String::with_capacity(base.len() + combining.len_utf8());
            out.push_str(&base);
            out.push(combining);
            return Some((out, MathSymCategory::Letter));
        }

        match func_name {
            "abs" => {
                let inner = render_inline_math_expr(arg, cfg);
                return Some((format!("|{inner}|"), MathSymCategory::Default));
            }
            "norm" => {
                let inner = render_inline_math_expr(arg, cfg);
                return Some((format!("‖{inner}‖"), MathSymCategory::Default));
            }
            "sqrt" => {
                let inner = render_inline_math_expr(arg, cfg);
                let needs_parens = inner
                    .chars()
                    .any(|c| matches!(c, ' ' | '+' | '-' | '−' | '/'));
                let rendered = if needs_parens {
                    format!("√({inner})")
                } else {
                    format!("√{inner}")
                };
                return Some((rendered, MathSymCategory::Operator));
            }
            _ => {}
        }
    }

    None
}

/// Resolve the base character for a single-letter combining accent (e.g. `"x"` -> `"x"`,
/// `"alpha"` -> `"α"`). Returns `None` for multi-character expressions.
fn resolve_single_letter_accent_base(arg: &str, cfg: &MathConcealConfig) -> Option<String> {
    let mut chars = arg.chars();
    if let (Some(first), None) = (chars.next(), chars.next()) {
        if first.is_alphabetic() {
            return Some(first.to_string());
        }
        return None;
    }
    let lookup_name = arg.strip_prefix("sym.").unwrap_or(arg);
    let (glyph, _) = resolve_symbol(lookup_name, cfg)?;
    let mut gchars = glyph.chars();
    if let (Some(first), None) = (gchars.next(), gchars.next())
        && first.is_alphabetic()
    {
        return Some(first.to_string());
    }
    None
}

/// Strip redundant outer matching parentheses from `s` when `hide_unnecessary_delimiters` is enabled
/// (e.g., `((x))` -> `x`).
fn strip_redundant_outer_parens(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        if t.len() >= 2
            && t.starts_with('(')
            && t.ends_with(')')
            && let Some(close) = find_single_line_paren_close(t, 0, t.len())
            && close + 1 == t.len()
        {
            s = &t[1..t.len() - 1];
            continue;
        }
        return t;
    }
}

/// Parse a single-line non-nested superscript (`^...`) or subscript (`_...`) argument starting at
/// `pos`, returning `(byte_end, plain_rendered_text, category)` in normal glyph form (never mangled
/// into incomplete Unicode super/subscript fallback characters).
fn parse_script_atom_plain(
    source: &str,
    pos: usize,
    limit: usize,
    cfg: &MathConcealConfig,
) -> Option<(usize, String, MathSymCategory)> {
    let bytes = source.as_bytes();
    let arg_start = pos + 1;
    if arg_start >= limit {
        return None;
    }

    let (byte_end, resolved_inner, inferred_cat) = match bytes[arg_start] {
        b'(' => {
            let close = find_single_line_paren_close(source, arg_start, limit)?;
            let raw_inner = &source[arg_start + 1..close];
            let effective_inner = if cfg.hide_unnecessary_delimiters {
                strip_redundant_outer_parens(raw_inner)
            } else {
                raw_inner.trim()
            };
            if effective_inner.is_empty() {
                return None;
            }
            let rendered = render_inline_math_expr(effective_inner, cfg);
            let cat = if rendered.chars().all(|c| c.is_ascii_digit()) {
                MathSymCategory::Number
            } else {
                MathSymCategory::Letter
            };
            (close + 1, rendered, cat)
        }
        b if b.is_ascii_digit() => {
            let mut end = arg_start;
            while end < limit && bytes[end].is_ascii_digit() {
                end += 1;
            }
            (
                end,
                source[arg_start..end].to_owned(),
                MathSymCategory::Number,
            )
        }
        b if b.is_ascii_alphabetic() => {
            let end = scan_dotted_ident(bytes, arg_start, limit, false);
            let ident = &source[arg_start..end];
            // Do not hijack a function call like `x^cal(A)` as plain ident `cal`.
            if end < limit
                && bytes[end] == b'('
                && let Some(close) = find_single_line_paren_close(source, end, limit)
                && let Some((rendered, cat)) =
                    try_render_math_call(ident, &source[end + 1..close], cfg)
            {
                return Some((close + 1, rendered, cat));
            }
            let lookup_name = ident.strip_prefix("sym.").unwrap_or(ident);
            if let Some((glyph, cat)) = resolve_symbol(lookup_name, cfg) {
                if cat != MathSymCategory::Space || cfg.render_spaces {
                    (end, glyph.to_owned(), cat)
                } else {
                    (end, ident.to_owned(), MathSymCategory::Letter)
                }
            } else {
                (end, ident.to_owned(), MathSymCategory::Letter)
            }
        }
        _ => return None,
    };

    Some((byte_end, resolved_inner, inferred_cat))
}

/// Emit spans for the interior `[start, end)` of a parenthesized script group (`^(...)` / `_(...)`)
/// at `level` (e.g. `Sup1` for `-x^2` inside `e^(-x^2)`), recursively promoting nested `^` / `_`
/// attachments to `SupSup` / `SupSub` / `SubSup` / `SubSub` so exponents never drop to baseline.
#[allow(clippy::too_many_arguments)]
fn emit_script_group_interior(
    source: &str,
    start: usize,
    end: usize,
    level: MathScriptLevel,
    base: MathLimitBase,
    cfg: &MathConcealConfig,
    line_index: &LineIndex<'_>,
    out: &mut Vec<MathConcealSpan>,
) {
    let bytes = source.as_bytes();
    let style = if level.is_superscript() {
        MathSpanStyle::Superscript
    } else {
        MathSpanStyle::Subscript
    };
    let script_layout = MathScriptLayout {
        level,
        base,
        ..MathScriptLayout::default()
    };

    let mut pos = start;
    let mut run_start: Option<usize> = None;
    let mut run_end: usize = start;
    let mut run_text = String::new();

    let flush_run = |run_start: &mut Option<usize>,
                     run_end: usize,
                     run_text: &mut String,
                     out: &mut Vec<MathConcealSpan>| {
        if let Some(rs) = run_start.take() {
            if !run_text.is_empty() && rs < run_end {
                let cat = if run_text.chars().all(|c| c.is_ascii_digit()) {
                    MathSymCategory::Number
                } else {
                    MathSymCategory::Letter
                };
                line_index.push_span_with_script(
                    out,
                    rs,
                    run_end,
                    std::mem::take(run_text),
                    cat,
                    style,
                    script_layout,
                );
            } else {
                run_text.clear();
            }
        }
    };

    while pos < end {
        // String literal inside script: preserve cleanly at this script level.
        if bytes[pos] == b'"'
            && let Some(str_end) = find_string_end(source, pos, end)
        {
            if run_start.is_none() {
                run_start = Some(pos);
            }
            if cfg.hide_string_quotes && str_end >= pos + 2 {
                run_text.push_str(&source[pos + 1..str_end - 1]);
            } else {
                run_text.push_str(&source[pos..str_end]);
            }
            run_end = str_end;
            pos = str_end;
            continue;
        }

        // Nested superscript (`^`) or subscript (`_`) inside this script group!
        if bytes[pos] == b'^' || bytes[pos] == b'_' {
            flush_run(&mut run_start, run_end, &mut run_text, out);
            if let Some(after_nested) = emit_script_attachment_chain(
                source,
                pos,
                end,
                level,
                MathLimitBase::Normal,
                cfg,
                line_index,
                out,
            ) {
                pos = after_nested;
                continue;
            }
            // Fallback: preserve stray sigil inside script run so it stays elevated.
            if run_start.is_none() {
                run_start = Some(pos);
            }
            run_text.push(bytes[pos] as char);
            pos += 1;
            run_end = pos;
            continue;
        }

        // Function call or symbol inside script group.
        if bytes[pos].is_ascii_alphabetic() {
            let ident_end = scan_dotted_ident(bytes, pos, end, false);
            let ident = &source[pos..ident_end];
            if ident_end < end
                && bytes[ident_end] == b'('
                && let Some(close) = find_single_line_paren_close(source, ident_end, end)
                && let Some((rendered, _)) =
                    try_render_math_call(ident, &source[ident_end + 1..close], cfg)
            {
                if run_start.is_none() {
                    run_start = Some(pos);
                }
                run_text.push_str(&rendered);
                pos = close + 1;
                run_end = pos;
                continue;
            }
            let lookup_name = ident.strip_prefix("sym.").unwrap_or(ident);
            if run_start.is_none() {
                run_start = Some(pos);
            }
            if let Some((glyph, cat)) = resolve_symbol(lookup_name, cfg)
                && (cat != MathSymCategory::Space || cfg.render_spaces)
            {
                run_text.push_str(glyph);
            } else {
                run_text.push_str(ident);
            }
            pos = ident_end;
            run_end = pos;
            continue;
        }

        // Shorthands inside script group.
        let mut matched_shorthand = false;
        let rem = &source[pos..end];
        for &(pattern, glyph, _) in MATH_SHORTHANDS {
            if rem.starts_with(pattern) && !is_blacklisted(pattern, cfg) {
                if run_start.is_none() {
                    run_start = Some(pos);
                }
                run_text.push_str(glyph);
                pos += pattern.len();
                run_end = pos;
                matched_shorthand = true;
                break;
            }
        }
        if matched_shorthand {
            continue;
        }

        // Mathematical minus (`-` -> `−`) inside script expressions (e.g. `e^(-x^2)`).
        if bytes[pos] == b'-' {
            if run_start.is_none() {
                run_start = Some(pos);
            }
            run_text.push('−');
            pos += 1;
            run_end = pos;
            continue;
        }

        if let Some(ch) = source[pos..end].chars().next() {
            if run_start.is_none() {
                run_start = Some(pos);
            }
            run_text.push(ch);
            pos += ch.len_utf8();
            run_end = pos;
        } else {
            break;
        }
    }

    flush_run(&mut run_start, run_end, &mut run_text, out);
}

/// Emit spans for one script attachment (`^...` or `_...`) starting at `pos` under `parent_level`
/// and `base`. Returns the byte offset immediately after the attachment on success.
#[allow(clippy::too_many_arguments)]
fn emit_single_script_attachment(
    source: &str,
    pos: usize,
    limit: usize,
    parent_level: MathScriptLevel,
    base: MathLimitBase,
    cfg: &MathConcealConfig,
    line_index: &LineIndex<'_>,
    out: &mut Vec<MathConcealSpan>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let is_sup = bytes[pos] == b'^';
    let child_level = parent_level.push(is_sup);
    let style = if is_sup {
        MathSpanStyle::Superscript
    } else {
        MathSpanStyle::Subscript
    };
    let arg_start = pos + 1;
    if arg_start >= limit {
        return None;
    }

    // Parenthesized script group `^(...)` / `_(...)` that contains a nested `^` or `_`:
    // hide `^(` and `)` and emit true multi-level recursive script spans so expressions like
    // `e^(-x^2)`, `exp^(x^2)`, and `e^(-(x - mu)^2 / (2 sigma^2))` preserve nested heights!
    if bytes[arg_start] == b'('
        && let Some(close) = find_single_line_paren_close(source, arg_start, limit)
    {
        let raw_inner = &source[arg_start + 1..close];
        if !raw_inner.trim().is_empty() && contains_nested_script(raw_inner) {
            let mut inner_start = arg_start + 1;
            let mut inner_end = close;
            // Trim leading/trailing whitespace into the hidden delimiters so there is no gap
            // between `e` and `−x²` in `e^( -x^2 )`.
            while inner_start < inner_end && bytes[inner_start].is_ascii_whitespace() {
                inner_start += 1;
            }
            while inner_end > inner_start && bytes[inner_end - 1].is_ascii_whitespace() {
                inner_end -= 1;
            }
            line_index.push_span(
                out,
                pos,
                inner_start,
                String::new(),
                MathSymCategory::Default,
                MathSpanStyle::Hidden,
            );
            emit_script_group_interior(
                source,
                inner_start,
                inner_end,
                child_level,
                base,
                cfg,
                line_index,
                out,
            );
            line_index.push_span(
                out,
                inner_end,
                close + 1,
                String::new(),
                MathSymCategory::Default,
                MathSpanStyle::Hidden,
            );
            return Some(close + 1);
        }
    }

    let (byte_end, resolved_inner, cat) = parse_script_atom_plain(source, pos, limit, cfg)?;
    line_index.push_span_with_script(
        out,
        pos,
        byte_end,
        resolved_inner,
        cat,
        style,
        MathScriptLayout {
            level: child_level,
            base,
            ..MathScriptLayout::default()
        },
    );
    Some(byte_end)
}

/// Emit a script attachment starting at `pos` AND, when immediately followed by the opposite script
/// sigil (`_sub^sup` or `^sup_sub`), pair both scripts with vertical stacking width metadata so
/// limits like `integral_0^infinity`, `sum_(i=1)^n`, and `x_i^2` stack cleanly.
#[allow(clippy::too_many_arguments)]
fn emit_script_attachment_chain(
    source: &str,
    pos: usize,
    limit: usize,
    parent_level: MathScriptLevel,
    base: MathLimitBase,
    cfg: &MathConcealConfig,
    line_index: &LineIndex<'_>,
    out: &mut Vec<MathConcealSpan>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let first_sigil = bytes[pos];
    let opposite_sigil = if first_sigil == b'^' { b'_' } else { b'^' };

    let first_span_start = out.len();
    let first_end = emit_single_script_attachment(
        source,
        pos,
        limit,
        parent_level,
        base,
        cfg,
        line_index,
        out,
    )?;
    let first_span_end = out.len();

    // Check for an immediately adjacent opposite script (`_0^infinity`, `^infinity_0`, `_(i=1)^n`, `x_i^2`).
    if first_end < limit && bytes[first_end] == opposite_sigil {
        let peer_width_milli_em =
            estimate_spans_width_milli_em(&out[first_span_start..first_span_end]);
        let second_span_start = out.len();
        if let Some(second_end) = emit_single_script_attachment(
            source,
            first_end,
            limit,
            parent_level,
            base,
            cfg,
            line_index,
            out,
        ) {
            let second_span_end = out.len();
            let own_width_milli_em =
                estimate_spans_width_milli_em(&out[second_span_start..second_span_end]);
            let first_visible = (second_span_start..second_span_end)
                .find(|&i| out[i].style != MathSpanStyle::Hidden);
            let last_visible = (second_span_start..second_span_end)
                .rev()
                .find(|&i| out[i].style != MathSpanStyle::Hidden);
            if let Some(fi) = first_visible {
                out[fi].script.paired_stack_start = true;
                out[fi].script.peer_width_milli_em = peer_width_milli_em;
                out[fi].script.own_width_milli_em = own_width_milli_em;
            }
            if let Some(li) = last_visible {
                out[li].script.paired_stack_end = true;
                out[li].script.peer_width_milli_em = peer_width_milli_em;
                out[li].script.own_width_milli_em = own_width_milli_em;
            }
            return Some(second_end);
        }
    }

    Some(first_end)
}

/// Check if a grouping `(` at `open_paren` .. `close_paren` is an unnecessary precedence delimiter
/// immediately adjacent to a math fraction `/` (e.g. `(a + b) / c` or `a / (b + c)`).
fn is_unnecessary_fraction_group(
    bytes: &[u8],
    region_start: usize,
    open_paren: usize,
    close_paren: usize,
    region_end: usize,
) -> bool {
    // Check for `/` right after `)` (skipping horizontal spaces).
    let mut after = close_paren + 1;
    while after < region_end && matches!(bytes[after], b' ' | b'\t') {
        after += 1;
    }
    if after < region_end && bytes[after] == b'/' {
        let is_comment = after + 1 < region_end && matches!(bytes[after + 1], b'/' | b'*');
        if !is_comment {
            return true;
        }
    }

    // Check for `/` right before `(` (skipping horizontal spaces).
    let mut before = open_paren;
    while before > region_start && matches!(bytes[before - 1], b' ' | b'\t') {
        before -= 1;
    }
    before > region_start && bytes[before - 1] == b'/'
}

/// Process a `$ ... $` math content region `[start, end)` and append spans to `out`.
fn process_math_region(
    source: &str,
    start: usize,
    end: usize,
    cfg: &MathConcealConfig,
    line_index: &LineIndex<'_>,
    out: &mut Vec<MathConcealSpan>,
) {
    let bytes = source.as_bytes();
    let mut pos = start;
    // Tracks the byte offset & limit-base classification of the immediately preceding big operator
    // (`integral`, `sum`, `product`, etc.) so immediately adjacent `_...^...` scripts know to use
    // tall limit elevation and optical integral/big-op kerning.
    let mut prev_big_op: Option<(usize, MathLimitBase)> = None;

    while pos < end {
        // Line comment inside math.
        if bytes[pos] == b'/' && pos + 1 < end && bytes[pos + 1] == b'/' {
            pos = skip_line_comment(bytes, pos).min(end);
            continue;
        }

        // Nested block comment inside math.
        if bytes[pos] == b'/' && pos + 1 < end && bytes[pos + 1] == b'*' {
            pos = skip_block_comment(bytes, pos).min(end);
            continue;
        }

        // String literal inside math: never conceal interior contents.
        if bytes[pos] == b'"' {
            if let Some(str_end) = find_string_end(source, pos, end) {
                if cfg.hide_string_quotes && str_end >= pos + 2 {
                    line_index.push_span(
                        out,
                        pos,
                        pos + 1,
                        String::new(),
                        MathSymCategory::StringLit,
                        MathSpanStyle::Hidden,
                    );
                    line_index.push_span(
                        out,
                        str_end - 1,
                        str_end,
                        String::new(),
                        MathSymCategory::StringLit,
                        MathSpanStyle::Hidden,
                    );
                }
                pos = str_end;
                continue;
            }
            pos += 1;
            continue;
        }

        // Backslash: math line break (`\` followed by whitespace or end-of-math) vs escape.
        if bytes[pos] == b'\\' {
            let is_linebreak =
                pos + 1 >= end || matches!(bytes[pos + 1], b' ' | b'\t' | b'\r' | b'\n');
            if is_linebreak {
                if !is_blacklisted("\\", cfg) {
                    line_index.push_span(
                        out,
                        pos,
                        pos + 1,
                        "⮰".to_owned(),
                        MathSymCategory::Operator,
                        MathSpanStyle::Normal,
                    );
                }
                pos += 1;
            } else {
                pos = skip_escape(source, pos).min(end);
            }
            continue;
        }

        // Optional hiding of unnecessary grouping parentheses around math fractions.
        if cfg.hide_unnecessary_delimiters
            && cfg.mode >= MathConcealMode::Medium
            && bytes[pos] == b'('
            && let Some(close) = find_single_line_paren_close(source, pos, end)
            && is_unnecessary_fraction_group(bytes, start, pos, close, end)
        {
            line_index.push_span(
                out,
                pos,
                pos + 1,
                String::new(),
                MathSymCategory::Default,
                MathSpanStyle::Hidden,
            );
            process_math_region(source, pos + 1, close, cfg, line_index, out);
            line_index.push_span(
                out,
                close,
                close + 1,
                String::new(),
                MathSymCategory::Default,
                MathSpanStyle::Hidden,
            );
            pos = close + 1;
            continue;
        }

        // Superscript (`^`) and subscript (`_`) attachments (Medium+), including paired limits
        // (`integral_0^infinity`, `sum_(i=1)^n`, `x_i^2`) and nested scripts (`e^(-x^2)`).
        if cfg.mode >= MathConcealMode::Medium && (bytes[pos] == b'^' || bytes[pos] == b'_') {
            let limit_base = match prev_big_op {
                Some((op_end, base)) if op_end == pos => base,
                _ => MathLimitBase::Normal,
            };
            prev_big_op = None;
            if let Some(attach_end) = emit_script_attachment_chain(
                source,
                pos,
                end,
                MathScriptLevel::Baseline,
                limit_base,
                cfg,
                line_index,
                out,
            ) {
                pos = attach_end;
                continue;
            }
            pos += 1;
            continue;
        }

        // Dotted identifier: either a function call (`cal(...)`, `hat(x)`, `abs(x)`, `sqrt(...)`)
        // or a symbol (`alpha`, `arrow.r.double`, `RR`, `integral`, `sum`, `dif`, `sym.alpha`).
        if bytes[pos].is_ascii_alphabetic() {
            let ident_end = scan_dotted_ident(bytes, pos, end, false);
            let ident = &source[pos..ident_end];

            // Function call form (`Medium`+ and `Complex`).
            if cfg.mode >= MathConcealMode::Medium
                && ident_end < end
                && bytes[ident_end] == b'('
                && let Some(close) = find_single_line_paren_close(source, ident_end, end)
            {
                let inner_slice = &source[ident_end + 1..close];
                // Recursive `sqrt(...)` when the radicand contains nested scripts (e.g.
                // `sqrt(1 - x^2)`, `sqrt(e^(-x^2))`), so scripts stay GPU-elevated instead of
                // dropping to flat Unicode!
                if cfg.mode >= MathConcealMode::Complex
                    && ident == "sqrt"
                    && !is_blacklisted("sqrt", cfg)
                    && !inner_slice.trim().is_empty()
                    && !has_top_level_comma(inner_slice)
                    && contains_nested_script(inner_slice)
                {
                    let trimmed = inner_slice.trim();
                    let needs_parens = trimmed
                        .chars()
                        .any(|c| matches!(c, ' ' | '+' | '-' | '−' | '/'));
                    line_index.push_span(
                        out,
                        pos,
                        ident_end + 1,
                        if needs_parens {
                            "√(".to_owned()
                        } else {
                            "√".to_owned()
                        },
                        MathSymCategory::Operator,
                        MathSpanStyle::Normal,
                    );
                    process_math_region(source, ident_end + 1, close, cfg, line_index, out);
                    if !needs_parens {
                        line_index.push_span(
                            out,
                            close,
                            close + 1,
                            String::new(),
                            MathSymCategory::Default,
                            MathSpanStyle::Hidden,
                        );
                    }
                    prev_big_op = None;
                    pos = close + 1;
                    continue;
                }

                if let Some((replacement, cat)) = try_render_math_call(ident, inner_slice, cfg) {
                    line_index.push_span(
                        out,
                        pos,
                        close + 1,
                        replacement,
                        cat,
                        MathSpanStyle::Normal,
                    );
                    prev_big_op = None;
                    pos = close + 1;
                    continue;
                }
            }

            // Symbol lookup (`Basic`+): supports both `alpha` and `sym.alpha` in math mode.
            let lookup_name = ident.strip_prefix("sym.").unwrap_or(ident);
            if let Some((glyph, cat)) = resolve_symbol(lookup_name, cfg) {
                if cat == MathSymCategory::Space {
                    if cfg.render_spaces {
                        line_index.push_span(
                            out,
                            pos,
                            ident_end,
                            glyph.to_owned(),
                            cat,
                            MathSpanStyle::SpacePill,
                        );
                    }
                    prev_big_op = None;
                } else {
                    let big_op_base = classify_big_operator(lookup_name);
                    let span_style = if big_op_base != MathLimitBase::Normal {
                        prev_big_op = Some((ident_end, big_op_base));
                        MathSpanStyle::BigOperator
                    } else if lookup_name == "dif" {
                        prev_big_op = None;
                        MathSpanStyle::Differential
                    } else {
                        prev_big_op = None;
                        MathSpanStyle::Normal
                    };
                    line_index.push_span(out, pos, ident_end, glyph.to_owned(), cat, span_style);
                }
            } else {
                prev_big_op = None;
            }

            pos = ident_end;
            continue;
        }

        // Skip numeric runs intact so digits never split accidentally.
        if bytes[pos].is_ascii_digit() {
            prev_big_op = None;
            while pos < end && bytes[pos].is_ascii_digit() {
                pos += 1;
            }
            continue;
        }

        // Multi-character Typst math shorthands (`Basic`+), matched longest-first.
        let mut matched_shorthand = false;
        let rem = &source[pos..end];
        for &(pattern, glyph, cat) in MATH_SHORTHANDS {
            if rem.starts_with(pattern) {
                if !is_blacklisted(pattern, cfg) {
                    line_index.push_span(
                        out,
                        pos,
                        pos + pattern.len(),
                        glyph.to_owned(),
                        cat,
                        MathSpanStyle::Normal,
                    );
                }
                prev_big_op = None;
                pos += pattern.len();
                matched_shorthand = true;
                break;
            }
        }
        if matched_shorthand {
            continue;
        }

        // Replace standalone ASCII `-` with true mathematical minus (`U+2212`) in Complex mode.
        if cfg.mode >= MathConcealMode::Complex && bytes[pos] == b'-' && !is_blacklisted("-", cfg) {
            line_index.push_span(
                out,
                pos,
                pos + 1,
                "−".to_owned(),
                MathSymCategory::Operator,
                MathSpanStyle::Normal,
            );
            prev_big_op = None;
            pos += 1;
            continue;
        }

        // Advance one UTF-8 scalar value.
        prev_big_op = None;
        if let Some(ch) = source[pos..end].chars().next() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

/// Sort spans by `(line, start_col_utf16, byte_start)` and drop any overlapping spans to preserve
/// NSH `EditorDecoration::label` non-overlap invariants.
fn normalize_spans(spans: &mut Vec<MathConcealSpan>) {
    spans.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then_with(|| a.start_col_utf16.cmp(&b.start_col_utf16))
            .then_with(|| a.byte_start.cmp(&b.byte_start))
            .then_with(|| b.byte_end.cmp(&a.byte_end))
    });

    let mut deduped: Vec<MathConcealSpan> = Vec::with_capacity(spans.len());
    for span in spans.drain(..) {
        if let Some(prev) = deduped.last()
            && span.byte_start < prev.byte_end
        {
            continue;
        }
        deduped.push(span);
    }
    *spans = deduped;
}

/// Compute all inline math conceal spans for a Typst document under `cfg`.
///
/// Guarantees:
/// - Skips raw fences (```` ``` ````), inline raw spans (`` ` ``), `//` comments, and nested
///   `/* */` comments.
/// - Safely conceals `#sym.<name>` outside math blocks when `cfg.render_outside_math` is `true`
///   without touching `#{ x + sym.alpha }` or consuming closing delimiters.
/// - Every returned span is strictly single-line, non-empty, non-overlapping, and sorted by
///   `(line, start_col_utf16)`.
#[must_use]
pub fn compute_math_conceals(source: &str, cfg: &MathConcealConfig) -> Vec<MathConcealSpan> {
    if !cfg.enabled || cfg.mode == MathConcealMode::Off || source.is_empty() {
        return Vec::new();
    }

    let line_index = LineIndex::new(source);
    let bytes = source.as_bytes();
    let mut spans = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        // Line comment `// ...`
        if bytes[pos] == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'/' {
            pos = skip_line_comment(bytes, pos);
            continue;
        }

        // Nested block comment `/* ... */`
        if bytes[pos] == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'*' {
            pos = skip_block_comment(bytes, pos);
            continue;
        }

        // Raw block or inline raw span.
        if bytes[pos] == b'`' {
            pos = skip_raw_span(bytes, pos);
            continue;
        }

        // Backslash escape in markup (`\$`, `\#`, `\\`, etc.).
        if bytes[pos] == b'\\' {
            pos = skip_escape(source, pos);
            continue;
        }

        // Math block `$ ... $`.
        if bytes[pos] == b'$' {
            let content_start = pos + 1;
            if let Some(content_end) = find_math_end(source, content_start) {
                process_math_region(
                    source,
                    content_start,
                    content_end,
                    cfg,
                    &line_index,
                    &mut spans,
                );
                pos = content_end + 1;
                continue;
            }
            pos += 1;
            continue;
        }

        // Markup `#sym.<name>` concealing outside math blocks.
        if cfg.render_outside_math && bytes[pos] == b'#' {
            let after_hash = &source[pos + 1..];
            if after_hash.starts_with("sym.") {
                let name_start = pos + 1 + "sym.".len();
                let name_end = scan_dotted_ident(bytes, name_start, bytes.len(), true);
                if name_end > name_start {
                    let sym_name = &source[name_start..name_end];
                    if let Some((glyph, cat)) = resolve_symbol(sym_name, cfg) {
                        if cat == MathSymCategory::Space {
                            if cfg.render_spaces {
                                line_index.push_span(
                                    &mut spans,
                                    pos,
                                    name_end,
                                    glyph.to_owned(),
                                    cat,
                                    MathSpanStyle::SpacePill,
                                );
                            }
                        } else {
                            line_index.push_span(
                                &mut spans,
                                pos,
                                name_end,
                                glyph.to_owned(),
                                cat,
                                MathSpanStyle::Normal,
                            );
                        }
                    }
                    pos = name_end;
                    continue;
                }
            }
            pos += 1;
            continue;
        }

        if let Some(ch) = source[pos..].chars().next() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }

    normalize_spans(&mut spans);
    spans
}

/// Filter out conceal spans on any line within `reveal_offset` lines of an active cursor or
/// selection range `(start_line, end_line)`.
///
/// Reversed ranges (`start > end`) are automatically normalized before testing.
#[must_use]
pub fn filter_conceals_for_active_lines(
    spans: &[MathConcealSpan],
    active_line_ranges: &[(u32, u32)],
    reveal_offset: u32,
) -> Vec<MathConcealSpan> {
    if active_line_ranges.is_empty() {
        return spans.to_vec();
    }

    spans
        .iter()
        .filter(|span| {
            !active_line_ranges.iter().any(|&(a, b)| {
                let (start, end) = if a <= b { (a, b) } else { (b, a) };
                let lo = start.saturating_sub(reveal_offset);
                let hi = end.saturating_add(reveal_offset);
                span.line >= lo && span.line <= hi
            })
        })
        .cloned()
        .collect()
}

/// Parse a Typst color channel value as either an integer (`0..=255`) or percentage (`0%..=100%`).
fn parse_u8_or_percent_channel(raw: &str) -> Option<u8> {
    let t = raw.trim();
    if let Some(pct_str) = t.strip_suffix('%') {
        let pct: f64 = pct_str.trim().parse().ok()?;
        if !(0.0..=100.0).contains(&pct) || !pct.is_finite() {
            return None;
        }
        Some(((pct / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8)
    } else {
        let val: i32 = t.parse().ok()?;
        u8::try_from(val).ok()
    }
}

/// Parse a hex color string (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, with optional leading `#`).
fn parse_hex_rgba(raw: &str) -> Option<(u8, u8, u8, u8)> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    let hex_digit = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 => {
            let r = hex_digit(bytes[0])? * 17;
            let g = hex_digit(bytes[1])? * 17;
            let b = hex_digit(bytes[2])? * 17;
            Some((r, g, b, 255))
        }
        4 => {
            let r = hex_digit(bytes[0])? * 17;
            let g = hex_digit(bytes[1])? * 17;
            let b = hex_digit(bytes[2])? * 17;
            let a = hex_digit(bytes[3])? * 17;
            Some((r, g, b, a))
        }
        6 => {
            let r = (hex_digit(bytes[0])? << 4) | hex_digit(bytes[1])?;
            let g = (hex_digit(bytes[2])? << 4) | hex_digit(bytes[3])?;
            let b = (hex_digit(bytes[4])? << 4) | hex_digit(bytes[5])?;
            Some((r, g, b, 255))
        }
        8 => {
            let r = (hex_digit(bytes[0])? << 4) | hex_digit(bytes[1])?;
            let g = (hex_digit(bytes[2])? << 4) | hex_digit(bytes[3])?;
            let b = (hex_digit(bytes[4])? << 4) | hex_digit(bytes[5])?;
            let a = (hex_digit(bytes[6])? << 4) | hex_digit(bytes[7])?;
            Some((r, g, b, a))
        }
        _ => None,
    }
}

/// Convert a linear sRGB component to an 8-bit gamma-encoded sRGB channel.
fn linear_to_srgb_u8(x: f64) -> u8 {
    let clamped = x.clamp(0.0, 1.0);
    let encoded = if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Parse an angle token (`120deg`, `2.09rad`, `0.5turn`, `200grad`, or bare degrees) to radians.
fn parse_angle_radians(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let rad = if let Some(v) = t.strip_suffix("deg") {
        v.trim().parse::<f64>().ok()?.to_radians()
    } else if let Some(v) = t.strip_suffix("rad") {
        v.trim().parse::<f64>().ok()?
    } else if let Some(v) = t.strip_suffix("turn") {
        v.trim().parse::<f64>().ok()? * std::f64::consts::TAU
    } else if let Some(v) = t.strip_suffix("grad") {
        v.trim().parse::<f64>().ok()? * (std::f64::consts::PI / 200.0)
    } else {
        t.parse::<f64>().ok()?.to_radians()
    };
    rad.is_finite().then_some(rad)
}

/// Parse a unit-interval ratio (`0%..=100%` or `0.0..=1.0`).
fn parse_unit_ratio(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let val = if let Some(p) = t.strip_suffix('%') {
        p.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    (val.is_finite() && (0.0..=1.0).contains(&val)).then_some(val)
}

/// Parse the argument list of `rgb(...)`, `luma(...)`, or `oklch(...)` into `(r, g, b, a)`.
fn parse_typst_color_call(func_name: &str, raw_args: &str) -> Option<(u8, u8, u8, u8)> {
    let args: Vec<&str> = raw_args
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    match func_name {
        "rgb" => match args.as_slice() {
            [hex_lit]
                if hex_lit.len() >= 2 && hex_lit.starts_with('"') && hex_lit.ends_with('"') =>
            {
                parse_hex_rgba(&hex_lit[1..hex_lit.len() - 1])
            }
            [r, g, b] => Some((
                parse_u8_or_percent_channel(r)?,
                parse_u8_or_percent_channel(g)?,
                parse_u8_or_percent_channel(b)?,
                255,
            )),
            [r, g, b, a] => Some((
                parse_u8_or_percent_channel(r)?,
                parse_u8_or_percent_channel(g)?,
                parse_u8_or_percent_channel(b)?,
                parse_u8_or_percent_channel(a)?,
            )),
            _ => None,
        },
        "luma" => match args.as_slice() {
            [v] => {
                let g = parse_u8_or_percent_channel(v)?;
                Some((g, g, g, 255))
            }
            [v, a] => {
                let g = parse_u8_or_percent_channel(v)?;
                let alpha = parse_u8_or_percent_channel(a)?;
                Some((g, g, g, alpha))
            }
            _ => None,
        },
        "oklch" => {
            if args.len() != 3 && args.len() != 4 {
                return None;
            }
            let l = parse_unit_ratio(args[0])?;
            let c = if let Some(pct) = args[1].strip_suffix('%') {
                let p: f64 = pct.trim().parse().ok()?;
                if !p.is_finite() || p < 0.0 {
                    return None;
                }
                (p / 100.0) * 0.4
            } else {
                let v: f64 = args[1].parse().ok()?;
                if !v.is_finite() || v < 0.0 {
                    return None;
                }
                v
            };
            let h_rad = parse_angle_radians(args[2])?;
            let alpha_u8 = if let Some(a_str) = args.get(3) {
                (parse_unit_ratio(a_str)? * 255.0).round().clamp(0.0, 255.0) as u8
            } else {
                255
            };

            let a_lab = c * h_rad.cos();
            let b_lab = c * h_rad.sin();

            let l_ = l + 0.396_337_777_4 * a_lab + 0.215_803_757_3 * b_lab;
            let m_ = l - 0.105_561_345_8 * a_lab - 0.063_854_172_8 * b_lab;
            let s_ = l - 0.089_484_177_5 * a_lab - 1.291_485_548_0 * b_lab;

            let l3 = l_ * l_ * l_;
            let m3 = m_ * m_ * m_;
            let s3 = s_ * s_ * s_;

            let lin_r = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
            let lin_g = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
            let lin_b = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;

            Some((
                linear_to_srgb_u8(lin_r),
                linear_to_srgb_u8(lin_g),
                linear_to_srgb_u8(lin_b),
                alpha_u8,
            ))
        }
        _ => None,
    }
}

/// Extract inline Typst color swatches (`rgb(...)`, `luma(...)`, `oklch(...)`) with parsed RGBA
/// channels and UTF-16 source ranges, skipping comments and raw blocks.
#[must_use]
pub fn extract_typst_color_swatches(source: &str) -> Vec<TypstColorSwatch> {
    if source.is_empty() {
        return Vec::new();
    }

    let line_index = LineIndex::new(source);
    let bytes = source.as_bytes();
    let mut swatches = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'/' {
            pos = skip_line_comment(bytes, pos);
            continue;
        }
        if bytes[pos] == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'*' {
            pos = skip_block_comment(bytes, pos);
            continue;
        }
        if bytes[pos] == b'`' {
            pos = skip_raw_span(bytes, pos);
            continue;
        }
        if bytes[pos] == b'"' {
            pos = find_string_end(source, pos, bytes.len()).unwrap_or(bytes.len());
            continue;
        }

        if bytes[pos].is_ascii_alphabetic() {
            let prev_is_ident = pos > 0
                && (bytes[pos - 1].is_ascii_alphanumeric()
                    || matches!(bytes[pos - 1], b'_' | b'-'));
            let ident_start = pos;
            while pos < bytes.len()
                && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'_' | b'-'))
            {
                pos += 1;
            }
            let ident = &source[ident_start..pos];
            if !prev_is_ident
                && matches!(ident, "rgb" | "luma" | "oklch")
                && pos < bytes.len()
                && bytes[pos] == b'('
                && let Some(close) = find_single_line_paren_close(source, pos, bytes.len())
                && let Some((r, g, b, a)) = parse_typst_color_call(ident, &source[pos + 1..close])
            {
                let byte_start = ident_start;
                let byte_end = close + 1;
                let (line_start, start_col_utf16) = line_index.line_and_utf16_col(byte_start);
                let (line_end, end_col_utf16) = line_index.line_and_utf16_col(byte_end);
                if line_start == line_end && start_col_utf16 < end_col_utf16 {
                    swatches.push(TypstColorSwatch {
                        line: line_start,
                        start_col_utf16,
                        end_col_utf16,
                        byte_start,
                        byte_end,
                        r,
                        g,
                        b,
                        a,
                    });
                }
                pos = byte_end;
                continue;
            }
            continue;
        }

        if let Some(ch) = source[pos..].chars().next() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }

    swatches
}

/// Formats an updated `(r, g, b)` color preserving the original Typst literal's syntax style
/// (`rgb("#rrggbb")`, `rgb(r, g, b)`, `luma(pct%)`, or `oklch(l%, c, hdeg)`).
#[must_use]
pub fn format_typst_color_literal(original_literal: &str, r: u8, g: u8, b: u8) -> String {
    let trimmed = original_literal.trim();
    if trimmed.starts_with("luma(") {
        let luma = (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 2.55;
        if trimmed.contains('%') {
            return format!("luma({:.0}%)", luma.clamp(0.0, 100.0));
        }
        let byte = (luma * 2.55).round().clamp(0.0, 255.0) as u8;
        return format!("luma({byte})");
    }
    if trimmed.starts_with("oklch(") {
        let (l, c, h) = srgb_to_oklch(r, g, b);
        return format!("oklch({:.1}%, {:.3}, {:.0}deg)", l * 100.0, c, h);
    }
    if trimmed.starts_with("rgb(") && !trimmed.contains('"') && !trimmed.contains('\'') {
        if trimmed.contains('%') {
            return format!(
                "rgb({:.0}%, {:.0}%, {:.0}%)",
                f32::from(r) / 2.55,
                f32::from(g) / 2.55,
                f32::from(b) / 2.55
            );
        }
        return format!("rgb({r}, {g}, {b})");
    }
    format!("rgb(\"#{r:02x}{g:02x}{b:02x}\")")
}

fn srgb_to_oklch(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    fn to_linear(u: u8) -> f32 {
        let c = f32::from(u) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let lr = to_linear(r);
    let lg = to_linear(g);
    let lb = to_linear(b);

    let l_ = (0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb).cbrt();
    let m_ = (0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb).cbrt();
    let s_ = (0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb).cbrt();

    let l = (0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_).clamp(0.0, 1.0);
    let a = 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_;
    let bk = 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_;

    let c = (a * a + bk * bk).sqrt().max(0.0);
    let mut h = bk.atan2(a).to_degrees();
    if h < 0.0 {
        h += 360.0;
    }
    (l, c, if c < 1e-4 { 0.0 } else { h })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_symbol_table_is_strictly_sorted_and_comprehensive() {
        assert!(
            math_symbol_count() >= 500,
            "expected at least 500 Typst symbols, got {}",
            math_symbol_count()
        );
        for window in TYPST_MATH_SYMBOLS.windows(2) {
            assert!(
                window[0].0 < window[1].0,
                "symbol table out of order or duplicate: {:?} >= {:?}",
                window[0].0,
                window[1].0
            );
        }
    }

    #[test]
    fn lookup_covers_all_core_categories() {
        // Greek & variants + Hebrew + special letters
        assert_eq!(
            lookup_math_symbol("alpha"),
            Some(("α", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("omega"),
            Some(("ω", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("Gamma"),
            Some(("Γ", MathSymCategory::BigLetter))
        );
        assert_eq!(
            lookup_math_symbol("Omega"),
            Some(("Ω", MathSymCategory::BigLetter))
        );
        assert_eq!(
            lookup_math_symbol("epsilon.alt"),
            Some(("ϵ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("phi.alt"),
            Some(("ϕ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("sigma.alt"),
            Some(("ς", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("theta.alt"),
            Some(("ϑ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("kappa.alt"),
            Some(("ϰ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("pi.alt"),
            Some(("ϖ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("rho.alt"),
            Some(("ϱ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("aleph"),
            Some(("א", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("alef"),
            Some(("א", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("beth"),
            Some(("ב", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("gimel"),
            Some(("ג", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("daleth"),
            Some(("ד", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("ell"),
            Some(("ℓ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("planck"),
            Some(("ℎ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("planck.reduce"),
            Some(("ℏ", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("angstrom"),
            Some(("Å", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("dotless.i"),
            Some(("ı", MathSymCategory::Letter))
        );
        assert_eq!(
            lookup_math_symbol("dotless.j"),
            Some(("ȷ", MathSymCategory::Letter))
        );

        // Double-struck sets AA..ZZ
        for letter in b'A'..=b'Z' {
            let name = format!("{}{}", letter as char, letter as char);
            let found = lookup_math_symbol(&name);
            assert!(found.is_some(), "missing double-struck set {name}");
            assert_eq!(found.unwrap().1, MathSymCategory::Set);
        }
        assert_eq!(lookup_math_symbol("RR"), Some(("ℝ", MathSymCategory::Set)));
        assert_eq!(lookup_math_symbol("CC"), Some(("ℂ", MathSymCategory::Set)));
        assert_eq!(
            lookup_math_symbol("emptyset"),
            Some(("∅", MathSymCategory::Set))
        );
        assert_eq!(
            lookup_math_symbol("in.not"),
            Some(("∉", MathSymCategory::Set))
        );

        // Arrows, comparisons, operators, big operators, spaces, delimiters
        assert_eq!(
            lookup_math_symbol("arrow.r.double"),
            Some(("⇒", MathSymCategory::Operator))
        );
        assert_eq!(
            lookup_math_symbol("harpoons.rtlb"),
            Some(("⇌", MathSymCategory::Operator))
        );
        assert_eq!(
            lookup_math_symbol("lt.eq.slant"),
            Some(("⩽", MathSymCategory::Comparison))
        );
        assert_eq!(
            lookup_math_symbol("plus.minus"),
            Some(("±", MathSymCategory::Operator))
        );
        assert_eq!(
            lookup_math_symbol("dif"),
            Some(("d", MathSymCategory::Keyword))
        );
        assert_eq!(
            lookup_math_symbol("qed"),
            Some(("∎", MathSymCategory::Keyword))
        );
        assert_eq!(
            lookup_math_symbol("Re"),
            Some(("ℜ", MathSymCategory::Keyword))
        );
        assert_eq!(
            lookup_math_symbol("Im"),
            Some(("ℑ", MathSymCategory::Keyword))
        );
        assert_eq!(
            lookup_math_symbol("integral.cont"),
            Some(("∮", MathSymCategory::BigLetter))
        );
        assert_eq!(
            lookup_math_symbol("space.quad"),
            Some(("\u{2001}", MathSymCategory::Space))
        );
        assert_eq!(
            lookup_math_symbol("bracket.l.double"),
            Some(("⟦", MathSymCategory::Default))
        );
        assert_eq!(lookup_math_symbol("nonexistent.sym"), None);
    }

    #[test]
    fn unicode_math_alphabet_helpers_cover_all_exceptions() {
        let upper = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let lower = "abcdefghijklmnopqrstuvwxyz";
        let digits = "0123456789";

        let cal_u = to_calligraphic(upper);
        let cal_l = to_calligraphic(lower);
        assert_eq!(cal_u.chars().count(), 26);
        assert_eq!(cal_l.chars().count(), 26);
        assert_eq!(to_calligraphic("BEFGHILMR"), "ℬℰℱ𝒢ℋℐℒℳℛ");
        assert_eq!(to_calligraphic("ego"), "ℯℊℴ");

        let frak_u = to_fraktur(upper);
        let frak_l = to_fraktur(lower);
        assert_eq!(frak_u.chars().count(), 26);
        assert_eq!(frak_l.chars().count(), 26);
        assert_eq!(to_fraktur("CHIRZ"), "ℭℌℑℜℨ");

        let bb_all = to_blackboard_bold(&format!("{upper}{lower}{digits}"));
        assert_eq!(bb_all.chars().count(), 62);
        assert_eq!(to_blackboard_bold("CHNPQRZ"), "ℂℍℕℙℚℝℤ");
        assert_eq!(to_blackboard_bold("0123456789"), "𝟘𝟙𝟚𝟛𝟜𝟝𝟞𝟟𝟠𝟡");

        assert_eq!(to_unicode_superscript("2"), Some("²".to_owned()));
        assert_eq!(to_unicode_superscript("-α"), Some("⁻ᵅ".to_owned()));
        assert_eq!(to_unicode_superscript("n+1"), Some("ⁿ⁺¹".to_owned()));
        assert_eq!(to_unicode_superscript(""), None);
        assert_eq!(to_unicode_superscript("q"), None);

        assert_eq!(to_unicode_subscript("i"), Some("ᵢ".to_owned()));
        assert_eq!(to_unicode_subscript("n+1"), Some("ₙ₊₁".to_owned()));
        assert_eq!(to_unicode_subscript(""), None);
        assert_eq!(to_unicode_subscript("α"), None);
    }

    #[test]
    fn skips_comments_raw_blocks_and_math_strings() {
        let src = r#"
// $alpha + beta$
/* outer /* nested $gamma$ */ still comment $delta$ */
```typ
$epsilon + zeta$
#sym.omega
```
`$eta$` and ``$theta$`` and \$iota\$
$ "alpha -> beta" + alpha -> beta $
"#;
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        let replacements: Vec<&str> = spans.iter().map(|s| s.replacement.as_str()).collect();
        // `theta` IS concealed because `` is an empty raw literal in Typst!
        assert_eq!(replacements, vec!["θ", "α", "→", "β"]);
    }

    #[test]
    fn markup_sym_vs_code_block_never_eats_closing_brace() {
        let src = "See #sym.alpha, #sym.arrow.r.double. Also #{ x + sym.alpha } and #symbol.beta and [#sym.pi].";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        let pairs: Vec<(&str, &str)> = spans
            .iter()
            .map(|s| (&src[s.byte_start..s.byte_end], s.replacement.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("#sym.alpha", "α"),
                ("#sym.arrow.r.double", "⇒"),
                ("#sym.pi", "π"),
            ]
        );
        // Verify none of the spans touched `}` or trailing `.`
        for span in &spans {
            let slice = &src[span.byte_start..span.byte_end];
            assert!(!slice.contains('}'));
            assert!(!slice.ends_with('.'));
        }

        // Disabled render_outside_math suppresses markup #sym.*
        let cfg = MathConcealConfig {
            render_outside_math: false,
            ..Default::default()
        };
        assert!(compute_math_conceals(src, &cfg).is_empty());
    }

    #[test]
    fn utf16_columns_are_accurate_with_bmp_and_astral_chars() {
        // '😀' is 4 UTF-8 bytes and 2 UTF-16 code units; 'é' is 2 UTF-8 bytes and 1 UTF-16 unit.
        let src = "😀é $alpha + beta$";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        assert_eq!(spans.len(), 2);
        // "😀" (2) + "é" (1) + " " (1) + "$" (1) = col 5
        assert_eq!(spans[0].line, 0);
        assert_eq!(spans[0].start_col_utf16, 5);
        assert_eq!(spans[0].end_col_utf16, 10);
        assert_eq!(spans[0].replacement, "α");
        // "alpha" ends at 10; " + " is 3 => beta at 13..17
        assert_eq!(spans[1].start_col_utf16, 13);
        assert_eq!(spans[1].end_col_utf16, 17);
        assert_eq!(spans[1].replacement, "β");
    }

    #[test]
    fn shorthands_linebreaks_spaces_and_string_quotes_in_basic_mode() {
        let src = r#"$ a => b -> c <- d <-> e <=> f |-> g --> h <-- i != j <= k >= l ~= m === n := o [| p |] ... \ space.quad "text" $"#;
        let cfg = MathConcealConfig {
            mode: MathConcealMode::Basic,
            render_spaces: true,
            hide_string_quotes: true,
            ..Default::default()
        };
        let spans = compute_math_conceals(src, &cfg);
        let replacements: Vec<(&str, MathSpanStyle)> = spans
            .iter()
            .map(|s| (s.replacement.as_str(), s.style))
            .collect();
        assert_eq!(
            replacements,
            vec![
                ("⇒", MathSpanStyle::Normal),
                ("→", MathSpanStyle::Normal),
                ("←", MathSpanStyle::Normal),
                ("↔", MathSpanStyle::Normal),
                ("⇔", MathSpanStyle::Normal),
                ("↦", MathSpanStyle::Normal),
                ("⟶", MathSpanStyle::Normal),
                ("⟵", MathSpanStyle::Normal),
                ("≠", MathSpanStyle::Normal),
                ("≤", MathSpanStyle::Normal),
                ("≥", MathSpanStyle::Normal),
                ("≃", MathSpanStyle::Normal),
                ("≡", MathSpanStyle::Normal),
                ("≔", MathSpanStyle::Normal),
                ("⟦", MathSpanStyle::Normal),
                ("⟧", MathSpanStyle::Normal),
                ("…", MathSpanStyle::Normal),
                ("⮰", MathSpanStyle::Normal),
                ("\u{2001}", MathSpanStyle::SpacePill),
                ("", MathSpanStyle::Hidden),
                ("", MathSpanStyle::Hidden),
            ]
        );
    }

    #[test]
    fn medium_mode_alphabets_and_scripts() {
        let src = "$ cal(L) + frak(g) + bb(R) + x^2 + x_i + e^(-alpha) + a^(n+1) + y_(alpha) $";
        let cfg = MathConcealConfig {
            mode: MathConcealMode::Medium,
            ..Default::default()
        };
        let spans = compute_math_conceals(src, &cfg);
        let summary: Vec<(&str, &str, MathSpanStyle, MathScriptLevel)> = spans
            .iter()
            .map(|s| {
                (
                    &src[s.byte_start..s.byte_end],
                    s.replacement.as_str(),
                    s.style,
                    s.script.level,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "cal(L)",
                    "ℒ",
                    MathSpanStyle::Normal,
                    MathScriptLevel::Baseline
                ),
                (
                    "frak(g)",
                    "𝔤",
                    MathSpanStyle::Normal,
                    MathScriptLevel::Baseline
                ),
                (
                    "bb(R)",
                    "ℝ",
                    MathSpanStyle::Normal,
                    MathScriptLevel::Baseline
                ),
                ("^2", "2", MathSpanStyle::Superscript, MathScriptLevel::Sup1),
                ("_i", "i", MathSpanStyle::Subscript, MathScriptLevel::Sub1),
                (
                    "^(-alpha)",
                    "−α",
                    MathSpanStyle::Superscript,
                    MathScriptLevel::Sup1
                ),
                (
                    "^(n+1)",
                    "n+1",
                    MathSpanStyle::Superscript,
                    MathScriptLevel::Sup1
                ),
                (
                    "_(alpha)",
                    "α",
                    MathSpanStyle::Subscript,
                    MathScriptLevel::Sub1
                ),
            ]
        );
    }

    #[test]
    fn gaussian_integral_stacks_limits_and_preserves_nested_exponents() {
        let src = "$ integral_0^infinity e^(-x^2) dif x = sqrt(pi) / 2 $";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        let summary: Vec<(&str, &str, MathSpanStyle, MathScriptLevel, MathLimitBase)> = spans
            .iter()
            .map(|s| {
                (
                    &src[s.byte_start..s.byte_end],
                    s.replacement.as_str(),
                    s.style,
                    s.script.level,
                    s.script.base,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "integral",
                    "∫",
                    MathSpanStyle::BigOperator,
                    MathScriptLevel::Baseline,
                    MathLimitBase::Normal
                ),
                (
                    "_0",
                    "0",
                    MathSpanStyle::Subscript,
                    MathScriptLevel::Sub1,
                    MathLimitBase::SlantedIntegral
                ),
                (
                    "^infinity",
                    "∞",
                    MathSpanStyle::Superscript,
                    MathScriptLevel::Sup1,
                    MathLimitBase::SlantedIntegral
                ),
                (
                    "^(",
                    "",
                    MathSpanStyle::Hidden,
                    MathScriptLevel::Baseline,
                    MathLimitBase::Normal
                ),
                (
                    "-x",
                    "−x",
                    MathSpanStyle::Superscript,
                    MathScriptLevel::Sup1,
                    MathLimitBase::Normal
                ),
                (
                    "^2",
                    "2",
                    MathSpanStyle::Superscript,
                    MathScriptLevel::SupSup,
                    MathLimitBase::Normal
                ),
                (
                    ")",
                    "",
                    MathSpanStyle::Hidden,
                    MathScriptLevel::Baseline,
                    MathLimitBase::Normal
                ),
                (
                    "dif",
                    "d",
                    MathSpanStyle::Differential,
                    MathScriptLevel::Baseline,
                    MathLimitBase::Normal
                ),
                (
                    "sqrt(pi)",
                    "√π",
                    MathSpanStyle::Normal,
                    MathScriptLevel::Baseline,
                    MathLimitBase::Normal
                ),
            ]
        );

        // `^infinity` is paired with `_0` for vertical limit stacking right beside `∫`.
        assert!(!spans[1].script.paired_stack_start);
        assert!(spans[2].script.paired_stack_start);
        assert!(spans[2].script.paired_stack_end);
        assert!(spans[2].script.peer_width_milli_em > 0);
        assert!(spans[2].script.own_width_milli_em > spans[2].script.peer_width_milli_em);
    }

    #[test]
    fn nested_scripts_and_paired_big_operators_all_preserve_hierarchy() {
        let src =
            "$ exp^(x^2) + integral^infinity_(-infinity) + sum_(i=1)^n x_(i_k)^2 + sqrt(1 - x^2) $";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());

        // `exp^(x^2)` produces Sup1 `"x"` followed by SupSup `"2"`.
        assert!(spans.iter().any(|s| {
            s.replacement == "x"
                && s.style == MathSpanStyle::Superscript
                && s.script.level == MathScriptLevel::Sup1
        }));
        assert!(spans.iter().any(|s| {
            s.replacement == "2"
                && s.style == MathSpanStyle::Superscript
                && s.script.level == MathScriptLevel::SupSup
        }));
        // Reverse-order integral limits `integral^infinity_(-infinity)` pair cleanly too.
        assert!(spans.iter().any(|s| {
            s.replacement == "−∞"
                && s.style == MathSpanStyle::Subscript
                && s.script.base == MathLimitBase::SlantedIntegral
                && s.script.paired_stack_start
        }));
        // `sum_(i=1)^n` marks `^n` as UprightBigOp paired over wider `i=1`.
        assert!(spans.iter().any(|s| {
            s.replacement == "n"
                && s.style == MathSpanStyle::Superscript
                && s.script.base == MathLimitBase::UprightBigOp
                && s.script.paired_stack_start
                && s.script.peer_width_milli_em > s.script.own_width_milli_em
        }));
        // `x_(i_k)^2` emits nested SubSub `"k"` and pairs `^2` over `i_k`.
        assert!(spans.iter().any(|s| {
            s.replacement == "k"
                && s.style == MathSpanStyle::Subscript
                && s.script.level == MathScriptLevel::SubSub
        }));
        // Single-line, sorted, non-overlapping invariants hold across every complex formula.
        for w in spans.windows(2) {
            assert!(w[0].byte_end <= w[1].byte_start, "overlapping: {w:?}");
        }
    }

    #[test]
    fn complex_mode_accents_abs_norm_sqrt() {
        let src = "$ hat(x) + tilde(y) + dot(z) + dot.double(q) + diaer(u) + dot.triple(r) + arrow(v) + overline(w) + abs(x) + norm(v) + sqrt(x) + hat(alpha) $";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        let pairs: Vec<(&str, String)> = spans
            .iter()
            .map(|s| (&src[s.byte_start..s.byte_end], s.replacement.clone()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("hat(x)", "x\u{0302}".to_owned()),
                ("tilde(y)", "y\u{0303}".to_owned()),
                ("dot(z)", "z\u{0307}".to_owned()),
                ("dot.double(q)", "q\u{0308}".to_owned()),
                ("diaer(u)", "u\u{0308}".to_owned()),
                ("dot.triple(r)", "r\u{20DB}".to_owned()),
                ("arrow(v)", "v\u{20D7}".to_owned()),
                ("overline(w)", "w\u{0305}".to_owned()),
                ("abs(x)", "|x|".to_owned()),
                ("norm(v)", "‖v‖".to_owned()),
                ("sqrt(x)", "√x".to_owned()),
                ("hat(alpha)", "α\u{0302}".to_owned()),
            ]
        );
    }

    #[test]
    fn custom_symbols_override_builtin_and_blacklist_suppresses() {
        let cfg = MathConcealConfig {
            blacklist: vec!["beta".to_owned(), "->".to_owned()],
            custom_symbols: vec![
                CustomMathSymbol {
                    name: "alpha".to_owned(),
                    symbol: "𝔸".to_owned(),
                    category: MathSymCategory::Set,
                },
                CustomMathSymbol {
                    name: "myop".to_owned(),
                    symbol: "❖".to_owned(),
                    category: MathSymCategory::Operator,
                },
            ],
            ..Default::default()
        };
        let src = "$ alpha + beta -> myop $";
        let spans = compute_math_conceals(src, &cfg);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].replacement, "𝔸");
        assert_eq!(spans[0].category, MathSymCategory::Set);
        assert_eq!(spans[1].replacement, "❖");
        assert_eq!(spans[1].category, MathSymCategory::Operator);
    }

    #[test]
    fn cursor_line_reveal_filter_honors_offset_and_ranges() {
        let src = "$alpha$\n$beta$\n$gamma$\n$delta$\n$epsilon$";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        assert_eq!(spans.len(), 5);

        // Cursor on line 2 with reveal_offset = 1 reveals lines 1, 2, 3.
        let filtered = filter_conceals_for_active_lines(&spans, &[(2, 2)], 1);
        let remaining_lines: Vec<u32> = filtered.iter().map(|s| s.line).collect();
        assert_eq!(remaining_lines, vec![0, 4]);

        // Reversed selection range (4, 3) with offset 0 reveals lines 3 and 4.
        let filtered_rev = filter_conceals_for_active_lines(&spans, &[(4, 3)], 0);
        let remaining_rev: Vec<u32> = filtered_rev.iter().map(|s| s.line).collect();
        assert_eq!(remaining_rev, vec![0, 1, 2]);
    }

    #[test]
    fn hides_unnecessary_fraction_delimiters_when_enabled() {
        let src = "$ (a + b) / (c + d) $";
        let cfg_off = MathConcealConfig::default();
        assert!(compute_math_conceals(src, &cfg_off).is_empty());

        let cfg_on = MathConcealConfig {
            hide_unnecessary_delimiters: true,
            ..Default::default()
        };
        let spans = compute_math_conceals(src, &cfg_on);
        assert_eq!(spans.len(), 4);
        assert!(
            spans
                .iter()
                .all(|s| s.style == MathSpanStyle::Hidden && s.replacement.is_empty())
        );
    }

    #[test]
    fn extracts_rgb_luma_and_oklch_color_swatches() {
        let src = r##"
// rgb("#ff0000") ignored in comment
#let a = rgb("#1a2b3c")
#let b = rgb(255, 128, 0, 50%)
#let c = luma(200)
#let d = oklch(100%, 0, 0deg)
#let e = oklch(62.796%, 0.25768, 29.234deg)
`rgb("#00ff00")`
"##;
        let swatches = extract_typst_color_swatches(src);
        assert_eq!(swatches.len(), 5);

        assert_eq!(
            (swatches[0].r, swatches[0].g, swatches[0].b, swatches[0].a),
            (0x1a, 0x2b, 0x3c, 255)
        );
        assert_eq!(swatches[0].line, 2);
        assert_eq!(
            &src[swatches[0].byte_start..swatches[0].byte_end],
            r##"rgb("#1a2b3c")"##
        );

        assert_eq!(
            (swatches[1].r, swatches[1].g, swatches[1].b, swatches[1].a),
            (255, 128, 0, 128)
        );
        assert_eq!(
            (swatches[2].r, swatches[2].g, swatches[2].b, swatches[2].a),
            (200, 200, 200, 255)
        );
        assert_eq!(
            (swatches[3].r, swatches[3].g, swatches[3].b, swatches[3].a),
            (255, 255, 255, 255)
        );
        // OKLCH pure sRGB red within ±1 rounding tolerance.
        assert!(swatches[4].r >= 254);
        assert!(swatches[4].g <= 1);
        assert!(swatches[4].b <= 1);
        assert_eq!(swatches[4].a, 255);
    }

    #[test]
    fn enforces_single_line_non_overlapping_sorted_invariants() {
        let src = "$\n  cal(\n    A\n  ) + sum_(i=1)^n alpha_i <= beta\n$";
        let spans = compute_math_conceals(src, &MathConcealConfig::default());
        for span in &spans {
            let slice = &src[span.byte_start..span.byte_end];
            assert!(!slice.contains('\n'), "span crossed newline: {slice:?}");
            assert!(span.byte_start < span.byte_end);
            assert!(span.start_col_utf16 < span.end_col_utf16);
        }
        for w in spans.windows(2) {
            assert!(w[0].byte_end <= w[1].byte_start, "overlapping spans: {w:?}");
            assert!(
                (w[0].line, w[0].start_col_utf16) <= (w[1].line, w[1].start_col_utf16),
                "unsorted spans: {w:?}"
            );
        }
    }
}
