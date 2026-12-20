//! Context-aware Typst snippet catalog, lexical cursor classifier, trigger extractor,
//! and workspace `.code-snippets` JSONC loader.
//!
//! Provides a comprehensive built-in catalog of Typst 0.12+ math, Greek, formatting, and
//! academic document-structure snippets (using canonical names such as `epsilon.alt`,
//! `phi.alt`, `sigma.alt`, `theta.alt`, `and`, `table.header`, and labeled figures).
//!
//! All `@`-prefixed Greek and math-operator triggers are scoped strictly to
//! [`SnippetScope::Math`] so cross-references such as `@sec:intro` in markup mode are never
//! hijacked.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lexical context at a UTF-8 cursor byte offset inside a Typst document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TypstCursorContext {
    /// Standard prose / content markup mode.
    Markup,
    /// Inline mathematics (`$x + y$`).
    MathInline,
    /// Display / block mathematics (`$ x + y $` or multi-line `$\n...\n$`).
    MathDisplay,
    /// Typst scripting / code mode (`#set ...`, `#let ...`, `#{ ... }`, `#fn(...)`).
    Code,
    /// Inline raw span (`` `...` ``) or fenced raw code block (```` ```...``` ````).
    Raw,
    /// Line comment (`// ...`) or nested block comment (`/* ... */`).
    Comment,
    /// Quoted string literal (`"..."`) inside code or math mode.
    String,
}

impl TypstCursorContext {
    /// Returns `true` when the cursor is inside inline or display math mode.
    #[must_use]
    pub const fn is_math(self) -> bool {
        matches!(self, Self::MathInline | Self::MathDisplay)
    }

    /// Returns `true` when the cursor is in prose / content markup mode.
    #[must_use]
    pub const fn is_prose_or_markup(self) -> bool {
        matches!(self, Self::Markup)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexFrame {
    Markup,
    MarkupBracket,
    MathInline,
    MathDisplay,
    CodeStmt,
    CodeIdent,
    CodeParen,
    CodeBrace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransientLexState {
    None,
    LineComment,
    BlockComment(usize),
    Raw(usize),
    String,
}

/// Classifies the Typst lexical context at `cursor_byte` using a single-pass O(n) scan.
///
/// Tracks fenced ```` ``` ```` raw blocks, inline `` `...` `` raw spans, `//` line comments,
/// nested `/* ... */` block comments, `"..."` strings with `\"` escapes inside code and math,
/// `#...` code expressions/blocks, and unescaped `$` math delimiters (distinguishing `$x$`
/// inline math from `$ x $` / `$\n...\n$` display math).
#[must_use]
pub fn detect_typst_context(source: &str, cursor_byte: usize) -> TypstCursorContext {
    let mut limit = cursor_byte.min(source.len());
    while limit > 0 && !source.is_char_boundary(limit) {
        limit -= 1;
    }

    let bytes = source.as_bytes();
    let mut stack = vec![LexFrame::Markup];
    let mut transient = TransientLexState::None;
    let mut i = 0usize;

    while i < limit {
        let b = bytes[i];

        match transient {
            TransientLexState::LineComment => {
                if b == b'\n' {
                    transient = TransientLexState::None;
                }
                i += 1;
                continue;
            }
            TransientLexState::BlockComment(depth) => {
                if b == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
                    transient = TransientLexState::BlockComment(depth.saturating_add(1));
                    i += 2;
                } else if b == b'*' && i + 1 < limit && bytes[i + 1] == b'/' {
                    if depth <= 1 {
                        transient = TransientLexState::None;
                    } else {
                        transient = TransientLexState::BlockComment(depth - 1);
                    }
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            TransientLexState::Raw(fence_len) => {
                if b == b'`' {
                    if fence_len == 1 {
                        transient = TransientLexState::None;
                        i += 1;
                    } else {
                        let run = count_backticks(bytes, i, limit);
                        if run >= fence_len {
                            transient = TransientLexState::None;
                            i += fence_len;
                        } else {
                            i += run;
                        }
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            TransientLexState::String => {
                if b == b'\\' {
                    i = (i + 2).min(limit);
                } else if b == b'"' {
                    transient = TransientLexState::None;
                    i += 1;
                } else {
                    i += 1;
                }
                continue;
            }
            TransientLexState::None => {}
        }

        // Comments apply in markup, math, and code.
        if b == b'/' && i + 1 < limit {
            if bytes[i + 1] == b'/' {
                transient = TransientLexState::LineComment;
                i += 2;
                continue;
            }
            if bytes[i + 1] == b'*' {
                transient = TransientLexState::BlockComment(1);
                i += 2;
                continue;
            }
        }

        // Raw spans and fenced raw blocks apply in markup, math, and code.
        if b == b'`' {
            let run = count_backticks(bytes, i, limit);
            match run {
                1 => {
                    transient = TransientLexState::Raw(1);
                    i += 1;
                }
                2 => {
                    // Empty inline raw literal `` in Typst.
                    i += 2;
                }
                n => {
                    transient = TransientLexState::Raw(n);
                    i += n;
                }
            }
            continue;
        }

        let top = *stack.last().unwrap_or(&LexFrame::Markup);
        match top {
            LexFrame::Markup | LexFrame::MarkupBracket => match b {
                b'\\' => {
                    i = (i + 2).min(limit);
                }
                b']' if top == LexFrame::MarkupBracket => {
                    stack.pop();
                    i += 1;
                }
                b'$' => {
                    stack.push(classify_math_open(bytes, i));
                    i += 1;
                }
                b'#' => {
                    i += 1;
                    if i >= limit {
                        stack.push(LexFrame::CodeIdent);
                        break;
                    }
                    match bytes[i] {
                        b'{' => {
                            stack.push(LexFrame::CodeBrace);
                            i += 1;
                        }
                        b'(' => {
                            stack.push(LexFrame::CodeParen);
                            i += 1;
                        }
                        b'[' => {
                            stack.push(LexFrame::MarkupBracket);
                            i += 1;
                        }
                        next if is_typst_ident_start(next) => {
                            let start = i;
                            i = scan_typst_ident(bytes, i, limit);
                            if is_code_statement_keyword(&source[start..i]) {
                                stack.push(LexFrame::CodeStmt);
                            } else {
                                stack.push(LexFrame::CodeIdent);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {
                    i += 1;
                }
            },
            LexFrame::MathInline | LexFrame::MathDisplay => match b {
                b'\\' => {
                    i = (i + 2).min(limit);
                }
                b'$' => {
                    stack.pop();
                    i += 1;
                }
                b'"' => {
                    transient = TransientLexState::String;
                    i += 1;
                }
                b'#' => {
                    i += 1;
                    if i < limit {
                        match bytes[i] {
                            b'{' => {
                                stack.push(LexFrame::CodeBrace);
                                i += 1;
                            }
                            b'(' => {
                                stack.push(LexFrame::CodeParen);
                                i += 1;
                            }
                            b'[' => {
                                stack.push(LexFrame::MarkupBracket);
                                i += 1;
                            }
                            next if is_typst_ident_start(next) => {
                                i = scan_typst_ident(bytes, i, limit);
                                stack.push(LexFrame::CodeIdent);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {
                    i += 1;
                }
            },
            LexFrame::CodeIdent => match b {
                b'(' => {
                    stack.push(LexFrame::CodeParen);
                    i += 1;
                }
                b'[' => {
                    stack.push(LexFrame::MarkupBracket);
                    i += 1;
                }
                b'.' if i + 1 < limit && is_typst_ident_start(bytes[i + 1]) => {
                    i = scan_typst_ident(bytes, i + 1, limit);
                }
                b';' => {
                    stack.pop();
                    i += 1;
                }
                _ => {
                    // End of `#ident` chain; re-process this byte in the enclosing frame.
                    stack.pop();
                }
            },
            LexFrame::CodeStmt | LexFrame::CodeParen | LexFrame::CodeBrace => match b {
                b'"' => {
                    transient = TransientLexState::String;
                    i += 1;
                }
                b'(' => {
                    stack.push(LexFrame::CodeParen);
                    i += 1;
                }
                b'{' => {
                    stack.push(LexFrame::CodeBrace);
                    i += 1;
                }
                b'[' => {
                    stack.push(LexFrame::MarkupBracket);
                    i += 1;
                }
                b'$' => {
                    stack.push(classify_math_open(bytes, i));
                    i += 1;
                }
                b')' if top == LexFrame::CodeParen => {
                    stack.pop();
                    i += 1;
                }
                b'}' if top == LexFrame::CodeBrace => {
                    stack.pop();
                    i += 1;
                }
                b'\n' | b';' if top == LexFrame::CodeStmt => {
                    stack.pop();
                    i += 1;
                }
                _ => {
                    i += 1;
                }
            },
        }
    }

    match transient {
        TransientLexState::LineComment | TransientLexState::BlockComment(_) => {
            return TypstCursorContext::Comment;
        }
        TransientLexState::Raw(_) => return TypstCursorContext::Raw,
        TransientLexState::String => return TypstCursorContext::String,
        TransientLexState::None => {}
    }

    match *stack.last().unwrap_or(&LexFrame::Markup) {
        LexFrame::Markup | LexFrame::MarkupBracket => TypstCursorContext::Markup,
        LexFrame::MathInline => TypstCursorContext::MathInline,
        LexFrame::MathDisplay => TypstCursorContext::MathDisplay,
        LexFrame::CodeStmt | LexFrame::CodeIdent | LexFrame::CodeParen | LexFrame::CodeBrace => {
            TypstCursorContext::Code
        }
    }
}

fn count_backticks(bytes: &[u8], start: usize, limit: usize) -> usize {
    let mut n = 0usize;
    while start + n < limit && bytes[start + n] == b'`' {
        n += 1;
    }
    n
}

fn classify_math_open(all_bytes: &[u8], dollar_pos: usize) -> LexFrame {
    match all_bytes.get(dollar_pos + 1).copied() {
        Some(b' ' | b'\t' | b'\n' | b'\r') => LexFrame::MathDisplay,
        _ => LexFrame::MathInline,
    }
}

const fn is_typst_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn is_typst_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn scan_typst_ident(bytes: &[u8], mut i: usize, limit: usize) -> usize {
    while i < limit && is_typst_ident_continue(bytes[i]) {
        i += 1;
    }
    i
}

fn is_code_statement_keyword(word: &str) -> bool {
    matches!(
        word,
        "let" | "set" | "show" | "import" | "include" | "if" | "for" | "while" | "context"
    )
}

/// Lexical scope where a Typst snippet is allowed to expand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SnippetScope {
    /// Expands only in prose / markup mode.
    Markup,
    /// Expands only inside inline or display math mode.
    Math,
    /// Expands in markup, math, or code mode (never inside raw, comments, or strings).
    Any,
}

impl SnippetScope {
    /// Returns `true` when this scope permits expansion in `ctx`.
    #[must_use]
    pub const fn matches(self, ctx: TypstCursorContext) -> bool {
        match self {
            Self::Markup => ctx.is_prose_or_markup(),
            Self::Math => ctx.is_math(),
            Self::Any => matches!(
                ctx,
                TypstCursorContext::Markup
                    | TypstCursorContext::MathInline
                    | TypstCursorContext::MathDisplay
                    | TypstCursorContext::Code
            ),
        }
    }
}

/// Static built-in Typst snippet specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypstSnippetSpec {
    /// Stable unique identifier for this snippet.
    pub id: &'static str,
    /// Exact trigger strings (primary trigger first).
    pub triggers: &'static [&'static str],
    /// Standard snippet template body with tabstops (`$1`, `${1:default}`, `$0`).
    pub body: &'static str,
    /// Lexical context where this snippet is eligible to expand.
    pub scope: SnippetScope,
    /// Display category for completion popups and snippet browsers.
    pub category: &'static str,
    /// Human-readable description shown alongside completions.
    pub description: &'static str,
}

impl TypstSnippetSpec {
    /// Converts this static specification into an owned [`OwnedTypstSnippet`].
    #[must_use]
    pub fn to_owned_snippet(&self) -> OwnedTypstSnippet {
        OwnedTypstSnippet::from(self)
    }
}

/// Owned Typst snippet entry used for unified built-in and workspace `.code-snippets` catalogs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedTypstSnippet {
    /// Stable identifier (or JSON key for user-defined `.code-snippets` entries).
    pub id: String,
    /// Trigger prefixes that expand this snippet.
    pub triggers: Vec<String>,
    /// Standard snippet template body.
    pub body: String,
    /// Lexical context where this snippet is eligible to expand.
    pub scope: SnippetScope,
    /// Display category (e.g. `"Greek"`, `"Math"`, `"Formatting"`, `"Custom"`).
    pub category: String,
    /// Human-readable description shown in completion menus.
    pub description: String,
}

impl From<&TypstSnippetSpec> for OwnedTypstSnippet {
    fn from(spec: &TypstSnippetSpec) -> Self {
        Self {
            id: spec.id.to_owned(),
            triggers: spec.triggers.iter().map(|&t| t.to_owned()).collect(),
            body: spec.body.to_owned(),
            scope: spec.scope,
            category: spec.category.to_owned(),
            description: spec.description.to_owned(),
        }
    }
}

/// Curated built-in Typst snippet catalog covering Greek symbols, math operators, formatting,
/// and essential academic math and document-structure authoring workflows.
pub const BUILTIN_TYPST_SNIPPETS: &[TypstSnippetSpec] = &[
    // =========================================================================
    // Math Environments (4)
    // =========================================================================
    TypstSnippetSpec {
        id: "math-inline",
        triggers: &["mm", "mk"],
        body: "\\$${1}\\$${0}",
        scope: SnippetScope::Markup,
        category: "Math",
        description: "Inline math ($...$)",
    },
    TypstSnippetSpec {
        id: "math-display",
        triggers: &["@mm", "dm"],
        body: "\\$ \n  $1\n\\$$0",
        scope: SnippetScope::Markup,
        category: "Math",
        description: "Display math block ($ ... $)",
    },
    TypstSnippetSpec {
        id: "math-equation",
        triggers: &["EQ", "eq"],
        body: "\\$ \n  $1\n\\$ <${2:eq:label}>$0",
        scope: SnippetScope::Markup,
        category: "Math",
        description: "Labeled display equation",
    },
    TypstSnippetSpec {
        id: "math-align",
        triggers: &["ALIGN", "align"],
        body: "\\$ \n  ${1:a} &= ${2:b} \\\\\n  &= ${3:c}\n\\$$0",
        scope: SnippetScope::Markup,
        category: "Math",
        description: "Multi-line aligned display equation",
    },
    // =========================================================================
    // Greek Lowercase & Variants (28; strictly SnippetScope::Math)
    // =========================================================================
    TypstSnippetSpec {
        id: "greek-alpha",
        triggers: &["@a"],
        body: "alpha ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek alpha",
    },
    TypstSnippetSpec {
        id: "greek-beta",
        triggers: &["@b"],
        body: "beta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek beta",
    },
    TypstSnippetSpec {
        id: "greek-gamma",
        triggers: &["@g"],
        body: "gamma ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek gamma",
    },
    TypstSnippetSpec {
        id: "greek-delta",
        triggers: &["@d"],
        body: "delta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek delta",
    },
    TypstSnippetSpec {
        id: "greek-epsilon",
        triggers: &["@e"],
        body: "epsilon ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek epsilon",
    },
    TypstSnippetSpec {
        id: "greek-epsilon-alt",
        triggers: &[":e", "@ve"],
        body: "epsilon.alt ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Alternate Greek epsilon (epsilon.alt)",
    },
    TypstSnippetSpec {
        id: "greek-zeta",
        triggers: &["@z"],
        body: "zeta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek zeta",
    },
    TypstSnippetSpec {
        id: "greek-eta",
        triggers: &["@h", "@et"],
        body: "eta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek eta",
    },
    TypstSnippetSpec {
        id: "greek-theta",
        triggers: &["@t", "@th"],
        body: "theta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek theta",
    },
    TypstSnippetSpec {
        id: "greek-theta-alt",
        triggers: &[":t", "@vt"],
        body: "theta.alt ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Alternate Greek theta (theta.alt)",
    },
    TypstSnippetSpec {
        id: "greek-iota",
        triggers: &["@i"],
        body: "iota ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek iota",
    },
    TypstSnippetSpec {
        id: "greek-kappa",
        triggers: &["@k"],
        body: "kappa ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek kappa",
    },
    TypstSnippetSpec {
        id: "greek-lambda",
        triggers: &["@l"],
        body: "lambda ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek lambda",
    },
    TypstSnippetSpec {
        id: "greek-mu",
        triggers: &["@m"],
        body: "mu ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek mu",
    },
    TypstSnippetSpec {
        id: "greek-nu",
        triggers: &["@n"],
        body: "nu ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek nu",
    },
    TypstSnippetSpec {
        id: "greek-xi",
        triggers: &["@x"],
        body: "xi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek xi",
    },
    TypstSnippetSpec {
        id: "greek-omicron",
        triggers: &["@o"],
        body: "omicron ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek omicron",
    },
    TypstSnippetSpec {
        id: "greek-pi",
        triggers: &["@p"],
        body: "pi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek pi",
    },
    TypstSnippetSpec {
        id: "greek-rho",
        triggers: &["@r"],
        body: "rho ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek rho",
    },
    TypstSnippetSpec {
        id: "greek-sigma",
        triggers: &["@s"],
        body: "sigma ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek sigma",
    },
    TypstSnippetSpec {
        id: "greek-sigma-alt",
        triggers: &[":s", "@vs"],
        body: "sigma.alt ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Alternate Greek sigma (sigma.alt)",
    },
    TypstSnippetSpec {
        id: "greek-tau",
        triggers: &["@u", "@tau"],
        body: "tau ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek tau",
    },
    TypstSnippetSpec {
        id: "greek-upsilon",
        triggers: &["@v", "@up"],
        body: "upsilon ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek upsilon",
    },
    TypstSnippetSpec {
        id: "greek-phi",
        triggers: &["@f", "@ph"],
        body: "phi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek phi",
    },
    TypstSnippetSpec {
        id: "greek-phi-alt",
        triggers: &[":f", "@vf"],
        body: "phi.alt ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Alternate Greek phi (phi.alt)",
    },
    TypstSnippetSpec {
        id: "greek-chi",
        triggers: &["@c", "@ch"],
        body: "chi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek chi",
    },
    TypstSnippetSpec {
        id: "greek-psi",
        triggers: &["@y", "@ps"],
        body: "psi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek psi",
    },
    TypstSnippetSpec {
        id: "greek-omega",
        triggers: &["@w", "@om"],
        body: "omega ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Lowercase Greek omega",
    },
    // =========================================================================
    // Greek Uppercase (11; strictly SnippetScope::Math)
    // =========================================================================
    TypstSnippetSpec {
        id: "greek-Gamma",
        triggers: &["@G"],
        body: "Gamma ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Gamma",
    },
    TypstSnippetSpec {
        id: "greek-Delta",
        triggers: &["@D"],
        body: "Delta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Delta",
    },
    TypstSnippetSpec {
        id: "greek-Theta",
        triggers: &["@T", "@Th"],
        body: "Theta ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Theta",
    },
    TypstSnippetSpec {
        id: "greek-Lambda",
        triggers: &["@L"],
        body: "Lambda ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Lambda",
    },
    TypstSnippetSpec {
        id: "greek-Xi",
        triggers: &["@X"],
        body: "Xi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Xi",
    },
    TypstSnippetSpec {
        id: "greek-Pi",
        triggers: &["@P"],
        body: "Pi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Pi",
    },
    TypstSnippetSpec {
        id: "greek-Sigma",
        triggers: &["@S"],
        body: "Sigma ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Sigma",
    },
    TypstSnippetSpec {
        id: "greek-Upsilon",
        triggers: &["@U", "@Y"],
        body: "Upsilon ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Upsilon",
    },
    TypstSnippetSpec {
        id: "greek-Phi",
        triggers: &["@F"],
        body: "Phi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Phi",
    },
    TypstSnippetSpec {
        id: "greek-Psi",
        triggers: &["@Ps"],
        body: "Psi ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Psi",
    },
    TypstSnippetSpec {
        id: "greek-Omega",
        triggers: &["@W", "@O"],
        body: "Omega ",
        scope: SnippetScope::Math,
        category: "Greek",
        description: "Uppercase Greek Omega",
    },
    // =========================================================================
    // Core Math Operators, Quantifiers, Fractions, Roots & Accents (33)
    // =========================================================================
    TypstSnippetSpec {
        id: "math-exists",
        triggers: &["EE"],
        body: "exists ",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Existential quantifier (exists)",
    },
    TypstSnippetSpec {
        id: "math-forall",
        triggers: &["FF"],
        body: "forall ",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Universal quantifier (forall)",
    },
    TypstSnippetSpec {
        id: "math-infinity",
        triggers: &["@8"],
        body: "infinity ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Infinity symbol",
    },
    TypstSnippetSpec {
        id: "math-times",
        triggers: &["@*"],
        body: "times ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Multiplication cross (times)",
    },
    TypstSnippetSpec {
        id: "math-dot-op",
        triggers: &["@.", "cdot"],
        body: "dot.op ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Centered dot operator (dot.op)",
    },
    TypstSnippetSpec {
        id: "math-partial",
        triggers: &["@6"],
        body: "diff ",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Partial derivative symbol (diff)",
    },
    TypstSnippetSpec {
        id: "math-equiv",
        triggers: &["@="],
        body: "equiv ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Identical / equivalent to (equiv)",
    },
    TypstSnippetSpec {
        id: "math-and",
        triggers: &["@&"],
        body: "and ",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Logical conjunction (and)",
    },
    TypstSnippetSpec {
        id: "math-or",
        triggers: &["@|"],
        body: "or ",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Logical disjunction (or)",
    },
    TypstSnippetSpec {
        id: "math-not",
        triggers: &["@!"],
        body: "not ",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Logical negation (not)",
    },
    TypstSnippetSpec {
        id: "math-approx",
        triggers: &["@~"],
        body: "approx ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Approximately equal (approx)",
    },
    TypstSnippetSpec {
        id: "math-neq",
        triggers: &["@!="],
        body: "eq.not ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Not equal (eq.not)",
    },
    TypstSnippetSpec {
        id: "math-plus-minus",
        triggers: &["@+", "+-"],
        body: "plus.minus ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Plus-minus sign (plus.minus)",
    },
    TypstSnippetSpec {
        id: "math-minus-plus",
        triggers: &["@-", "-+"],
        body: "minus.plus ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Minus-plus sign (minus.plus)",
    },
    TypstSnippetSpec {
        id: "math-frac",
        triggers: &["FRAC", "frac"],
        body: "frac(${1:a}, ${2:b})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Fraction frac(a, b)",
    },
    TypstSnippetSpec {
        id: "math-sqrt",
        triggers: &["@sq", "SQRT", "@2"],
        body: "sqrt(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Square root sqrt(x)",
    },
    TypstSnippetSpec {
        id: "math-root",
        triggers: &["@root", "ROOT"],
        body: "root(${1:n}, ${2:x})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "n-th root root(n, x)",
    },
    TypstSnippetSpec {
        id: "math-subscript",
        triggers: &["__"],
        body: "_(${1})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Grouped subscript _(...)",
    },
    TypstSnippetSpec {
        id: "math-superscript",
        triggers: &["**"],
        body: "^(${1})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Grouped superscript ^(...)",
    },
    TypstSnippetSpec {
        id: "math-inverse",
        triggers: &["inv"],
        body: "^(-1)$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Multiplicative / functional inverse ^(-1)",
    },
    TypstSnippetSpec {
        id: "math-overline",
        triggers: &["bar", "@bar"],
        body: "overline(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Overline / bar accent",
    },
    TypstSnippetSpec {
        id: "math-hat",
        triggers: &["hat", "@hat"],
        body: "hat(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Circumflex / hat accent",
    },
    TypstSnippetSpec {
        id: "math-tilde",
        triggers: &["tilde", "@til"],
        body: "tilde(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Tilde accent",
    },
    TypstSnippetSpec {
        id: "math-dot",
        triggers: &["dot", "@dot"],
        body: "dot(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Single dot time-derivative accent",
    },
    TypstSnippetSpec {
        id: "math-ddot",
        triggers: &["ddot", "@ddot"],
        body: "dot.double(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Double dot second-derivative accent",
    },
    TypstSnippetSpec {
        id: "math-arrow-accent",
        triggers: &["@vec"],
        body: "arrow(${1:v})$0",
        scope: SnippetScope::Math,
        category: "Accents",
        description: "Vector arrow accent arrow(v)",
    },
    TypstSnippetSpec {
        id: "math-nabla",
        triggers: &["grad", "@nab"],
        body: "nabla ",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Nabla / gradient operator",
    },
    TypstSnippetSpec {
        id: "math-prop",
        triggers: &["prop"],
        body: "prop ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Proportional to (prop)",
    },
    TypstSnippetSpec {
        id: "math-degree",
        triggers: &["deg"],
        body: "degree ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Degree symbol",
    },
    TypstSnippetSpec {
        id: "math-perp",
        triggers: &["perp"],
        body: "perp ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Perpendicular symbol",
    },
    TypstSnippetSpec {
        id: "math-parallel",
        triggers: &["para"],
        body: "parallel ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Parallel symbol",
    },
    TypstSnippetSpec {
        id: "math-cong",
        triggers: &["cong"],
        body: "tilde.equiv ",
        scope: SnippetScope::Math,
        category: "Relations",
        description: "Congruent to (tilde.equiv)",
    },
    TypstSnippetSpec {
        id: "math-dots",
        triggers: &["dots"],
        body: "dots.c ",
        scope: SnippetScope::Math,
        category: "Operators",
        description: "Centered ellipsis dots.c",
    },
    // =========================================================================
    // Text Formatting (17; TBF..TCODE + essentials, Markup)
    // =========================================================================
    TypstSnippetSpec {
        id: "fmt-bold",
        triggers: &["TBF"],
        body: "*${1:bold}*$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Bold / strong text",
    },
    TypstSnippetSpec {
        id: "fmt-italic",
        triggers: &["TIT"],
        body: "_${1:italic}_$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Italic / emphasized text",
    },
    TypstSnippetSpec {
        id: "fmt-underline",
        triggers: &["TUL"],
        body: "#underline[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Underlined text",
    },
    TypstSnippetSpec {
        id: "fmt-strike",
        triggers: &["TST"],
        body: "#strike[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Strikethrough text",
    },
    TypstSnippetSpec {
        id: "fmt-upper",
        triggers: &["TUP"],
        body: "#upper[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Uppercase text transform",
    },
    TypstSnippetSpec {
        id: "fmt-lower",
        triggers: &["TLO"],
        body: "#lower[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Lowercase text transform",
    },
    TypstSnippetSpec {
        id: "fmt-smallcaps",
        triggers: &["TSC"],
        body: "#smallcaps[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Small caps text",
    },
    TypstSnippetSpec {
        id: "fmt-highlight",
        triggers: &["THL"],
        body: "#highlight[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Highlighted text",
    },
    TypstSnippetSpec {
        id: "fmt-subscript",
        triggers: &["TSUB"],
        body: "#sub[${1:sub}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Text subscript",
    },
    TypstSnippetSpec {
        id: "fmt-superscript",
        triggers: &["TSUP"],
        body: "#super[${1:sup}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Text superscript",
    },
    TypstSnippetSpec {
        id: "fmt-code-block",
        triggers: &["TCODE"],
        body: "```${1:typst}\n$2\n```$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Fenced code block",
    },
    TypstSnippetSpec {
        id: "fmt-raw-inline",
        triggers: &["TRAW"],
        body: "`${1:code}`$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Inline raw / monospace code",
    },
    TypstSnippetSpec {
        id: "fmt-overline",
        triggers: &["TOV"],
        body: "#overline[${1:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Overlined text",
    },
    TypstSnippetSpec {
        id: "fmt-color",
        triggers: &["TCOL"],
        body: "#text(fill: ${1:red})[${2:text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Colored text span",
    },
    TypstSnippetSpec {
        id: "fmt-link",
        triggers: &["TLINK"],
        body: "#link(\"${1:https://example.com}\")[${2:label}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Hyperlink with label",
    },
    TypstSnippetSpec {
        id: "fmt-footnote",
        triggers: &["TFN"],
        body: "#footnote[${1:Footnote text}]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Inline footnote",
    },
    TypstSnippetSpec {
        id: "fmt-quote",
        triggers: &["TQUOTE"],
        body: "#quote(block: true, attribution: [${1:Author}])[\n  ${2:Quotation}\n]$0",
        scope: SnippetScope::Markup,
        category: "Formatting",
        description: "Block quotation with attribution",
    },
    // =========================================================================
    // Math Fonts & Number Sets (15; MBF..MCA + sets, Math)
    // =========================================================================
    TypstSnippetSpec {
        id: "mfont-bold",
        triggers: &["MBF"],
        body: "bold(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Bold math style",
    },
    TypstSnippetSpec {
        id: "mfont-italic",
        triggers: &["MIT"],
        body: "italic(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Italic math style",
    },
    TypstSnippetSpec {
        id: "mfont-upright",
        triggers: &["MRM"],
        body: "upright(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Upright / Roman math style",
    },
    TypstSnippetSpec {
        id: "mfont-bb",
        triggers: &["MBB"],
        body: "bb(${1:R})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Blackboard bold math style",
    },
    TypstSnippetSpec {
        id: "mfont-cal",
        triggers: &["MCA"],
        body: "cal(${1:L})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Calligraphic math style",
    },
    TypstSnippetSpec {
        id: "mfont-frak",
        triggers: &["MFR"],
        body: "frak(${1:g})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Fraktur math style",
    },
    TypstSnippetSpec {
        id: "mfont-sans",
        triggers: &["MSF"],
        body: "sans(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Sans-serif math style",
    },
    TypstSnippetSpec {
        id: "mfont-mono",
        triggers: &["MMO"],
        body: "mono(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Monospace math style",
    },
    TypstSnippetSpec {
        id: "mfont-text",
        triggers: &["MTEXT"],
        body: "\"${1:text}\"$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Upright text literal inside math",
    },
    TypstSnippetSpec {
        id: "mfont-op",
        triggers: &["MOP"],
        body: "op(\"${1:arg max}\")$0",
        scope: SnippetScope::Math,
        category: "Math Fonts",
        description: "Custom upright math operator",
    },
    TypstSnippetSpec {
        id: "set-reals",
        triggers: &["RR"],
        body: "RR ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set of real numbers (RR)",
    },
    TypstSnippetSpec {
        id: "set-naturals",
        triggers: &["NN"],
        body: "NN ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set of natural numbers (NN)",
    },
    TypstSnippetSpec {
        id: "set-integers",
        triggers: &["ZZ"],
        body: "ZZ ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set of integers (ZZ)",
    },
    TypstSnippetSpec {
        id: "set-rationals",
        triggers: &["QQ"],
        body: "QQ ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set of rational numbers (QQ)",
    },
    TypstSnippetSpec {
        id: "set-complex",
        triggers: &["CC"],
        body: "CC ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set of complex numbers (CC)",
    },
    // =========================================================================
    // Calculus & Operator Math Snippets (11; sum/prod/func/all/lim variants, Math)
    // =========================================================================
    TypstSnippetSpec {
        id: "tmath-sum",
        triggers: &["sum"],
        body: "sum_(${1:i}=${2:1})^(${3:n}) ${4:a_i}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Indexed summation",
    },
    TypstSnippetSpec {
        id: "tmath-dsum",
        triggers: &["dsum"],
        body: "display(sum_(${1:i}=${2:1})^(${3:n}) ${4:a_i})$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Display-style indexed summation",
    },
    TypstSnippetSpec {
        id: "tmath-prod",
        triggers: &["prod"],
        body: "product_(${1:i}=${2:1})^(${3:n}) ${4:a_i}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Indexed product",
    },
    TypstSnippetSpec {
        id: "tmath-dprod",
        triggers: &["dprod"],
        body: "display(product_(${1:i}=${2:1})^(${3:n}) ${4:a_i})$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Display-style indexed product",
    },
    TypstSnippetSpec {
        id: "tmath-func",
        triggers: &["func"],
        body: "${1:f}: ${2:A} -> ${3:B}, quad ${4:x} |-> ${5:f(x)}$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Function domain, codomain, and mapping rule",
    },
    TypstSnippetSpec {
        id: "tmath-all",
        triggers: &["all"],
        body: "forall ${1:x} in ${2:X}$0",
        scope: SnippetScope::Math,
        category: "Logic",
        description: "Universal quantification over a set",
    },
    TypstSnippetSpec {
        id: "tmath-lim",
        triggers: &["lim"],
        body: "lim_(${1:x} -> ${2:infinity}) ${3:f(x)}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Limit expression",
    },
    TypstSnippetSpec {
        id: "tmath-liminf",
        triggers: &["liminf"],
        body: "liminf_(${1:n} -> ${2:infinity}) ${3:a_n}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Limit inferior (liminf)",
    },
    TypstSnippetSpec {
        id: "tmath-limsup",
        triggers: &["limsup"],
        body: "limsup_(${1:n} -> ${2:infinity}) ${3:a_n}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Limit superior (limsup)",
    },
    TypstSnippetSpec {
        id: "tmath-liml",
        triggers: &["liml"],
        body: "lim_(${1:x} -> ${2:a}^-) ${3:f(x)}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Left-hand one-sided limit",
    },
    TypstSnippetSpec {
        id: "tmath-limr",
        triggers: &["limr"],
        body: "lim_(${1:x} -> ${2:a}^+) ${3:f(x)}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Right-hand one-sided limit",
    },
    // =========================================================================
    // Academic Math: Integrals, Matrices, Delimiters, Sets & Arrows (40, Math)
    // =========================================================================
    TypstSnippetSpec {
        id: "math-integral",
        triggers: &["int", "@int"],
        body: "integral_(${1:a})^(${2:b}) ${3:f(x)} dif ${4:x}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Definite integral",
    },
    TypstSnippetSpec {
        id: "math-double-integral",
        triggers: &["iint", "@iint"],
        body: "integral.double_(${1:D}) ${2:f(x, y)} dif ${3:A}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Double integral over a region",
    },
    TypstSnippetSpec {
        id: "math-triple-integral",
        triggers: &["iiint", "@iiint"],
        body: "integral.triple_(${1:V}) ${2:f(x, y, z)} dif ${3:V}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Triple integral over a volume",
    },
    TypstSnippetSpec {
        id: "math-contour-integral",
        triggers: &["oint", "@oint"],
        body: "integral.cont_(${1:C}) ${2:f(z)} dif ${3:z}$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Closed contour / line integral",
    },
    TypstSnippetSpec {
        id: "math-derivative",
        triggers: &["DER", "dd"],
        body: "(dif ${1:y})/(dif ${2:x})$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Ordinary derivative dy/dx",
    },
    TypstSnippetSpec {
        id: "math-partial-derivative",
        triggers: &["PDER", "pd"],
        body: "(diff ${1:f})/(diff ${2:x})$0",
        scope: SnippetScope::Math,
        category: "Calculus",
        description: "Partial derivative df/dx",
    },
    TypstSnippetSpec {
        id: "math-matrix-2x2",
        triggers: &["MAT", "mat"],
        body: "mat(${1:a}, ${2:b}; ${3:c}, ${4:d})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "2x2 parenthesized matrix",
    },
    TypstSnippetSpec {
        id: "math-matrix-3x3",
        triggers: &["MAT3"],
        body: "mat(${1:a}, ${2:b}, ${3:c}; ${4:d}, ${5:e}, ${6:f}; ${7:g}, ${8:h}, ${9:i})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "3x3 parenthesized matrix",
    },
    TypstSnippetSpec {
        id: "math-bmatrix",
        triggers: &["BMAT"],
        body: "mat(delim: \"[\", ${1:a}, ${2:b}; ${3:c}, ${4:d})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "2x2 square-bracketed matrix",
    },
    TypstSnippetSpec {
        id: "math-determinant",
        triggers: &["DET"],
        body: "mat(delim: \"|\", ${1:a}, ${2:b}; ${3:c}, ${4:d})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "2x2 determinant matrix",
    },
    TypstSnippetSpec {
        id: "math-vec-2",
        triggers: &["VEC", "cvec"],
        body: "vec(${1:x}, ${2:y})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "2-component column vector",
    },
    TypstSnippetSpec {
        id: "math-vec-3",
        triggers: &["VEC3"],
        body: "vec(${1:x}, ${2:y}, ${3:z})$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "3-component column vector",
    },
    TypstSnippetSpec {
        id: "math-cases",
        triggers: &["CASES", "cases"],
        body: "cases(\n  ${1:x} &\"if \" ${2:x >= 0},\n  ${3:-x} &\"otherwise\",\n)$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Piecewise cases environment",
    },
    TypstSnippetSpec {
        id: "math-abs",
        triggers: &["ABS", "abs"],
        body: "abs(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Delimiters",
        description: "Absolute value abs(x)",
    },
    TypstSnippetSpec {
        id: "math-norm",
        triggers: &["NORM", "norm"],
        body: "norm(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Delimiters",
        description: "Vector/operator norm norm(x)",
    },
    TypstSnippetSpec {
        id: "math-floor",
        triggers: &["FLOOR", "floor"],
        body: "floor(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Delimiters",
        description: "Floor function floor(x)",
    },
    TypstSnippetSpec {
        id: "math-ceil",
        triggers: &["CEIL", "ceil"],
        body: "ceil(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Delimiters",
        description: "Ceiling function ceil(x)",
    },
    TypstSnippetSpec {
        id: "math-lr",
        triggers: &["LR", "lr"],
        body: "lr((${1:x}))$0",
        scope: SnippetScope::Math,
        category: "Delimiters",
        description: "Auto-sized left-right delimiters",
    },
    TypstSnippetSpec {
        id: "math-inner-product",
        triggers: &["IP"],
        body: "angle.l ${1:u}, ${2:v} angle.r$0",
        scope: SnippetScope::Math,
        category: "Linear Algebra",
        description: "Inner product <u, v>",
    },
    TypstSnippetSpec {
        id: "math-binom",
        triggers: &["BINOM", "binom"],
        body: "binom(${1:n}, ${2:k})$0",
        scope: SnippetScope::Math,
        category: "Combinatorics",
        description: "Binomial coefficient binom(n, k)",
    },
    TypstSnippetSpec {
        id: "math-cancel",
        triggers: &["CANCEL"],
        body: "cancel(${1:x})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Diagonal strikethrough cancellation",
    },
    TypstSnippetSpec {
        id: "math-underbrace",
        triggers: &["UBRACE"],
        body: "underbrace(${1:expr}, ${2:label})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Labeled underbrace annotation",
    },
    TypstSnippetSpec {
        id: "math-overbrace",
        triggers: &["OBRACE"],
        body: "overbrace(${1:expr}, ${2:label})$0",
        scope: SnippetScope::Math,
        category: "Math",
        description: "Labeled overbrace annotation",
    },
    TypstSnippetSpec {
        id: "math-set-builder",
        triggers: &["SET"],
        body: "{ ${1:x} in ${2:RR} mid(|) ${3:P(x)} }$0",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set-builder notation",
    },
    TypstSnippetSpec {
        id: "set-in",
        triggers: &["@in"],
        body: "in ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set membership (in)",
    },
    TypstSnippetSpec {
        id: "set-nin",
        triggers: &["@nin"],
        body: "in.not ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Not an element of (in.not)",
    },
    TypstSnippetSpec {
        id: "set-subset-eq",
        triggers: &["@sub"],
        body: "subset.eq ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Subset or equal (subset.eq)",
    },
    TypstSnippetSpec {
        id: "set-subset",
        triggers: &["@psub"],
        body: "subset ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Proper subset (subset)",
    },
    TypstSnippetSpec {
        id: "set-supset-eq",
        triggers: &["@sup"],
        body: "supset.eq ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Superset or equal (supset.eq)",
    },
    TypstSnippetSpec {
        id: "set-union",
        triggers: &["@cup"],
        body: "union ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set union (union)",
    },
    TypstSnippetSpec {
        id: "set-inter",
        triggers: &["@cap"],
        body: "inter ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Set intersection (inter)",
    },
    TypstSnippetSpec {
        id: "set-big-union",
        triggers: &["@bigcup"],
        body: "union.big_(${1:i}=${2:1})^(${3:n}) ${4:A_i}$0",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Indexed big union",
    },
    TypstSnippetSpec {
        id: "set-big-inter",
        triggers: &["@bigcap"],
        body: "inter.big_(${1:i}=${2:1})^(${3:n}) ${4:A_i}$0",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Indexed big intersection",
    },
    TypstSnippetSpec {
        id: "set-empty",
        triggers: &["@0"],
        body: "emptyset ",
        scope: SnippetScope::Math,
        category: "Sets",
        description: "Empty set (emptyset)",
    },
    TypstSnippetSpec {
        id: "arrow-right",
        triggers: &["@->"],
        body: "-> ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "Right arrow (->)",
    },
    TypstSnippetSpec {
        id: "arrow-left",
        triggers: &["@<-"],
        body: "<- ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "Left arrow (<-)",
    },
    TypstSnippetSpec {
        id: "arrow-lr",
        triggers: &["@<->"],
        body: "<-> ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "Left-right arrow (<->)",
    },
    TypstSnippetSpec {
        id: "arrow-implies",
        triggers: &["@=>"],
        body: "=> ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "Implies double arrow (=>)",
    },
    TypstSnippetSpec {
        id: "arrow-iff",
        triggers: &["@<=>"],
        body: "<=> ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "If and only if arrow (<=>)",
    },
    TypstSnippetSpec {
        id: "arrow-mapsto",
        triggers: &["@|>"],
        body: "|-> ",
        scope: SnippetScope::Math,
        category: "Arrows",
        description: "Maps-to arrow (|->)",
    },
    // =========================================================================
    // Document Structure, Tables, Figures & Academic Blocks (40, Markup)
    // =========================================================================
    TypstSnippetSpec {
        id: "doc-table",
        triggers: &["TABLE"],
        body: "#figure(\n  table(\n    columns: ${1:2},\n    table.header([${2:Col 1}], [${3:Col 2}]),\n    [${4:Cell 1}], [${5:Cell 2}],\n  ),\n  caption: [${6:Table caption}],\n) <${7:tbl:label}>$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Labeled figure table with table.header",
    },
    TypstSnippetSpec {
        id: "doc-figure",
        triggers: &["FIG"],
        body: "#figure(\n  image(\"${1:path/to/image.png}\", width: 80%),\n  caption: [${2:Figure caption}],\n) <${3:fig:label}>$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Labeled image figure",
    },
    TypstSnippetSpec {
        id: "doc-image",
        triggers: &["IMG"],
        body: "#image(\"${1:path/to/image.png}\", width: ${2:80%})$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Standalone image",
    },
    TypstSnippetSpec {
        id: "doc-grid",
        triggers: &["GRID"],
        body: "#grid(\n  columns: (${1:1fr, 1fr}),\n  gutter: ${2:1em},\n  [${3:Left}],\n  [${4:Right}],\n)$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Two-column layout grid",
    },
    TypstSnippetSpec {
        id: "doc-columns",
        triggers: &["COLS"],
        body: "#columns(${1:2}, gutter: ${2:1.5em})[\n  $3\n]$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Multi-column section",
    },
    TypstSnippetSpec {
        id: "doc-box",
        triggers: &["BOX"],
        body: "#block(fill: luma(245), inset: 10pt, radius: 4pt, width: 100%)[\n  ${1:Content}\n]$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Shaded callout block",
    },
    TypstSnippetSpec {
        id: "doc-align-block",
        triggers: &["ALIGNB"],
        body: "#align(${1|center,left,right|})[\n  $2\n]$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Aligned content block",
    },
    TypstSnippetSpec {
        id: "doc-h1",
        triggers: &["H1"],
        body: "= ${1:Heading}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Level-1 heading",
    },
    TypstSnippetSpec {
        id: "doc-h2",
        triggers: &["H2"],
        body: "== ${1:Subheading}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Level-2 heading",
    },
    TypstSnippetSpec {
        id: "doc-h3",
        triggers: &["H3"],
        body: "=== ${1:Sub-subheading}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Level-3 heading",
    },
    TypstSnippetSpec {
        id: "doc-h4",
        triggers: &["H4"],
        body: "==== ${1:Paragraph heading}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Level-4 heading",
    },
    TypstSnippetSpec {
        id: "doc-outline",
        triggers: &["OUTLINE"],
        body: "#outline(indent: auto)$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Table of contents outline",
    },
    TypstSnippetSpec {
        id: "doc-pagebreak",
        triggers: &["PAGEBREAK", "PB"],
        body: "#pagebreak()$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Explicit page break",
    },
    TypstSnippetSpec {
        id: "doc-vspace",
        triggers: &["VSPACE"],
        body: "#v(${1:1em})$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Vertical spacing",
    },
    TypstSnippetSpec {
        id: "doc-hspace",
        triggers: &["HSPACE"],
        body: "#h(${1:1em})$0",
        scope: SnippetScope::Markup,
        category: "Layout",
        description: "Horizontal spacing",
    },
    TypstSnippetSpec {
        id: "doc-list",
        triggers: &["LIST"],
        body: "- ${1:First item}\n- ${2:Second item}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Bulleted list",
    },
    TypstSnippetSpec {
        id: "doc-enum",
        triggers: &["ENUM"],
        body: "+ ${1:First item}\n+ ${2:Second item}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Numbered list",
    },
    TypstSnippetSpec {
        id: "doc-term",
        triggers: &["TERM"],
        body: "/ ${1:Term}: ${2:Description}$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Term / definition list entry",
    },
    TypstSnippetSpec {
        id: "acad-definition",
        triggers: &["DEF"],
        body: "#block(inset: 8pt, stroke: (left: 2pt + rgb(\"#2563eb\")), width: 100%)[\n  *Definition (${1:Name}).* ${2:Statement}\n] <${3:def:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Styled Definition environment with label",
    },
    TypstSnippetSpec {
        id: "acad-theorem",
        triggers: &["THM"],
        body: "#block(inset: 8pt, stroke: (left: 2pt + rgb(\"#7c3aed\")), width: 100%)[\n  *Theorem (${1:Name}).* _${2:Statement}_\n] <${3:thm:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Styled Theorem environment with label",
    },
    TypstSnippetSpec {
        id: "acad-lemma",
        triggers: &["LEM"],
        body: "#block(inset: 8pt, stroke: (left: 2pt + rgb(\"#0d9488\")), width: 100%)[\n  *Lemma (${1:Name}).* _${2:Statement}_\n] <${3:lem:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Styled Lemma environment with label",
    },
    TypstSnippetSpec {
        id: "acad-proposition",
        triggers: &["PROP"],
        body: "#block(inset: 8pt, stroke: (left: 2pt + rgb(\"#0284c7\")), width: 100%)[\n  *Proposition (${1:Name}).* _${2:Statement}_\n] <${3:prop:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Styled Proposition environment with label",
    },
    TypstSnippetSpec {
        id: "acad-corollary",
        triggers: &["COR"],
        body: "#block(inset: 8pt, stroke: (left: 2pt + rgb(\"#d97706\")), width: 100%)[\n  *Corollary (${1:Name}).* _${2:Statement}_\n] <${3:cor:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Styled Corollary environment with label",
    },
    TypstSnippetSpec {
        id: "acad-proof",
        triggers: &["PROOF"],
        body: "_Proof._ ${1:Proof body} #h(1fr) \\$square\\$$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Proof block ending with QED tombstone",
    },
    TypstSnippetSpec {
        id: "acad-bibliography",
        triggers: &["BIB"],
        body: "#bibliography(\"${1:references.bib}\", style: \"${2|ieee,apa,chicago-author-date,mla|}\")$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Bibliography declaration with style choices",
    },
    TypstSnippetSpec {
        id: "acad-cite",
        triggers: &["CITE"],
        body: "#cite(<${1:key}>)$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Explicit bibliography citation",
    },
    TypstSnippetSpec {
        id: "acad-ref",
        triggers: &["REF"],
        body: "@${1:label}$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Cross-reference to a label",
    },
    TypstSnippetSpec {
        id: "acad-label",
        triggers: &["LABEL"],
        body: "<${1:sec:label}>$0",
        scope: SnippetScope::Markup,
        category: "Academic",
        description: "Attach a cross-reference label",
    },
    TypstSnippetSpec {
        id: "rule-set-page",
        triggers: &["SETPAGE"],
        body: "#set page(paper: \"${1|a4,us-letter|}\", margin: ${2:2.5cm}, numbering: \"${3:1 / 1}\")$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Configure page size, margins, and numbering",
    },
    TypstSnippetSpec {
        id: "rule-set-text",
        triggers: &["SETTEXT"],
        body: "#set text(font: \"${1:New Computer Modern}\", size: ${2:11pt}, lang: \"${3:en}\")$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Configure document font, size, and language",
    },
    TypstSnippetSpec {
        id: "rule-set-par",
        triggers: &["SETPAR"],
        body: "#set par(justify: ${1|true,false|}, leading: ${2:0.65em})$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Configure paragraph justification and leading",
    },
    TypstSnippetSpec {
        id: "rule-set-heading",
        triggers: &["SETHEAD"],
        body: "#set heading(numbering: \"${1:1.1}\")$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Configure hierarchical heading numbering",
    },
    TypstSnippetSpec {
        id: "rule-set-math",
        triggers: &["SETMATH"],
        body: "#set math.equation(numbering: \"(${1:1})\")$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Enable numbered display equations",
    },
    TypstSnippetSpec {
        id: "doc-preamble",
        triggers: &["DOC"],
        body: "#set document(title: \"${1:Document Title}\", author: \"${2:Author}\")\n#set page(paper: \"a4\", margin: 2.5cm, numbering: \"1\")\n#set text(font: \"New Computer Modern\", size: 11pt)\n#set heading(numbering: \"1.1\")\n\n= ${1:Document Title}\n\n$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Minimal academic document preamble",
    },
    TypstSnippetSpec {
        id: "code-let",
        triggers: &["LET"],
        body: "#let ${1:name}(${2:args}) = {\n  $3\n}$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Define a Typst function",
    },
    TypstSnippetSpec {
        id: "code-show",
        triggers: &["SHOW"],
        body: "#show ${1:heading}: ${2:it} => {\n  $3\n}$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Define a Typst show rule",
    },
    TypstSnippetSpec {
        id: "code-import",
        triggers: &["IMPORT"],
        body: "#import \"${1:module.typ}\": ${2:*}$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Import symbols from a Typst file or package",
    },
    TypstSnippetSpec {
        id: "code-include",
        triggers: &["INCLUDE"],
        body: "#include \"${1:chapter.typ}\"$0",
        scope: SnippetScope::Markup,
        category: "Rules",
        description: "Include content from another Typst file",
    },
    TypstSnippetSpec {
        id: "doc-todo",
        triggers: &["TODO"],
        body: "#highlight(fill: yellow)[TODO: ${1:description}]$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Highlighted inline TODO note",
    },
    TypstSnippetSpec {
        id: "doc-lorem",
        triggers: &["LOREM"],
        body: "#lorem(${1:40})$0",
        scope: SnippetScope::Markup,
        category: "Structure",
        description: "Insert placeholder Lorem Ipsum text",
    },
];

/// Symbolic `@`-prefixed math triggers ordered longest-first.
const SYMBOLIC_AT_MATH_TRIGGERS: &[&str] = &[
    "@<=>", "@<->", "@->", "@<-", "@=>", "@|>", "@!=", "@*", "@=", "@&", "@8", "@6", "@0", "@2",
    "@~", "@!", "@|", "@+", "@-", "@.",
];

/// Colon-prefixed Greek variant triggers in math mode.
const COLON_GREEK_TRIGGERS: &[&str] = &[":e", ":f", ":s", ":t"];

/// Extracts the snippet trigger immediately preceding `cursor_byte` along with its start byte.
///
/// Supports symbolic math triggers (`@*`, `@=`, `@&`, `@8`, `@6`, `@->`, `@=>`, `@|>`, `__`,
/// `**`, `:e`, `+-`, `-+`), `@`-prefixed identifiers (`@a`, `@root`, `@mm`), and standard
/// alphanumeric/underscore identifier prefixes (`FRAC`, `TBF`, `sum`, `TABLE`, etc.).
///
/// Returns `None` inside [`TypstCursorContext::Raw`], [`TypstCursorContext::Comment`], or
/// [`TypstCursorContext::String`], or when no trigger ends at `cursor_byte`.
#[must_use]
pub fn extract_snippet_trigger_at_cursor(
    source: &str,
    cursor_byte: usize,
    ctx: TypstCursorContext,
) -> Option<(usize, &str)> {
    if matches!(
        ctx,
        TypstCursorContext::Raw | TypstCursorContext::Comment | TypstCursorContext::String
    ) {
        return None;
    }

    let end = cursor_byte.min(source.len());
    if end == 0 || !source.is_char_boundary(end) {
        return None;
    }

    let before = &source[..end];
    let bytes = before.as_bytes();

    if ctx.is_math() {
        // Subscript (`__`) and superscript (`**`) work immediately after variables/parens (`x__`, `x**`).
        if before.ends_with("__") && bytes.get(end.wrapping_sub(3)) != Some(&b'_') {
            return Some((end - 2, &before[end - 2..end]));
        }
        if before.ends_with("**") && bytes.get(end.wrapping_sub(3)) != Some(&b'*') {
            return Some((end - 2, &before[end - 2..end]));
        }

        // Symbolic `@`-prefixed math operators (`@->`, `@=>`, `@|>`, `@*`, `@=`, `@&`, `@8`, `@6`, ...).
        for &sym in SYMBOLIC_AT_MATH_TRIGGERS {
            if let Some(start) = end.checked_sub(sym.len())
                && &before[start..end] == sym
                && is_symbol_prefix_boundary(bytes, start)
            {
                return Some((start, &before[start..end]));
            }
        }

        // Colon-prefixed variant Greek triggers (`:e`, `:f`, `:s`, `:t`).
        for &sym in COLON_GREEK_TRIGGERS {
            if let Some(start) = end.checked_sub(sym.len())
                && &before[start..end] == sym
                && is_colon_prefix_boundary(bytes, start)
            {
                return Some((start, &before[start..end]));
            }
        }

        // `+-` and `-+` operators when preceded by a non-operator boundary.
        for sym in ["+-", "-+"] {
            if let Some(start) = end.checked_sub(sym.len())
                && &before[start..end] == sym
                && is_symbol_prefix_boundary(bytes, start)
            {
                return Some((start, &before[start..end]));
            }
        }
    }

    // Scan trailing ASCII identifier characters (`a-zA-Z0-9_`).
    let mut start = end;
    while start > 0 && is_trigger_ident_byte(bytes[start - 1]) {
        start -= 1;
    }

    if start == end {
        return None;
    }

    // Include a leading `@` when preceded by a non-identifier boundary (e.g. `@a`, `@root`, `@mm`).
    if start > 0 && bytes[start - 1] == b'@' && is_symbol_prefix_boundary(bytes, start - 1) {
        return Some((start - 1, &before[start - 1..end]));
    }

    // Do not treat the tail of a label reference (`@sec:intro`) or member access (`foo.bar`)
    // as a standalone trigger in markup/code.
    if start > 0 && matches!(bytes[start - 1], b':' | b'.') {
        return None;
    }

    Some((start, &before[start..end]))
}

const fn is_trigger_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_symbol_prefix_boundary(bytes: &[u8], start: usize) -> bool {
    if start == 0 {
        return true;
    }
    !is_trigger_ident_byte(bytes[start - 1])
}

fn is_colon_prefix_boundary(bytes: &[u8], start: usize) -> bool {
    if start == 0 {
        return true;
    }
    let prev = bytes[start - 1];
    !is_trigger_ident_byte(prev) && prev != b':'
}

/// Finds an exact snippet matching `trigger` in `ctx`, prioritizing `custom` snippets over
/// [`BUILTIN_TYPST_SNIPPETS`].
#[must_use]
pub fn find_exact_typst_snippet(
    trigger: &str,
    ctx: TypstCursorContext,
    custom: &[OwnedTypstSnippet],
) -> Option<OwnedTypstSnippet> {
    if trigger.is_empty() {
        return None;
    }

    for snippet in custom {
        if snippet.scope.matches(ctx) && snippet.triggers.iter().any(|t| t == trigger) {
            return Some(snippet.clone());
        }
    }

    for spec in BUILTIN_TYPST_SNIPPETS {
        if spec.scope.matches(ctx) && spec.triggers.contains(&trigger) {
            return Some(spec.to_owned_snippet());
        }
    }

    None
}

/// Searches custom and built-in Typst snippets eligible in `ctx`, ranked by match quality.
///
/// Exact trigger matches rank highest, followed by case-insensitive exact matches, prefix
/// matches, trigger substring matches, and description/category matches. Returns at most
/// `limit` items.
#[must_use]
pub fn match_typst_snippets(
    query: &str,
    ctx: TypstCursorContext,
    custom: &[OwnedTypstSnippet],
    limit: usize,
) -> Vec<OwnedTypstSnippet> {
    if limit == 0
        || matches!(
            ctx,
            TypstCursorContext::Raw | TypstCursorContext::Comment | TypstCursorContext::String
        )
    {
        return Vec::new();
    }

    let query_lower = query.to_ascii_lowercase();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut ranked: Vec<(u8, u8, usize, usize, OwnedTypstSnippet)> = Vec::new();
    let mut ordinal = 0usize;

    let mut consider = |snippet: OwnedTypstSnippet, is_builtin: u8| {
        if !snippet.scope.matches(ctx) {
            return;
        }
        if !seen_ids.insert(snippet.id.clone()) {
            return;
        }
        let Some(tier) = score_snippet_match(&snippet, query, &query_lower) else {
            return;
        };
        let primary_len = snippet.triggers.first().map_or(usize::MAX, String::len);
        ranked.push((tier, is_builtin, primary_len, ordinal, snippet));
        ordinal += 1;
    };

    for snippet in custom {
        consider(snippet.clone(), 0);
    }
    for spec in BUILTIN_TYPST_SNIPPETS {
        consider(spec.to_owned_snippet(), 1);
    }

    ranked.sort_by_key(|(tier, is_builtin, primary_len, ord, _)| {
        (*tier, *is_builtin, *primary_len, *ord)
    });
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(_, _, _, _, snippet)| snippet)
        .collect()
}

fn score_snippet_match(snippet: &OwnedTypstSnippet, query: &str, query_lower: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }

    if snippet.triggers.iter().any(|t| t == query) {
        return Some(0);
    }
    if snippet
        .triggers
        .iter()
        .any(|t| t.eq_ignore_ascii_case(query))
    {
        return Some(1);
    }
    if snippet.triggers.iter().any(|t| t.starts_with(query)) {
        return Some(2);
    }
    if snippet
        .triggers
        .iter()
        .any(|t| t.to_ascii_lowercase().starts_with(query_lower))
    {
        return Some(3);
    }
    if snippet
        .triggers
        .iter()
        .any(|t| t.to_ascii_lowercase().contains(query_lower))
    {
        return Some(4);
    }
    if snippet.id.to_ascii_lowercase().contains(query_lower)
        || snippet
            .description
            .to_ascii_lowercase()
            .contains(query_lower)
        || snippet.category.to_ascii_lowercase().contains(query_lower)
    {
        return Some(5);
    }

    None
}

/// Parses a standard `.code-snippets` / `typst.json` JSONC document into [`OwnedTypstSnippet`]s.
///
/// Tolerates `//` line comments, `/* ... */` block comments, trailing commas, single or array
/// `prefix` fields, string or string-array `body` fields, and `scope` filtering (`typst`,
/// `typst-math`, `math`, `typst-markup`, or omitted). Entries scoped exclusively to unrelated
/// languages (such as `rust` or `python`) are skipped. Returns an empty vector on invalid JSONC.
#[must_use]
pub fn parse_code_snippets_json(jsonc: &str) -> Vec<OwnedTypstSnippet> {
    let stripped = strip_jsonc(jsonc);
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&stripped) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(root.len());
    for (key, value) in root {
        let Some(entry) = value.as_object() else {
            continue;
        };

        let Some(scope) = parse_snippet_scope(entry.get("scope").and_then(Value::as_str)) else {
            continue;
        };

        let triggers: Vec<String> = match entry.get("prefix") {
            Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        if triggers.is_empty() {
            continue;
        }

        let body = match entry.get("body") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(lines)) => {
                let mut joined = String::new();
                let mut valid = true;
                for (idx, line) in lines.iter().enumerate() {
                    let Some(s) = line.as_str() else {
                        valid = false;
                        break;
                    };
                    if idx > 0 {
                        joined.push('\n');
                    }
                    joined.push_str(s);
                }
                if !valid {
                    continue;
                }
                joined
            }
            _ => continue,
        };

        let description = match entry.get("description") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(Value::Array(lines)) => {
                let collected: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
                if collected.is_empty() {
                    key.clone()
                } else {
                    collected.join("\n")
                }
            }
            _ => key.clone(),
        };

        let category = entry
            .get("category")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Custom")
            .to_owned();

        out.push(OwnedTypstSnippet {
            id: key,
            triggers,
            body,
            scope,
            category,
            description,
        });
    }

    out
}

fn parse_snippet_scope(raw_scope: Option<&str>) -> Option<SnippetScope> {
    let Some(scope_str) = raw_scope.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(SnippetScope::Any);
    };

    let mut has_any = false;
    let mut has_math = false;
    let mut has_markup = false;

    for token in scope_str.split(',').map(|s| s.trim().to_ascii_lowercase()) {
        match token.as_str() {
            "typst" | "typ" => has_any = true,
            "typst-math" | "typst.math" | "math" => has_math = true,
            "typst-markup" | "typst.markup" | "markup" => has_markup = true,
            _ => {}
        }
    }

    if has_any || (has_math && has_markup) {
        Some(SnippetScope::Any)
    } else if has_math {
        Some(SnippetScope::Math)
    } else if has_markup {
        Some(SnippetScope::Markup)
    } else {
        None
    }
}

/// Scans `.ecclesia/snippets/*.code-snippets` and the workspace snippet compatibility folder
/// under `workspace_root`, returning all parsed Typst snippets in deterministic filename order.
///
/// Snippets in `.ecclesia/snippets/` are returned ahead of the compatibility folder so
/// Ecclesia workspace definitions override compatibility definitions when triggers collide.
#[must_use]
pub fn load_workspace_typst_snippets(workspace_root: &Path) -> Vec<OwnedTypstSnippet> {
    let dirs = [
        workspace_root.join(".ecclesia").join("snippets"),
        // Standard workspace snippet compatibility folder.
        workspace_root.join(".vscode"),
    ];

    let mut all = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_snippets_file = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("code-snippets"));
            if is_snippets_file && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort();

        for path in paths {
            if let Ok(raw) = fs::read_to_string(&path) {
                all.extend(parse_code_snippets_json(&raw));
            }
        }
    }

    all
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC
/// while preserving all contents inside JSON string literals.
fn strip_jsonc(input: &str) -> String {
    let no_comments = strip_jsonc_comments(input);
    strip_trailing_commas(&no_comments)
}

fn strip_jsonc_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if let Some(ch) = input[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
            } else {
                break;
            }
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if let Some(ch) = input[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
            } else {
                break;
            }
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b',' {
            let mut look = i + 1;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && matches!(bytes[look], b'}' | b']') {
                i += 1;
                continue;
            }
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn detects_markup_math_code_raw_comment_and_string_contexts() {
        assert_eq!(
            detect_typst_context("Hello world", 5),
            TypstCursorContext::Markup
        );
        assert_eq!(
            detect_typst_context("Value $x + y$ done", 9),
            TypstCursorContext::MathInline
        );
        assert_eq!(
            detect_typst_context("Value $x + y$ done", 14),
            TypstCursorContext::Markup
        );
        assert_eq!(
            detect_typst_context("Block $ x + y $ end", 10),
            TypstCursorContext::MathDisplay
        );
        assert_eq!(
            detect_typst_context("$\n  x + y\n$", 5),
            TypstCursorContext::MathDisplay
        );
        assert_eq!(
            detect_typst_context("Price is \\$100 today", 13),
            TypstCursorContext::Markup
        );

        // Comments (line + nested block)
        assert_eq!(
            detect_typst_context("text // $not math$", 14),
            TypstCursorContext::Comment
        );
        assert_eq!(
            detect_typst_context("/* outer /* inner */ still comment $a$ */ after", 36),
            TypstCursorContext::Comment
        );
        assert_eq!(
            detect_typst_context("/* outer /* inner */ still comment */ after", 42),
            TypstCursorContext::Markup
        );

        // Inline raw and fenced raw blocks
        assert_eq!(
            detect_typst_context("code `$not math$` text", 10),
            TypstCursorContext::Raw
        );
        assert_eq!(
            detect_typst_context("code `` $real$ ", 10),
            TypstCursorContext::MathInline
        );
        assert_eq!(
            detect_typst_context("```typst\n$not math$\n```\n$real$", 14),
            TypstCursorContext::Raw
        );
        assert_eq!(
            detect_typst_context("```typst\n$not math$\n```\n$real$", 27),
            TypstCursorContext::MathInline
        );

        // Code and string literals with escaped quotes
        assert_eq!(
            detect_typst_context("#set page(paper: \"a4\")", 14),
            TypstCursorContext::Code
        );
        assert_eq!(
            detect_typst_context("#let s = \"hi \\\"$x$\\\"\"", 17),
            TypstCursorContext::String
        );
        assert_eq!(
            detect_typst_context("$\"text with $ inside\" + x$", 12),
            TypstCursorContext::String
        );
        assert_eq!(
            detect_typst_context("$\"text\" + x$", 10),
            TypstCursorContext::MathInline
        );
        assert_eq!(
            detect_typst_context("#figure(image(\"a.png\"), caption: [See $a$])", 39),
            TypstCursorContext::MathInline
        );
    }

    #[test]
    fn math_greek_triggers_fire_only_in_math_never_clobber_markup_refs() {
        let markup_src = "As shown in @a and @sec:intro, we conclude.";
        let at_a_end = markup_src.find("@a").unwrap() + 2;
        let ctx_markup = detect_typst_context(markup_src, at_a_end);
        assert!(ctx_markup.is_prose_or_markup());
        assert_eq!(
            find_exact_typst_snippet("@a", ctx_markup, &[]),
            None,
            "@a must never expand in markup mode"
        );

        let ref_end = markup_src.find("@sec:intro").unwrap() + "@sec:intro".len();
        assert_eq!(
            extract_snippet_trigger_at_cursor(markup_src, ref_end, ctx_markup),
            None,
            "@sec:intro must not extract a spurious trigger"
        );

        let math_src = "Let $@a + @W$ hold.";
        let math_a_end = math_src.find("@a").unwrap() + 2;
        let ctx_math = detect_typst_context(math_src, math_a_end);
        assert!(ctx_math.is_math());
        let alpha = find_exact_typst_snippet("@a", ctx_math, &[]).unwrap();
        assert_eq!(alpha.body, "alpha ");

        let omega = find_exact_typst_snippet("@W", ctx_math, &[]).unwrap();
        assert_eq!(omega.body, "Omega ");
    }

    #[test]
    fn builtin_catalog_has_valid_typst_names_and_no_collisions() {
        assert!(
            BUILTIN_TYPST_SNIPPETS.len() >= 135,
            "expected >= 135 built-in snippets, found {}",
            BUILTIN_TYPST_SNIPPETS.len()
        );

        let mut ids = HashSet::new();
        let mut triggers_by_scope: HashMap<(&str, SnippetScope), &str> = HashMap::new();

        for spec in BUILTIN_TYPST_SNIPPETS {
            assert!(ids.insert(spec.id), "duplicate snippet id `{}`", spec.id);
            assert!(
                !spec.triggers.is_empty(),
                "snippet `{}` has no triggers",
                spec.id
            );

            // Verify canonical Typst 0.12+ symbol names are used across the entire catalog.
            for forbidden in ["varepsilon", "varphi", "varsigma", "vartheta", "wedge"] {
                assert!(
                    !spec.body.contains(forbidden),
                    "snippet `{}` contains invalid Typst symbol `{forbidden}`",
                    spec.id
                );
            }

            for &trigger in spec.triggers {
                if trigger.starts_with('@') && trigger != "@mm" {
                    assert_eq!(
                        spec.scope,
                        SnippetScope::Math,
                        "@-prefixed math/Greek trigger `{trigger}` in `{}` must be Math-scoped",
                        spec.id
                    );
                }
                assert!(
                    triggers_by_scope
                        .insert((trigger, spec.scope), spec.id)
                        .is_none(),
                    "duplicate trigger `{trigger}` in scope {:?} for `{}`",
                    spec.scope,
                    spec.id
                );
            }
        }

        // Spot-check canonical Typst names & key math/markup snippets.
        assert_eq!(
            find_exact_typst_snippet(":e", TypstCursorContext::MathInline, &[])
                .unwrap()
                .body,
            "epsilon.alt "
        );
        assert_eq!(
            find_exact_typst_snippet(":f", TypstCursorContext::MathInline, &[])
                .unwrap()
                .body,
            "phi.alt "
        );
        assert_eq!(
            find_exact_typst_snippet(":s", TypstCursorContext::MathInline, &[])
                .unwrap()
                .body,
            "sigma.alt "
        );
        assert_eq!(
            find_exact_typst_snippet(":t", TypstCursorContext::MathInline, &[])
                .unwrap()
                .body,
            "theta.alt "
        );
        assert_eq!(
            find_exact_typst_snippet("@&", TypstCursorContext::MathInline, &[])
                .unwrap()
                .body,
            "and "
        );
        assert!(
            find_exact_typst_snippet("TABLE", TypstCursorContext::Markup, &[])
                .unwrap()
                .body
                .contains("table.header([${2:Col 1}], [${3:Col 2}])")
        );
        assert!(
            find_exact_typst_snippet("FIG", TypstCursorContext::Markup, &[])
                .unwrap()
                .body
                .contains("<${3:fig:label}>")
        );
        assert_eq!(
            find_exact_typst_snippet("TCODE", TypstCursorContext::Markup, &[])
                .unwrap()
                .body,
            "```${1:typst}\n$2\n```$0"
        );
        assert_eq!(
            find_exact_typst_snippet("mm", TypstCursorContext::Markup, &[])
                .unwrap()
                .body,
            "\\$${1}\\$${0}"
        );
        assert_eq!(
            find_exact_typst_snippet("@mm", TypstCursorContext::Markup, &[])
                .unwrap()
                .body,
            "\\$ \n  $1\n\\$$0"
        );

        // Verify core calculus and operator math snippets exist in math context.
        for trigger in [
            "sum", "dsum", "prod", "dprod", "func", "all", "lim", "liminf", "liml",
        ] {
            assert!(
                find_exact_typst_snippet(trigger, TypstCursorContext::MathInline, &[]).is_some(),
                "missing math operator trigger `{trigger}`"
            );
        }

        // Verify essential academic math & structure snippets.
        for trigger in [
            "int", "@int", "iint", "oint", "MAT", "VEC", "CASES", "ABS", "NORM", "FLOOR", "CEIL",
            "LR", "@in", "@nin", "@sub", "@cup", "@cap", "@0", "@->", "@=>", "@|>",
        ] {
            assert!(
                find_exact_typst_snippet(trigger, TypstCursorContext::MathDisplay, &[]).is_some(),
                "missing academic math trigger `{trigger}`"
            );
        }
        for trigger in ["DEF", "THM", "PROOF", "EQ", "ALIGN", "BIB", "CITE"] {
            assert!(
                find_exact_typst_snippet(trigger, TypstCursorContext::Markup, &[]).is_some(),
                "missing academic markup trigger `{trigger}`"
            );
        }
    }

    #[test]
    fn extracts_symbolic_and_identifier_triggers_at_cursor() {
        let cases = [
            (
                "$a + @*",
                7,
                TypstCursorContext::MathInline,
                Some((5, "@*")),
            ),
            ("$a @=", 5, TypstCursorContext::MathInline, Some((3, "@="))),
            ("$a @&", 5, TypstCursorContext::MathInline, Some((3, "@&"))),
            ("$@8", 3, TypstCursorContext::MathInline, Some((1, "@8"))),
            ("$@6", 3, TypstCursorContext::MathInline, Some((1, "@6"))),
            (
                "$x @->",
                6,
                TypstCursorContext::MathInline,
                Some((3, "@->")),
            ),
            (
                "$P @=>",
                6,
                TypstCursorContext::MathInline,
                Some((3, "@=>")),
            ),
            (
                "$x @|>",
                6,
                TypstCursorContext::MathInline,
                Some((3, "@|>")),
            ),
            ("$x__", 4, TypstCursorContext::MathInline, Some((2, "__"))),
            ("$x**", 4, TypstCursorContext::MathInline, Some((2, "**"))),
            (
                "$FRAC",
                5,
                TypstCursorContext::MathInline,
                Some((1, "FRAC")),
            ),
            (
                "$@root",
                6,
                TypstCursorContext::MathInline,
                Some((1, "@root")),
            ),
            ("start @mm", 9, TypstCursorContext::Markup, Some((6, "@mm"))),
            ("hello mm", 8, TypstCursorContext::Markup, Some((6, "mm"))),
            ("hello **", 8, TypstCursorContext::Markup, None),
            ("// FRAC", 7, TypstCursorContext::Comment, None),
            ("`FRAC`", 5, TypstCursorContext::Raw, None),
        ];

        for (src, cursor, ctx, expected) in cases {
            assert_eq!(
                extract_snippet_trigger_at_cursor(src, cursor, ctx),
                expected,
                "src={src:?} cursor={cursor} ctx={ctx:?}"
            );
        }
    }

    #[test]
    fn parses_jsonc_code_snippets_with_comments_and_trailing_commas() {
        let jsonc = r##"{
            // Standard JSONC snippet file with comments and trailing commas
            "Inline Math": {
                "scope": "typst",
                "prefix": ["mm", "mk"],
                "body": [
                    "\\$${1}\\$${0}",
                ],
                "description": "Inline math mode",
            },
            /* Math-only custom operator */
            "Expected Value": {
                "scope": "typst-math",
                "prefix": "EEV",
                "body": "bb(E)[${1:X}]$0",
                "description": "Expectation operator // keeps slashes in string",
            },
            "Python Only": {
                "scope": "python",
                "prefix": "def",
                "body": "def ${1:f}():",
            },
        }"##;

        let parsed = parse_code_snippets_json(jsonc);
        assert_eq!(parsed.len(), 2);

        let inline = parsed.iter().find(|s| s.id == "Inline Math").unwrap();
        assert_eq!(inline.triggers, vec!["mm", "mk"]);
        assert_eq!(inline.scope, SnippetScope::Any);
        assert_eq!(inline.body, "\\$${1}\\$${0}");

        let eev = parsed.iter().find(|s| s.id == "Expected Value").unwrap();
        assert_eq!(eev.triggers, vec!["EEV"]);
        assert_eq!(eev.scope, SnippetScope::Math);
        assert_eq!(
            eev.description,
            "Expectation operator // keeps slashes in string"
        );

        // Custom snippet overrides built-in in exact & fuzzy lookup.
        let hit = find_exact_typst_snippet("EEV", TypstCursorContext::MathInline, &parsed).unwrap();
        assert_eq!(hit.body, "bb(E)[${1:X}]$0");
        assert_eq!(
            find_exact_typst_snippet("EEV", TypstCursorContext::Markup, &parsed),
            None
        );

        let matches = match_typst_snippets("lim", TypstCursorContext::MathInline, &parsed, 5);
        assert!(!matches.is_empty());
        assert_eq!(matches[0].triggers[0], "lim");
    }

    #[test]
    fn loads_workspace_code_snippets_from_ecclesia_and_compat_dirs() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ecclesia_typst_snips_{stamp}"));
        let ecc_dir = root.join(".ecclesia").join("snippets");
        let compat_dir = root.join(".vscode");
        fs::create_dir_all(&ecc_dir).unwrap();
        fs::create_dir_all(&compat_dir).unwrap();

        fs::write(
            ecc_dir.join("custom.code-snippets"),
            r#"{ "Ecclesia": { "scope": "typst-math", "prefix": "MYOP", "body": "op(\"ecc\")$0", } }"#,
        )
        .unwrap();
        fs::write(
            compat_dir.join("team.code-snippets"),
            r#"{ "StandardSnippet": { "scope": "typst-math", "prefix": "MYOP", "body": "op(\"compat\")$0" } }"#,
        )
        .unwrap();

        let loaded = load_workspace_typst_snippets(&root);
        assert_eq!(loaded.len(), 2);
        // .ecclesia/snippets takes precedence over the workspace snippet compatibility folder.
        let resolved =
            find_exact_typst_snippet("MYOP", TypstCursorContext::MathInline, &loaded).unwrap();
        assert_eq!(resolved.body, "op(\"ecc\")$0");

        let _ = fs::remove_dir_all(&root);
    }
}
