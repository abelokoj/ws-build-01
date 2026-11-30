//! `.editorconfig` parser and hierarchical glob resolver.
//!
//! Implements the EditorConfig specification including `root = true` directory stopping,
//! section glob matching (`*`, `**`, `?`, `[seq]`, `[!seq]`, `{a,b}`, `{num1..num2}`),
//! `unset` overrides, and standard property inheritance defaults.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Indentation character style (`indent_style`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndentStyle {
    /// Hard tab characters (`\t`).
    Tab,
    /// ASCII spaces.
    Space,
}

/// Indentation width (`indent_size`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndentSize {
    /// Fixed number of columns per indentation level.
    Columns(u32),
    /// Match the effective `tab_width` (`indent_size = tab`).
    Tab,
}

/// Line ending sequence (`end_of_line`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndOfLine {
    /// Unix line feed (`\n`).
    Lf,
    /// Legacy Mac carriage return (`\r`).
    Cr,
    /// Windows carriage return + line feed (`\r\n`).
    CrLf,
}

/// Character encoding (`charset`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Charset {
    /// ISO-8859-1 / Latin-1.
    Latin1,
    /// UTF-8 without byte-order mark.
    Utf8,
    /// UTF-8 with byte-order mark.
    Utf8Bom,
    /// UTF-16 big-endian.
    Utf16Be,
    /// UTF-16 little-endian.
    Utf16Le,
}

/// Maximum line width guideline (`max_line_length`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaxLineLength {
    /// No column limit (`max_line_length = off`).
    Off,
    /// Soft wrap / ruler column limit.
    Columns(u32),
}

/// Resolved `.editorconfig` properties for a target file path.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EditorConfigProps {
    /// Indentation style (`tab` or `space`).
    pub indent_style: Option<IndentStyle>,
    /// Indentation size (`<u32>` or `tab`).
    pub indent_size: Option<IndentSize>,
    /// Visual column width of a hard tab character.
    pub tab_width: Option<u32>,
    /// Preferred line ending (`lf`, `cr`, or `crlf`).
    pub end_of_line: Option<EndOfLine>,
    /// Preferred text encoding (`utf-8`, `utf-8-bom`, `latin1`, `utf-16be`, `utf-16le`).
    pub charset: Option<Charset>,
    /// Whether trailing whitespace before newlines should be trimmed on save.
    pub trim_trailing_whitespace: Option<bool>,
    /// Whether files should end with a trailing newline on save.
    pub insert_final_newline: Option<bool>,
    /// Optional column ruler / maximum line length (`off` or `<u32>`).
    pub max_line_length: Option<MaxLineLength>,
    /// Any custom or language-specific properties preserved in deterministic key order.
    pub extra: BTreeMap<String, String>,
}

/// One `[glob]` section inside an `.editorconfig` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorConfigSection {
    /// Raw EditorConfig section glob pattern (without surrounding `[` and `]`).
    pub pattern: String,
    /// Lowercased key-value pairs declared in this section.
    pub properties: BTreeMap<String, String>,
}

/// Parsed representation of a single `.editorconfig` file and its containing directory.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EditorConfigFile {
    /// Directory containing this `.editorconfig` file.
    pub directory: PathBuf,
    /// Whether `root = true` was declared in the file preamble.
    pub is_root: bool,
    /// Ordered `[pattern]` sections as they appear from top to bottom.
    pub sections: Vec<EditorConfigSection>,
}

/// Parses an `.editorconfig` document located in `directory`.
#[must_use]
pub fn parse_editorconfig(directory: impl Into<PathBuf>, content: &str) -> EditorConfigFile {
    let source = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut file = EditorConfigFile {
        directory: directory.into(),
        is_root: false,
        sections: Vec::new(),
    };

    for raw_line in source.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
            let pattern = line[1..line.len() - 1].to_owned();
            file.sections.push(EditorConfigSection {
                pattern,
                properties: BTreeMap::new(),
            });
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim().to_owned();
        if key.is_empty() {
            continue;
        }

        if let Some(current_section) = file.sections.last_mut() {
            current_section.properties.insert(key, val);
        } else if key == "root" {
            file.is_root = val.eq_ignore_ascii_case("true");
        }
    }

    file
}

/// Resolves effective [`EditorConfigProps`] for `target_path` across a set of `.editorconfig` files.
///
/// Selects all configs whose [`EditorConfigFile::directory`] is an ancestor of `target_path`,
/// walks upward from deepest to shallowest stopping at the first `root = true` file, then
/// applies matching sections from shallowest to deepest and top to bottom.
#[must_use]
pub fn resolve_for_path(target_path: &Path, configs: &[EditorConfigFile]) -> EditorConfigProps {
    let target_norm = normalize_path_str(target_path);

    let mut applicable: Vec<(&EditorConfigFile, String, usize)> = configs
        .iter()
        .filter_map(|cfg| {
            let dir_norm = normalize_path_str(&cfg.directory);
            let rel = relative_to_ancestor(&target_norm, &dir_norm)?;
            let depth = path_depth(&dir_norm);
            Some((cfg, rel, depth))
        })
        .collect();

    // Sort deepest ancestor first so we can halt cleanly at the nearest `root = true`.
    applicable.sort_by_key(|a| std::cmp::Reverse(a.2));

    let mut chain = Vec::new();
    for entry in applicable {
        let stop = entry.0.is_root;
        chain.push(entry);
        if stop {
            break;
        }
    }

    // Apply from shallowest (root-most) down to deepest (closest to target file).
    chain.reverse();

    let mut props = EditorConfigProps::default();
    for (cfg, rel_path, _) in chain {
        for section in &cfg.sections {
            if matches_editorconfig_glob(&section.pattern, &rel_path) {
                apply_section_properties(&mut props, &section.properties);
            }
        }
    }

    // Standard EditorConfig post-resolution defaults.
    if props.tab_width.is_none()
        && let Some(IndentSize::Columns(cols)) = props.indent_size
    {
        props.tab_width = Some(cols);
    }
    if props.indent_size.is_none() && props.indent_style == Some(IndentStyle::Tab) {
        props.indent_size = Some(IndentSize::Tab);
    }

    props
}

fn apply_section_properties(props: &mut EditorConfigProps, entries: &BTreeMap<String, String>) {
    for (key, raw_val) in entries {
        let lower = raw_val.to_ascii_lowercase();
        let is_unset = lower == "unset";

        match key.as_str() {
            "indent_style" => {
                props.indent_style = if is_unset {
                    None
                } else {
                    match lower.as_str() {
                        "tab" => Some(IndentStyle::Tab),
                        "space" => Some(IndentStyle::Space),
                        _ => props.indent_style,
                    }
                };
            }
            "indent_size" => {
                props.indent_size = if is_unset {
                    None
                } else if lower == "tab" {
                    Some(IndentSize::Tab)
                } else if let Ok(n) = lower.parse::<u32>() {
                    if n > 0 {
                        Some(IndentSize::Columns(n))
                    } else {
                        props.indent_size
                    }
                } else {
                    props.indent_size
                };
            }
            "tab_width" => {
                props.tab_width = if is_unset {
                    None
                } else if let Ok(n) = lower.parse::<u32>() {
                    if n > 0 { Some(n) } else { props.tab_width }
                } else {
                    props.tab_width
                };
            }
            "end_of_line" => {
                props.end_of_line = if is_unset {
                    None
                } else {
                    match lower.as_str() {
                        "lf" => Some(EndOfLine::Lf),
                        "cr" => Some(EndOfLine::Cr),
                        "crlf" => Some(EndOfLine::CrLf),
                        _ => props.end_of_line,
                    }
                };
            }
            "charset" => {
                props.charset = if is_unset {
                    None
                } else {
                    match lower.as_str() {
                        "latin1" => Some(Charset::Latin1),
                        "utf-8" => Some(Charset::Utf8),
                        "utf-8-bom" => Some(Charset::Utf8Bom),
                        "utf-16be" => Some(Charset::Utf16Be),
                        "utf-16le" => Some(Charset::Utf16Le),
                        _ => props.charset,
                    }
                };
            }
            "trim_trailing_whitespace" => {
                props.trim_trailing_whitespace = if is_unset {
                    None
                } else {
                    parse_bool_prop(&lower).or(props.trim_trailing_whitespace)
                };
            }
            "insert_final_newline" => {
                props.insert_final_newline = if is_unset {
                    None
                } else {
                    parse_bool_prop(&lower).or(props.insert_final_newline)
                };
            }
            "max_line_length" => {
                props.max_line_length = if is_unset {
                    None
                } else if lower == "off" {
                    Some(MaxLineLength::Off)
                } else if let Ok(n) = lower.parse::<u32>() {
                    if n > 0 {
                        Some(MaxLineLength::Columns(n))
                    } else {
                        props.max_line_length
                    }
                } else {
                    props.max_line_length
                };
            }
            other => {
                if is_unset {
                    props.extra.remove(other);
                } else {
                    props.extra.insert(other.to_owned(), raw_val.clone());
                }
            }
        }
    }
}

fn parse_bool_prop(lower: &str) -> Option<bool> {
    match lower {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Maximum brace nesting depth permitted while compiling an EditorConfig glob pattern.
const MAX_GLOB_DEPTH: usize = 64;

/// Evaluates whether `rel_path` (forward-slash separated, relative to the `.editorconfig`
/// directory) matches an EditorConfig section glob `pattern`.
#[must_use]
pub fn matches_editorconfig_glob(pattern: &str, rel_path: &str) -> bool {
    let Some(regex_src) = compile_glob_to_regex(pattern) else {
        return false;
    };
    Regex::new(&regex_src).is_ok_and(|re| re.is_match(rel_path))
}

fn compile_glob_to_regex(pattern: &str) -> Option<String> {
    let has_slash = pattern.contains('/');
    let trimmed = pattern.strip_prefix('/').unwrap_or(pattern);

    let mut out = String::with_capacity(pattern.len().saturating_mul(2) + 16);
    out.push('^');
    if !has_slash {
        out.push_str("(?:.+/)?");
    }
    translate_glob_fragment(trimmed, 0, &mut out)?;
    out.push('$');
    Some(out)
}

fn translate_glob_fragment(fragment: &str, depth: usize, out: &mut String) -> Option<()> {
    if depth > MAX_GLOB_DEPTH {
        return None;
    }
    let chars: Vec<char> = fragment.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        match chars[i] {
            '\\' => {
                if i + 1 < chars.len() {
                    push_regex_escaped(chars[i + 1], out);
                    i += 2;
                } else {
                    out.push_str("\\\\");
                    i += 1;
                }
            }
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    i += 2;
                    while i < chars.len() && chars[i] == '*' {
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == '/' {
                        out.push_str("(?:.*/)?");
                        i += 1;
                    } else {
                        out.push_str(".*");
                    }
                } else {
                    out.push_str("[^/]*");
                    i += 1;
                }
            }
            '?' => {
                out.push_str("[^/]");
                i += 1;
            }
            '[' => {
                if let Some((class_regex, next_idx)) = parse_char_class(&chars, i) {
                    out.push_str(&class_regex);
                    i = next_idx;
                } else {
                    out.push_str("\\[");
                    i += 1;
                }
            }
            '{' => match parse_brace_group(&chars, i, depth)? {
                Some((brace_regex, next_idx)) => {
                    out.push_str(&brace_regex);
                    i = next_idx;
                }
                None => {
                    out.push_str("\\{");
                    i += 1;
                }
            },
            ch => {
                push_regex_escaped(ch, out);
                i += 1;
            }
        }
    }
    Some(())
}

fn parse_char_class(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start + 1;
    if i >= chars.len() {
        return None;
    }

    let mut negated = false;
    if chars[i] == '!' {
        negated = true;
        i += 1;
    }

    let mut body = String::new();
    let mut closed = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            body.push('\\');
            body.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == ']' && !body.is_empty() {
            closed = true;
            i += 1;
            break;
        }
        if ch == '/' {
            // EditorConfig character classes do not match path separators.
            i += 1;
            continue;
        }
        body.push(ch);
        i += 1;
    }

    if !closed {
        return None;
    }

    let compiled = if negated {
        format!("[^{body}/]")
    } else {
        format!("[{body}]")
    };
    Some((compiled, i))
}

fn parse_brace_group(
    chars: &[char],
    start: usize,
    recursion_depth: usize,
) -> Option<Option<(String, usize)>> {
    if recursion_depth >= MAX_GLOB_DEPTH {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut has_top_level_comma = false;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            if depth > 0 {
                current.push('\\');
                current.push(chars[i + 1]);
            }
            i += 2;
            continue;
        }

        if ch == '{' {
            if depth > 0 {
                current.push('{');
            }
            depth += 1;
            if recursion_depth.saturating_add(depth) > MAX_GLOB_DEPTH {
                return None;
            }
            i += 1;
            continue;
        }

        if ch == '}' {
            depth -= 1;
            if depth == 0 {
                parts.push(current);
                let end = i + 1;
                if has_top_level_comma {
                    let mut group = String::from("(?:");
                    for (idx, part) in parts.iter().enumerate() {
                        if idx > 0 {
                            group.push('|');
                        }
                        translate_glob_fragment(part, recursion_depth + 1, &mut group)?;
                    }
                    group.push(')');
                    return Some(Some((group, end)));
                }

                // Support EditorConfig numeric ranges `{num1..num2}`.
                if let Some(single) = parts.first()
                    && let Some(range_regex) = try_numeric_range(single)
                {
                    return Some(Some((range_regex, end)));
                }

                // No comma and not a numeric range: literal `{...}`.
                let mut literal = String::from("\\{");
                if let Some(single) = parts.first() {
                    translate_glob_fragment(single, recursion_depth + 1, &mut literal)?;
                }
                literal.push_str("\\}");
                return Some(Some((literal, end)));
            }
            current.push('}');
            i += 1;
            continue;
        }

        if ch == ',' && depth == 1 {
            has_top_level_comma = true;
            parts.push(std::mem::take(&mut current));
            i += 1;
            continue;
        }

        current.push(ch);
        i += 1;
    }

    Some(None)
}

fn try_numeric_range(inner: &str) -> Option<String> {
    let (lhs, rhs) = inner.split_once("..")?;
    let a: i64 = lhs.parse().ok()?;
    let b: i64 = rhs.parse().ok()?;
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    if hi.saturating_sub(lo) > 512 {
        return None;
    }
    let mut out = String::from("(?:");
    for (idx, n) in (lo..=hi).enumerate() {
        if idx > 0 {
            out.push('|');
        }
        out.push_str(&n.to_string());
    }
    out.push(')');
    Some(out)
}

fn push_regex_escaped(ch: char, out: &mut String) {
    if matches!(
        ch,
        '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' | '\\'
    ) {
        out.push('\\');
    }
    out.push(ch);
}

fn normalize_path_str(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    let is_abs = raw.starts_with('/');

    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        parts.push(segment);
    }

    let joined = parts.join("/");
    if is_abs { format!("/{joined}") } else { joined }
}

fn path_depth(norm: &str) -> usize {
    if norm.is_empty() || norm == "/" {
        0
    } else {
        norm.trim_matches('/').split('/').count()
    }
}

fn relative_to_ancestor(target: &str, ancestor_dir: &str) -> Option<String> {
    if ancestor_dir.is_empty() {
        return (!target.starts_with('/')).then(|| target.to_owned());
    }
    if ancestor_dir == "/" {
        return target.strip_prefix('/').map(ToOwned::to_owned);
    }

    let target_cmp = if cfg!(windows) {
        target.to_ascii_lowercase()
    } else {
        target.to_owned()
    };
    let dir_cmp = if cfg!(windows) {
        ancestor_dir.to_ascii_lowercase()
    } else {
        ancestor_dir.to_owned()
    };

    if !target_cmp.starts_with(&dir_cmp) {
        return None;
    }

    let rest = &target[ancestor_dir.len()..];
    rest.strip_prefix('/').map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_hierarchy_and_stops_at_root_true() {
        let outer = parse_editorconfig(
            "/workspace",
            r#"
            [*]
            indent_style = tab
            indent_size = 8
            max_line_length = 120
            "#,
        );

        let repo_root = parse_editorconfig(
            "/workspace/repo",
            r#"
            root = true

            [*]
            indent_style = space
            indent_size = 2
            end_of_line = lf
            charset = utf-8
            trim_trailing_whitespace = true
            insert_final_newline = true

            [*.{rs,toml}]
            indent_size = 4
            "#,
        );

        let sub_pkg = parse_editorconfig(
            "/workspace/repo/crates/app",
            r#"
            [src/**/*.rs]
            max_line_length = 100
            "#,
        );

        let props = resolve_for_path(
            Path::new("/workspace/repo/crates/app/src/ui/main.rs"),
            &[outer, repo_root, sub_pkg],
        );

        assert_eq!(props.indent_style, Some(IndentStyle::Space));
        assert_eq!(props.indent_size, Some(IndentSize::Columns(4)));
        assert_eq!(props.tab_width, Some(4));
        assert_eq!(props.end_of_line, Some(EndOfLine::Lf));
        assert_eq!(props.charset, Some(Charset::Utf8));
        assert_eq!(props.trim_trailing_whitespace, Some(true));
        assert_eq!(props.insert_final_newline, Some(true));
        // Must come from sub_pkg (100), not outer (120).
        assert_eq!(props.max_line_length, Some(MaxLineLength::Columns(100)));
    }

    #[test]
    fn root_true_blocks_outer_properties_from_leaking() {
        let outer = parse_editorconfig(
            "/workspace",
            r#"
            [*]
            max_line_length = 80
            "#,
        );
        let inner = parse_editorconfig(
            "/workspace/project",
            r#"
            root = true
            [*.rs]
            indent_size = 4
            "#,
        );

        let props = resolve_for_path(Path::new("/workspace/project/lib.rs"), &[outer, inner]);
        assert_eq!(props.indent_size, Some(IndentSize::Columns(4)));
        assert_eq!(props.max_line_length, None);
    }

    #[test]
    fn glob_supports_star_double_star_question_braces_and_unset() {
        assert!(matches_editorconfig_glob("*.{rs,toml}", "src/main.rs"));
        assert!(matches_editorconfig_glob("*.{rs,toml}", "Cargo.toml"));
        assert!(!matches_editorconfig_glob("*.{rs,toml}", "README.md"));
        assert!(matches_editorconfig_glob(
            "src/**/test_?.rs",
            "src/test_1.rs"
        ));
        assert!(matches_editorconfig_glob(
            "src/**/test_?.rs",
            "src/a/b/test_1.rs"
        ));
        assert!(!matches_editorconfig_glob(
            "src/*/test_?.rs",
            "src/a/b/test_1.rs"
        ));
        assert!(matches_editorconfig_glob("Makefile", "sub/Makefile"));
        assert!(!matches_editorconfig_glob("/Makefile", "sub/Makefile"));

        let cfg = parse_editorconfig(
            "/repo",
            r#"
            root = true
            [*]
            trim_trailing_whitespace = true
            [*.md]
            trim_trailing_whitespace = unset
            "#,
        );
        let md = resolve_for_path(Path::new("/repo/docs/README.md"), &[cfg]);
        assert_eq!(md.trim_trailing_whitespace, None);
    }

    #[test]
    fn glob_rejects_excessive_brace_nesting_without_stack_overflow() {
        let deep = format!("{}a,b{}", "{".repeat(128), "}".repeat(128));
        assert!(!matches_editorconfig_glob(&deep, "a"));
    }
}
