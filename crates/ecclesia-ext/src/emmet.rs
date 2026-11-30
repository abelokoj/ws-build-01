//! Native pure-Rust Emmet abbreviation expander.
//!
//! Supports element tag names, `#id`, `.class1.class2`, `[attr=val]`, `{text}`,
//! child (`>`), sibling (`+`), climb-up (`^`), parenthesized grouping (`(...)`),
//! multiplication (`*N`) with `$` / `$$` / `$@N` / `$@-` numbering, implicit `div`,
//! and HTML5 void elements.

use std::fmt::Write;

/// Maximum multiplication factor allowed on a single node to guard against memory exhaustion.
const MAX_MULTIPLY: usize = 256;

/// Maximum expanded output size in bytes to guard against exponential nested multiplication.
const MAX_EXPANDED_BYTES: usize = 128 * 1024;

/// Maximum nesting depth permitted during Emmet parsing and rendering.
const MAX_NESTING_DEPTH: usize = 64;

/// Maximum total rendering steps permitted during Emmet expansion.
const MAX_RENDER_STEPS: usize = 65_536;

/// HTML5 void elements that omit closing tags when they have no children or text.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

#[derive(Debug, Clone)]
struct EmmetAttr {
    name: String,
    value: Option<String>,
}

#[derive(Debug, Clone)]
enum NodeKind {
    Root,
    Group,
    Text(String),
    Element {
        tag: String,
        id: Option<String>,
        classes: Vec<String>,
        attrs: Vec<EmmetAttr>,
        text: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct EmmetNode {
    kind: NodeKind,
    repeat: usize,
    children: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
struct RepeatCounter {
    index: usize,
    total: usize,
}

/// Expands an Emmet abbreviation into HTML markup.
///
/// Returns `None` if `abbr` is empty, syntactically invalid, or exceeds safety limits.
///
/// # Examples
///
/// ```
/// use ecclesia_ext::emmet::expand_emmet;
///
/// let html = expand_emmet(".card>ul#nav>li.item*3>a{Item $}");
/// assert_eq!(
///     html.as_deref(),
///     Some(
///         r#"<div class="card"><ul id="nav"><li class="item"><a>Item 1</a></li><li class="item"><a>Item 2</a></li><li class="item"><a>Item 3</a></li></ul></div>"#
///     )
/// );
/// ```
#[must_use]
pub fn expand_emmet(abbr: &str) -> Option<String> {
    let trimmed = abbr.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut arena = vec![EmmetNode {
        kind: NodeKind::Root,
        repeat: 1,
        children: Vec::new(),
    }];

    let mut parser = Parser {
        src: trimmed,
        pos: 0,
        depth: 0,
    };

    parser.parse_sequence(&mut arena, 0, StopCondition::EndOfInput)?;
    if parser.pos != parser.src.len() {
        return None;
    }

    let mut out = String::with_capacity(trimmed.len().saturating_mul(2));
    let mut steps = 0usize;
    render_node(&arena, 0, None, 0, &mut steps, &mut out)?;
    Some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopCondition {
    EndOfInput,
    RightParen,
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek_byte(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.rest().chars().next()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn parse_sequence(
        &mut self,
        arena: &mut Vec<EmmetNode>,
        container_idx: usize,
        stop: StopCondition,
    ) -> Option<()> {
        let mut parent_stack = vec![container_idx];

        loop {
            let item_idx = if self.peek_byte() == Some(b'(') {
                self.parse_group(arena)?
            } else {
                self.parse_atom(arena)?
            };

            let current_parent = *parent_stack.last()?;
            arena[current_parent].children.push(item_idx);

            match self.peek_byte() {
                None => {
                    return match stop {
                        StopCondition::EndOfInput => Some(()),
                        StopCondition::RightParen => None,
                    };
                }
                Some(b')') => {
                    return match stop {
                        StopCondition::RightParen => Some(()),
                        StopCondition::EndOfInput => None,
                    };
                }
                Some(b'>') => {
                    if matches!(arena[item_idx].kind, NodeKind::Text(_)) {
                        return None;
                    }
                    if self.depth.saturating_add(parent_stack.len()) >= MAX_NESTING_DEPTH {
                        return None;
                    }
                    self.pos += 1;
                    parent_stack.push(item_idx);
                }
                Some(b'+') => {
                    self.pos += 1;
                }
                Some(b'^') => {
                    while self.peek_byte() == Some(b'^') {
                        self.pos += 1;
                        if parent_stack.len() > 1 {
                            parent_stack.pop();
                        }
                    }
                }
                Some(_) => return None,
            }
        }
    }

    fn parse_group(&mut self, arena: &mut Vec<EmmetNode>) -> Option<usize> {
        if self.peek_byte() != Some(b'(') || self.depth >= MAX_NESTING_DEPTH {
            return None;
        }
        self.pos += 1;
        self.depth += 1;

        let group_idx = arena.len();
        arena.push(EmmetNode {
            kind: NodeKind::Group,
            repeat: 1,
            children: Vec::new(),
        });

        let parsed = self.parse_sequence(arena, group_idx, StopCondition::RightParen);
        self.depth -= 1;
        parsed?;
        if self.peek_byte() != Some(b')') {
            return None;
        }
        self.pos += 1;

        let repeat = self.parse_optional_repeat()?;
        arena[group_idx].repeat = repeat;
        Some(group_idx)
    }

    fn parse_atom(&mut self, arena: &mut Vec<EmmetNode>) -> Option<usize> {
        let start_pos = self.pos;

        let tag = self.parse_tag_name();
        let mut id: Option<String> = None;
        let mut classes: Vec<String> = Vec::new();
        let mut attrs: Vec<EmmetAttr> = Vec::new();
        let mut text: Option<String> = None;

        loop {
            match self.peek_byte() {
                Some(b'#') => {
                    self.pos += 1;
                    let ident = self.parse_ident_token()?;
                    id = Some(ident);
                }
                Some(b'.') => {
                    self.pos += 1;
                    let cls = self.parse_ident_token()?;
                    classes.push(cls);
                }
                Some(b'[') => {
                    let parsed = self.parse_attr_list()?;
                    attrs.extend(parsed);
                }
                Some(b'{') => {
                    let content = self.parse_text_block()?;
                    match &mut text {
                        Some(existing) => existing.push_str(&content),
                        None => text = Some(content),
                    }
                }
                _ => break,
            }
        }

        if self.pos == start_pos {
            return None;
        }

        let repeat = self.parse_optional_repeat()?;

        let kind = if tag.is_none() && id.is_none() && classes.is_empty() && attrs.is_empty() {
            NodeKind::Text(text?)
        } else {
            NodeKind::Element {
                tag: tag.unwrap_or_else(|| "div".to_owned()),
                id,
                classes,
                attrs,
                text,
            }
        };

        let idx = arena.len();
        arena.push(EmmetNode {
            kind,
            repeat,
            children: Vec::new(),
        });
        Some(idx)
    }

    fn parse_tag_name(&mut self) -> Option<String> {
        let first = self.peek_byte()?;
        if !first.is_ascii_alphabetic() {
            return None;
        }
        let start = self.pos;
        while let Some(b) = self.peek_byte() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'$' | b'@') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Some(self.src[start..self.pos].to_owned())
    }

    fn parse_ident_token(&mut self) -> Option<String> {
        let start = self.pos;
        while let Some(b) = self.peek_byte() {
            if b == b'\\' {
                self.pos += 1;
                self.next_char()?;
            } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'$' | b'@') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        Some(self.src[start..self.pos].to_owned())
    }

    fn parse_attr_list(&mut self) -> Option<Vec<EmmetAttr>> {
        if self.peek_byte() != Some(b'[') {
            return None;
        }
        self.pos += 1;

        let mut attrs = Vec::new();
        loop {
            self.skip_ascii_whitespace();
            match self.peek_byte()? {
                b']' => {
                    self.pos += 1;
                    return Some(attrs);
                }
                _ => {
                    let name_start = self.pos;
                    while let Some(b) = self.peek_byte() {
                        if b.is_ascii_whitespace() || matches!(b, b'=' | b']') {
                            break;
                        }
                        self.pos += 1;
                    }
                    if self.pos == name_start {
                        return None;
                    }
                    let name = self.src[name_start..self.pos].to_owned();

                    let value = if self.peek_byte() == Some(b'=') {
                        self.pos += 1;
                        Some(self.parse_attr_value()?)
                    } else {
                        None
                    };

                    attrs.push(EmmetAttr { name, value });
                }
            }
        }
    }

    fn parse_attr_value(&mut self) -> Option<String> {
        match self.peek_byte()? {
            quote @ (b'"' | b'\'') => {
                self.pos += 1;
                let mut val = String::new();
                while let Some(ch) = self.next_char() {
                    if ch == '\\' {
                        let escaped = self.next_char()?;
                        val.push(escaped);
                    } else if u32::from(ch) == u32::from(quote) {
                        return Some(val);
                    } else {
                        val.push(ch);
                    }
                }
                None
            }
            _ => {
                let start = self.pos;
                while let Some(b) = self.peek_byte() {
                    if b.is_ascii_whitespace() || b == b']' {
                        break;
                    }
                    self.pos += 1;
                }
                Some(self.src[start..self.pos].to_owned())
            }
        }
    }

    fn parse_text_block(&mut self) -> Option<String> {
        if self.peek_byte() != Some(b'{') {
            return None;
        }
        self.pos += 1;

        let mut depth = 1usize;
        let mut out = String::new();
        while let Some(ch) = self.next_char() {
            match ch {
                '\\' => {
                    let escaped = self.next_char()?;
                    match escaped {
                        '{' | '}' => out.push(escaped),
                        '$' => {
                            out.push('\\');
                            out.push('$');
                        }
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    }
                }
                '{' => {
                    depth += 1;
                    out.push('{');
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(out);
                    }
                    out.push('}');
                }
                other => out.push(other),
            }
        }
        None
    }

    fn parse_optional_repeat(&mut self) -> Option<usize> {
        if self.peek_byte() != Some(b'*') {
            return Some(1);
        }
        self.pos += 1;
        let start = self.pos;
        while matches!(self.peek_byte(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        let count: usize = self.src[start..self.pos].parse().ok()?;
        if count == 0 || count > MAX_MULTIPLY {
            return None;
        }
        Some(count)
    }

    fn skip_ascii_whitespace(&mut self) {
        while matches!(self.peek_byte(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }
}

fn render_node(
    arena: &[EmmetNode],
    idx: usize,
    inherited: Option<RepeatCounter>,
    depth: usize,
    steps: &mut usize,
    out: &mut String,
) -> Option<()> {
    if depth > MAX_NESTING_DEPTH {
        return None;
    }
    let node = arena.get(idx)?;
    let iterations = node.repeat;

    for iter_idx in 1..=iterations {
        *steps = steps.saturating_add(1);
        if *steps > MAX_RENDER_STEPS || out.len() > MAX_EXPANDED_BYTES {
            return None;
        }

        let counter = if iterations > 1 {
            Some(RepeatCounter {
                index: iter_idx,
                total: iterations,
            })
        } else {
            inherited
        };

        match &node.kind {
            NodeKind::Root | NodeKind::Group => {
                for &child in &node.children {
                    render_node(arena, child, counter, depth + 1, steps, out)?;
                }
            }
            NodeKind::Text(content) => {
                out.push_str(&substitute_numbering(content, counter));
            }
            NodeKind::Element {
                tag,
                id,
                classes,
                attrs,
                text,
            } => {
                let tag_name = substitute_numbering(tag, counter);
                out.push('<');
                out.push_str(&tag_name);

                if let Some(id_val) = id {
                    let rendered = substitute_numbering(id_val, counter);
                    let _ = write!(out, r#" id="{rendered}""#);
                }

                if !classes.is_empty() {
                    out.push_str(r#" class=""#);
                    for (i, cls) in classes.iter().enumerate() {
                        if i > 0 {
                            out.push(' ');
                        }
                        out.push_str(&substitute_numbering(cls, counter));
                    }
                    out.push('"');
                }

                for attr in attrs {
                    let name = substitute_numbering(&attr.name, counter);
                    if let Some(val) = &attr.value {
                        let rendered = substitute_numbering(val, counter);
                        let _ = write!(out, r#" {name}="{rendered}""#);
                    } else {
                        let _ = write!(out, " {name}");
                    }
                }

                out.push('>');

                let is_void = VOID_ELEMENTS
                    .iter()
                    .any(|void_tag| void_tag.eq_ignore_ascii_case(&tag_name));
                let has_inner = text.is_some() || !node.children.is_empty();

                if let Some(text_content) = text {
                    out.push_str(&substitute_numbering(text_content, counter));
                }

                for &child in &node.children {
                    render_node(arena, child, counter, depth + 1, steps, out)?;
                }

                if !is_void || has_inner {
                    let _ = write!(out, "</{tag_name}>");
                }
            }
        }

        if out.len() > MAX_EXPANDED_BYTES {
            return None;
        }
    }

    Some(())
}

fn substitute_numbering(input: &str, counter: Option<RepeatCounter>) -> String {
    let ctx = counter.unwrap_or(RepeatCounter { index: 1, total: 1 });
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'$' {
            out.push('$');
            i += 2;
            continue;
        }

        if bytes[i] == b'$' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'$' {
                i += 1;
            }
            let width = i - start;

            let mut reverse = false;
            let mut base: usize = 1;
            if i < bytes.len() && bytes[i] == b'@' {
                let mut look = i + 1;
                if look < bytes.len() && bytes[look] == b'-' {
                    reverse = true;
                    look += 1;
                }
                let num_start = look;
                while look < bytes.len() && bytes[look].is_ascii_digit() {
                    look += 1;
                }
                if look > num_start {
                    if let Ok(parsed) = input[num_start..look].parse::<usize>() {
                        base = parsed;
                        i = look;
                    }
                } else if reverse {
                    i = look;
                }
            }

            let number = if reverse {
                base.saturating_add(ctx.total.saturating_sub(ctx.index))
            } else {
                base.saturating_add(ctx.index.saturating_sub(1))
            };

            let _ = write!(out, "{number:0width$}");
            continue;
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
    use super::*;

    #[test]
    fn expands_implicit_div_child_id_class_multiply_and_numbering() {
        let html = expand_emmet(".card>ul#nav>li.item*3>a{Item $}").unwrap();
        assert_eq!(
            html,
            r#"<div class="card"><ul id="nav"><li class="item"><a>Item 1</a></li><li class="item"><a>Item 2</a></li><li class="item"><a>Item 3</a></li></ul></div>"#
        );
    }

    #[test]
    fn expands_zero_padded_numbering_and_attributes() {
        let html = expand_emmet(r#"ul>li.row-$$[data-idx=$ role="listitem"]*3"#).unwrap();
        assert_eq!(
            html,
            r#"<ul><li class="row-01" data-idx="1" role="listitem"></li><li class="row-02" data-idx="2" role="listitem"></li><li class="row-03" data-idx="3" role="listitem"></li></ul>"#
        );
    }

    #[test]
    fn expands_siblings_climb_up_and_groups() {
        let html = expand_emmet("div>p+span^footer").unwrap();
        assert_eq!(html, "<div><p></p><span></span></div><footer></footer>");

        let deep = expand_emmet("div>ul>li^^p").unwrap();
        assert_eq!(deep, "<div><ul><li></li></ul></div><p></p>");

        let grouped = expand_emmet("(header>h1{Title})+(main>p{Body})").unwrap();
        assert_eq!(
            grouped,
            "<header><h1>Title</h1></header><main><p>Body</p></main>"
        );
    }

    #[test]
    fn handles_void_elements_and_rejects_invalid_input() {
        assert_eq!(
            expand_emmet("input[type=email required]").as_deref(),
            Some(r#"<input type="email" required>"#)
        );
        assert!(expand_emmet("").is_none());
        assert!(expand_emmet("div>").is_none());
        assert!(expand_emmet("li*0").is_none());
        assert!(expand_emmet("li*9999").is_none());
        assert!(expand_emmet("div[unclosed").is_none());
    }

    #[test]
    fn enforces_emmet_depth_and_step_limits() {
        let deep_groups = format!("{}a{}", "(".repeat(80), ")".repeat(80));
        assert!(expand_emmet(&deep_groups).is_none());

        let deep_children = vec!["div"; 80].join(">");
        assert!(expand_emmet(&deep_children).is_none());

        // Zero-byte exponential repetition must be stopped by MAX_RENDER_STEPS.
        assert!(expand_emmet("((({})*256)*256)*256").is_none());
    }
}
