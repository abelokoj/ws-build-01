//! Structural document outline, breadcrumbs, sticky-scroll scopes, and code folding ranges.

use serde::{Deserialize, Serialize};

/// Category of an outline symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolKind {
    /// Document heading (`#`, `=`).
    Heading,
    /// Function or method.
    Function,
    /// Struct, class, enum, or interface.
    Struct,
    /// Module or namespace.
    Module,
    /// Trait or protocol.
    Trait,
    /// Constant or Typst `#let` binding.
    Variable,
}

/// A structural symbol extracted from source or prose text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineSymbol {
    /// Display name.
    pub name: String,
    /// Symbol kind.
    pub kind: SymbolKind,
    /// Zero-based start line.
    pub start_line: usize,
    /// Zero-based end line (inclusive).
    pub end_line: usize,
    /// Nesting level (0 = top-level).
    pub depth: usize,
}

/// A breadcrumb segment describing the cursor's enclosing scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreadcrumbItem {
    /// Display label.
    pub label: String,
    /// Kind of enclosing symbol.
    pub kind: SymbolKind,
    /// Zero-based line of the symbol header.
    pub line: usize,
}

/// Type of foldable region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FoldKind {
    /// Code block (`{ ... }` or indentation block).
    Block,
    /// Document section heading.
    Section,
    /// Explicit `#region` / `#endregion` marker.
    Region,
    /// Multi-line comment or import group.
    Comment,
}

/// A foldable line range (zero-based, inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldRange {
    /// Header line that stays visible when folded.
    pub start_line: usize,
    /// Last line hidden when folded.
    pub end_line: usize,
    /// Kind of fold.
    pub kind: FoldKind,
}

/// Extracts structural outline symbols for Typst, Markdown, Rust, Python, JS/TS, Go, and C-family code.
#[must_use]
pub fn extract_outline(text: &str, language: &str) -> Vec<OutlineSymbol> {
    let lines: Vec<&str> = text.lines().collect();
    let lang = language.to_ascii_lowercase();
    let mut symbols = Vec::new();

    match lang.as_str() {
        "typst" | "typ" => extract_typst_outline(&lines, &mut symbols),
        "markdown" | "md" | "mdx" => extract_markdown_outline(&lines, &mut symbols),
        "python" | "py" => extract_python_outline(&lines, &mut symbols),
        _ => extract_brace_outline(&lines, &mut symbols),
    }

    symbols
}

fn extract_typst_outline(lines: &[&str], out: &mut Vec<OutlineSymbol>) {
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('=') {
            let level = trimmed.chars().take_while(|&c| c == '=').count();
            let title = trimmed[level..].trim();
            if !title.is_empty() {
                out.push(OutlineSymbol {
                    name: title.to_owned(),
                    kind: SymbolKind::Heading,
                    start_line: idx,
                    end_line: idx,
                    depth: level.saturating_sub(1),
                });
            }
        } else if let Some(rest) = trimmed.strip_prefix("#let ") {
            let name = rest.split(['(', '=', ':', ' ']).next().unwrap_or("").trim();
            if !name.is_empty() {
                let kind = if rest.contains('(') {
                    SymbolKind::Function
                } else {
                    SymbolKind::Variable
                };
                out.push(OutlineSymbol {
                    name: name.to_owned(),
                    kind,
                    start_line: idx,
                    end_line: idx,
                    depth: 0,
                });
            }
        }
    }
    fill_section_end_lines(out, lines.len());
}

fn extract_markdown_outline(lines: &[&str], out: &mut Vec<OutlineSymbol>) {
    let mut in_fence = false;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|&c| c == '#').count();
            if level <= 6 && trimmed.as_bytes().get(level) == Some(&b' ') {
                let title = trimmed[level..].trim();
                if !title.is_empty() {
                    out.push(OutlineSymbol {
                        name: title.to_owned(),
                        kind: SymbolKind::Heading,
                        start_line: idx,
                        end_line: idx,
                        depth: level.saturating_sub(1),
                    });
                }
            }
        }
    }
    fill_section_end_lines(out, lines.len());
}

fn extract_python_outline(lines: &[&str], out: &mut Vec<OutlineSymbol>) {
    for (idx, line) in lines.iter().enumerate() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        let (kind, rest) = if let Some(r) = trimmed.strip_prefix("def ") {
            (SymbolKind::Function, r)
        } else if let Some(r) = trimmed.strip_prefix("async def ") {
            (SymbolKind::Function, r)
        } else if let Some(r) = trimmed.strip_prefix("class ") {
            (SymbolKind::Struct, r)
        } else {
            continue;
        };
        let name = rest.split(['(', ':', ' ']).next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let mut end = idx;
        for (j, next_line) in lines.iter().enumerate().skip(idx + 1) {
            if next_line.trim().is_empty() {
                continue;
            }
            let next_indent = next_line.len() - next_line.trim_start().len();
            if next_indent <= indent {
                break;
            }
            end = j;
        }
        out.push(OutlineSymbol {
            name: name.to_owned(),
            kind,
            start_line: idx,
            end_line: end,
            depth: indent / 4,
        });
    }
}

fn extract_brace_outline(lines: &[&str], out: &mut Vec<OutlineSymbol>) {
    let mut brace_depth = 0_usize;
    let mut open_stack: Vec<(usize, usize)> = Vec::new(); // (symbol_idx, depth_before)
    let mut pending_symbol: Option<(usize, usize)> = None; // (symbol_idx, expected_depth)
    let mut in_block_comment = false;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if !in_block_comment && let Some((kind, name)) = parse_brace_symbol_header(trimmed) {
            let sym_idx = out.len();
            out.push(OutlineSymbol {
                name,
                kind,
                start_line: idx,
                end_line: idx,
                depth: brace_depth,
            });
            pending_symbol = Some((sym_idx, brace_depth));
        }

        let bytes = line.as_bytes();
        let mut i = 0_usize;
        while i < bytes.len() {
            if in_block_comment {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }

            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            }
            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                i += 1;
                let mut escaped = false;
                while i < bytes.len() {
                    if escaped {
                        escaped = false;
                    } else if bytes[i] == b'\\' {
                        escaped = true;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            if bytes[i] == b'\'' {
                i = skip_single_quote_or_lifetime(line, i);
                continue;
            }

            match bytes[i] {
                b';' => {
                    if let Some((_, expected_depth)) = pending_symbol
                        && brace_depth == expected_depth
                    {
                        pending_symbol = None;
                    }
                }
                b'{' => {
                    if let Some((sym_idx, expected_depth)) = pending_symbol
                        && brace_depth == expected_depth
                    {
                        open_stack.push((sym_idx, brace_depth));
                        pending_symbol = None;
                    }
                    brace_depth += 1;
                }
                b'}' => {
                    brace_depth = brace_depth.saturating_sub(1);
                    while let Some(&(sym_idx, target_depth)) = open_stack.last() {
                        if brace_depth <= target_depth {
                            open_stack.pop();
                            out[sym_idx].end_line = idx;
                        } else {
                            break;
                        }
                    }
                    if let Some((_, expected_depth)) = pending_symbol
                        && brace_depth < expected_depth
                    {
                        pending_symbol = None;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// Advances past a char literal (`'x'`, `'\n'`, `'\''`, `'\u{...}'`), single-quoted string
/// (`'hello'`), or Rust lifetime/label (`'a`, `'static`, `'_`) starting at byte index `start`.
fn skip_single_quote_or_lifetime(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() {
        return i;
    }
    if bytes[i] == b'\\' {
        i += 1;
        if i < bytes.len() {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        let limit = (start + 16).min(bytes.len());
        while i < limit {
            if bytes[i] == b'\'' {
                return i + 1;
            }
            if bytes[i] == b'\n' {
                return i;
            }
            i += 1;
        }
        return start + 1;
    }
    if bytes[i] == b'\'' {
        return i + 1;
    }
    if let Some(ch) = text[i..].chars().next() {
        let after_ch = i + ch.len_utf8();
        if ch != '\n' && bytes.get(after_ch) == Some(&b'\'') {
            return after_ch + 1;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut j = after_ch;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\'') {
                return j + 1;
            }
            // Rust lifetime or loop label (`'a`, `'static`, `'_`).
            return j;
        }
    }
    // Single-quoted string literal (e.g., JS/Python) closed on the same line.
    let mut j = i;
    let mut escaped = false;
    while j < bytes.len() {
        if bytes[j] == b'\n' {
            return i;
        }
        if escaped {
            escaped = false;
        } else if bytes[j] == b'\\' {
            escaped = true;
        } else if bytes[j] == b'\'' {
            return j + 1;
        }
        j += 1;
    }
    i
}

fn parse_brace_symbol_header(trimmed: &str) -> Option<(SymbolKind, String)> {
    let stripped = trimmed
        .strip_prefix("pub(crate) ")
        .or_else(|| trimmed.strip_prefix("pub "))
        .or_else(|| trimmed.strip_prefix("export "))
        .or_else(|| trimmed.strip_prefix("async "))
        .unwrap_or(trimmed);
    let stripped = stripped.strip_prefix("async ").unwrap_or(stripped);
    let stripped = stripped.strip_prefix("const ").unwrap_or(stripped);

    let (kind, rest) = if let Some(r) = stripped.strip_prefix("fn ") {
        (SymbolKind::Function, r)
    } else if let Some(r) = stripped.strip_prefix("function ") {
        (SymbolKind::Function, r)
    } else if let Some(r) = stripped.strip_prefix("func ") {
        (SymbolKind::Function, r)
    } else if let Some(r) = stripped.strip_prefix("struct ") {
        (SymbolKind::Struct, r)
    } else if let Some(r) = stripped.strip_prefix("enum ") {
        (SymbolKind::Struct, r)
    } else if let Some(r) = stripped.strip_prefix("class ") {
        (SymbolKind::Struct, r)
    } else if let Some(r) = stripped.strip_prefix("trait ") {
        (SymbolKind::Trait, r)
    } else if let Some(r) = stripped.strip_prefix("interface ") {
        (SymbolKind::Trait, r)
    } else if let Some(r) = stripped.strip_prefix("mod ") {
        (SymbolKind::Module, r)
    } else {
        let r = stripped.strip_prefix("impl ")?;
        (SymbolKind::Struct, r)
    };

    let name = rest
        .split(['(', '<', '{', ':', ';', ' '])
        .find(|part| !part.is_empty())?
        .trim();
    if name.is_empty() {
        return None;
    }
    Some((kind, name.to_owned()))
}

fn fill_section_end_lines(symbols: &mut [OutlineSymbol], total_lines: usize) {
    let last_line = total_lines.saturating_sub(1);
    for i in 0..symbols.len() {
        if symbols[i].kind != SymbolKind::Heading {
            continue;
        }
        let depth = symbols[i].depth;
        let mut end = last_line;
        for next in symbols.iter().skip(i + 1) {
            if next.kind == SymbolKind::Heading && next.depth <= depth {
                end = next.start_line.saturating_sub(1);
                break;
            }
        }
        symbols[i].end_line = end.max(symbols[i].start_line);
    }
}

/// Computes the breadcrumb hierarchy enclosing `line`.
#[must_use]
pub fn compute_breadcrumbs(symbols: &[OutlineSymbol], line: usize) -> Vec<BreadcrumbItem> {
    let mut crumbs: Vec<BreadcrumbItem> = symbols
        .iter()
        .filter(|s| s.start_line <= line && line <= s.end_line)
        .map(|s| BreadcrumbItem {
            label: s.name.clone(),
            kind: s.kind,
            line: s.start_line,
        })
        .collect();
    crumbs.sort_by_key(|c| c.line);
    crumbs
}

/// Computes pinned sticky-scroll headers for `top_visible_line` (up to `max_lines` scopes).
#[must_use]
pub fn compute_sticky_scopes(
    symbols: &[OutlineSymbol],
    top_visible_line: usize,
    max_lines: usize,
) -> Vec<BreadcrumbItem> {
    let mut scopes: Vec<BreadcrumbItem> = symbols
        .iter()
        .filter(|s| s.start_line < top_visible_line && top_visible_line <= s.end_line)
        .map(|s| BreadcrumbItem {
            label: s.name.clone(),
            kind: s.kind,
            line: s.start_line,
        })
        .collect();
    scopes.sort_by_key(|c| c.line);
    scopes.truncate(max_lines);
    scopes
}

/// Computes foldable regions (`{ ... }`, headings, `#region` markers) in `text`.
#[must_use]
pub fn compute_fold_ranges(text: &str, language: &str) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let lines: Vec<&str> = text.lines().collect();

    // 1. Section folds from outline headings.
    for sym in extract_outline(text, language) {
        if sym.end_line > sym.start_line {
            let kind = if sym.kind == SymbolKind::Heading {
                FoldKind::Section
            } else {
                FoldKind::Block
            };
            ranges.push(FoldRange {
                start_line: sym.start_line,
                end_line: sym.end_line,
                kind,
            });
        }
    }

    // 2. Explicit `#region` / `#endregion` markers.
    let mut region_stack = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("#region") {
            region_stack.push(idx);
        } else if lower.contains("#endregion")
            && let Some(start) = region_stack.pop()
            && idx > start
        {
            ranges.push(FoldRange {
                start_line: start,
                end_line: idx,
                kind: FoldKind::Region,
            });
        }
    }

    ranges.sort_by_key(|r| (r.start_line, r.end_line));
    ranges.dedup();
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_typst_headings_and_breadcrumbs() {
        let src = "= Chapter 1\nIntro\n== Section 1.1\nBody text\n= Chapter 2\nEnd\n";
        let outline = extract_outline(src, "typst");
        assert_eq!(outline.len(), 3);
        let crumbs = compute_breadcrumbs(&outline, 3);
        assert_eq!(crumbs.len(), 2);
        assert_eq!(crumbs[0].label, "Chapter 1");
        assert_eq!(crumbs[1].label, "Section 1.1");

        let sticky = compute_sticky_scopes(&outline, 3, 4);
        assert_eq!(sticky.len(), 2);
    }

    #[test]
    fn extracts_rust_symbols_and_regions() {
        let src = "// #region core\npub struct Editor {\n    x: i32,\n}\npub fn run() {\n    println!(\"hi\");\n}\n// #endregion\n";
        let outline = extract_outline(src, "rust");
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].name, "Editor");
        assert_eq!(outline[1].name, "run");

        let folds = compute_fold_ranges(src, "rust");
        assert!(folds.iter().any(|f| f.kind == FoldKind::Region));
        assert!(folds.iter().any(|f| f.kind == FoldKind::Block));
    }

    #[test]
    fn brace_outline_handles_multiline_signatures_strings_and_comments() {
        let src = concat!(
            "pub fn multiline<'a>(\n",
            "    x: &'a str,\n",
            ")\n",
            "{\n",
            "    // } fake close in line comment\n",
            "    /* } fake close\n",
            "       pub struct IgnoredInComment {\n",
            "    */\n",
            "    let s = \"}\";\n",
            "    let c = '}';\n",
            "}\n",
            "pub struct Unit;\n",
            "pub struct Real\n",
            "{\n",
            "    field: i32,\n",
            "}\n",
        );
        let outline = extract_outline(src, "rust");
        assert_eq!(outline.len(), 3);
        assert_eq!(outline[0].name, "multiline");
        assert_eq!(outline[0].start_line, 0);
        assert_eq!(outline[0].end_line, 10);
        assert_eq!(outline[1].name, "Unit");
        assert_eq!(outline[1].start_line, 11);
        assert_eq!(outline[1].end_line, 11);
        assert_eq!(outline[2].name, "Real");
        assert_eq!(outline[2].start_line, 12);
        assert_eq!(outline[2].end_line, 15);
    }
}
