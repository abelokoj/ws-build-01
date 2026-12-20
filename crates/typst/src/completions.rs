//! Offline instant Typst command autocomplete, signature help, documentation lookup,
//! and curated 12-template Tinymist / Typst Universe starter gallery.

/// Documentation and completion metadata for a built-in Typst command, rule, or math function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypstDocEntry {
    /// Canonical Typst command or function name (e.g. `"#set page"`, `"#figure"`, `"math.integral"`).
    pub name: &'static str,
    /// Logical category (`"Document"`, `"Structure"`, `"Text"`, `"Layout"`, `"Math"`, `"Styling"`).
    pub category: &'static str,
    /// Completion item kind (`"Rule"`, `"Keyword"`, `"Function"`, `"Math"`).
    pub kind: &'static str,
    /// Concise parameter signature for inline help and hover tooltips.
    pub signature: &'static str,
    /// Ready-to-insert Typst snippet text.
    pub insert_text: &'static str,
    /// One-line summary displayed in autocomplete menus.
    pub summary: &'static str,
    /// Detailed explanation displayed in hover tooltips and documentation drawers.
    pub details: &'static str,
    /// Idiomatic Typst example snippet.
    pub example: &'static str,
}

/// Curated catalog of 120+ built-in Typst commands, rules, layout primitives, math functions,
/// and color/styling helpers for instant zero-latency offline completion and hover docs.
const TYPST_COMMANDS: &[TypstDocEntry] = &[
    // =========================================================================
    // Document & Page Rules (24)
    // =========================================================================
    TypstDocEntry {
        name: "#set page",
        category: "Document",
        kind: "Rule",
        signature: "#set page(paper: str, width: auto, height: auto, margin: auto, columns: int, numbering: str, header: content, footer: content)",
        insert_text: "#set page(paper: \"a4\", margin: 2.5cm)",
        summary: "Configures page size, margins, columns, headers, footers, and page numbering.",
        details: "Applies a set rule to all subsequent pages. Supports standard paper sizes (\"a4\", \"us-letter\"), flipped landscape mode, automatic headers/footers, and custom page numbering patterns.",
        example: "#set page(paper: \"us-letter\", margin: (x: 2cm, y: 2.5cm), numbering: \"1 / 1\")",
    },
    TypstDocEntry {
        name: "#set text",
        category: "Document",
        kind: "Rule",
        signature: "#set text(font: str | array, size: length, fill: color, weight: str | int, lang: str, region: str)",
        insert_text: "#set text(font: \"New Computer Modern\", size: 11pt, lang: \"en\")",
        summary: "Sets default font family, size, color, weight, language, and OpenType features.",
        details: "Controls typographic defaults for all following text. Setting `lang` also selects proper hyphenation patterns, smart quotes, and localized supplement names.",
        example: "#set text(font: \"Linux Libertine\", size: 10.5pt, lang: \"en\")",
    },
    TypstDocEntry {
        name: "#set par",
        category: "Document",
        kind: "Rule",
        signature: "#set par(leading: length, spacing: length, justify: bool, first-line-indent: length, hanging-indent: length)",
        insert_text: "#set par(justify: true, leading: 0.65em)",
        summary: "Controls paragraph justification, line leading, spacing, and indentation.",
        details: "Configures block-level paragraph flow including line spacing (`leading`), inter-paragraph spacing (`spacing`), full justification, and academic first-line indents.",
        example: "#set par(justify: true, leading: 0.65em, first-line-indent: 1.5em)",
    },
    TypstDocEntry {
        name: "#set heading",
        category: "Document",
        kind: "Rule",
        signature: "#set heading(numbering: str | function, supplement: content, outlined: bool, bookmarked: auto | bool)",
        insert_text: "#set heading(numbering: \"1.1\")",
        summary: "Configures section heading numbering, cross-reference supplements, and outline inclusion.",
        details: "Enables automatic hierarchical numbering (such as `\"1.1\"` or `\"I.A.\"`), controls whether headings appear in `#outline()` and PDF bookmarks.",
        example: "#set heading(numbering: \"1.1\", supplement: [Section])",
    },
    TypstDocEntry {
        name: "#set list",
        category: "Document",
        kind: "Rule",
        signature: "#set list(tight: bool, marker: content | array, indent: length, body-indent: length, spacing: auto | length)",
        insert_text: "#set list(marker: ([•], [◦], [▪]), indent: 1em)",
        summary: "Styles bulleted lists including marker glyphs, indentation, and spacing.",
        details: "Customizes unordered list markers per nesting depth, indentation, and whether items use tight or loose vertical spacing.",
        example: "#set list(indent: 1.2em, marker: ([•], [--]))",
    },
    TypstDocEntry {
        name: "#set enum",
        category: "Document",
        kind: "Rule",
        signature: "#set enum(tight: bool, numbering: str | function, start: int, full: bool, indent: length)",
        insert_text: "#set enum(numbering: \"1.a)\")",
        summary: "Styles numbered lists, numbering formats, starting index, and nesting.",
        details: "Controls ordered list numbering strings (e.g. `\"1.\"`, `\"(a)\"`, `\"i.\"`), whether full hierarchical prefixes are shown (`full: true`), and indentation.",
        example: "#set enum(numbering: \"(a)\", indent: 1em)",
    },
    TypstDocEntry {
        name: "#set terms",
        category: "Document",
        kind: "Rule",
        signature: "#set terms(tight: bool, separator: content, indent: length, hanging-indent: length)",
        insert_text: "#set terms(separator: [: ], hanging-indent: 2em)",
        summary: "Configures term/definition list formatting, separators, and hanging indentation.",
        details: "Styles `/ Term: Description` lists by setting the separator between term and description as well as indentation.",
        example: "#set terms(separator: [ -- ], indent: 0.5em)",
    },
    TypstDocEntry {
        name: "#set table",
        category: "Document",
        kind: "Rule",
        signature: "#set table(columns: auto | int | array, align: alignment | function, fill: color | function, stroke: stroke | function, inset: length)",
        insert_text: "#set table(stroke: 0.5pt + gray, inset: 6pt)",
        summary: "Sets default borders, cell padding, fills, and alignment for all tables.",
        details: "Applies consistent styling to `#table(...)` elements, including zebra striping via `(x, y) => if calc.odd(y) { luma(245) }`.",
        example: "#set table(inset: 7pt, stroke: (x: none, y: 0.5pt + luma(200)))",
    },
    TypstDocEntry {
        name: "#set figure",
        category: "Document",
        kind: "Rule",
        signature: "#set figure(placement: none | auto | top | bottom, numbering: str | function, gap: length, supplement: auto | content)",
        insert_text: "#set figure(placement: auto, numbering: \"1\")",
        summary: "Configures floating placement, caption gap, numbering, and supplement for figures.",
        details: "Sets defaults for `#figure(...)` blocks, including top/bottom page floating (`placement: top`) and custom numbering schemes.",
        example: "#set figure(placement: top, gap: 0.8em)",
    },
    TypstDocEntry {
        name: "#set math.equation",
        category: "Document",
        kind: "Rule",
        signature: "#set math.equation(numbering: str | function, supplement: content, number-align: alignment)",
        insert_text: "#set math.equation(numbering: \"(1)\")",
        summary: "Enables equation numbering and configures cross-reference supplements.",
        details: "Numbers display equations automatically (e.g. `(1)`) so they can be labeled with `<eq:name>` and referenced via `@eq:name`.",
        example: "#set math.equation(numbering: \"(1)\", supplement: [Eq.])",
    },
    TypstDocEntry {
        name: "#set document",
        category: "Document",
        kind: "Rule",
        signature: "#set document(title: content | str, author: str | array, keywords: str | array, date: auto | datetime)",
        insert_text: "#set document(title: \"Document Title\", author: \"Author Name\")",
        summary: "Sets PDF and HTML document metadata (title, author, keywords, date).",
        details: "Populates PDF Info/XMP metadata properties and triggers Tinymist `onDocumentHasTitle` auto-export when a title is set.",
        example: "#set document(title: [Research Report], author: (\"A. Smith\", \"B. Doe\"))",
    },
    TypstDocEntry {
        name: "#set raw",
        category: "Document",
        kind: "Rule",
        signature: "#set raw(tab-size: int, align: alignment, theme: auto | str, syntaxes: str | array)",
        insert_text: "#set raw(tab-size: 4)",
        summary: "Configures syntax highlighting theme, tab width, and alignment for code blocks.",
        details: "Customizes inline backticks and fenced ` ```lang ` raw blocks across the document, including custom `.tmTheme` syntax themes.",
        example: "#set raw(tab-size: 2, theme: auto)",
    },
    TypstDocEntry {
        name: "#set quote",
        category: "Document",
        kind: "Rule",
        signature: "#set quote(block: bool, quotes: auto | bool, attribution: label | content)",
        insert_text: "#set quote(block: true)",
        summary: "Configures inline vs. block quotation rendering and quotation marks.",
        details: "Controls `#quote(...)` elements so block quotes indent cleanly and display optional attributions.",
        example: "#set quote(block: true, quotes: false)",
    },
    TypstDocEntry {
        name: "#set align",
        category: "Document",
        kind: "Rule",
        signature: "#set align(alignment)",
        insert_text: "#set align(center)",
        summary: "Sets default horizontal and/or vertical alignment for subsequent content.",
        details: "Accepts `left`, `center`, `right`, `top`, `horizon`, `bottom`, or combined 2D alignments such as `center + horizon`.",
        example: "#set align(center + horizon)",
    },
    TypstDocEntry {
        name: "#set block",
        category: "Document",
        kind: "Rule",
        signature: "#set block(width: auto | length, height: auto | length, breakable: bool, fill: color, stroke: stroke, inset: length, radius: length, spacing: length)",
        insert_text: "#set block(spacing: 1em, breakable: true)",
        summary: "Configures default spacing, borders, fills, and page-break behavior for blocks.",
        details: "Controls default layout properties for `#block(...)` containers including `above`, `below`, and `breakable`.",
        example: "#set block(above: 1.2em, below: 0.8em)",
    },
    TypstDocEntry {
        name: "#show",
        category: "Document",
        kind: "Rule",
        signature: "#show selector: replacement | (it => ...)",
        insert_text: "#show heading: it => { text(weight: \"bold\", it) }",
        summary: "Transforms or restyles elements matching a selector.",
        details: "Show rules intercept elements by function (`heading`, `raw`, `link`), string, regex, or label (`<note>`) and replace or wrap their rendered output.",
        example: "#show link: set text(fill: blue)",
    },
    TypstDocEntry {
        name: "#show: ...",
        category: "Document",
        kind: "Rule",
        signature: "#show: template.with(title: ..., authors: ...)",
        insert_text: "#show: doc => {\n  set page(paper: \"a4\")\n  doc\n}",
        summary: "Applies a whole-document show transformation or external template.",
        details: "Passes the remainder of the document into a template function. This is the idiomatic entry point for all Typst Universe paper and slide templates.",
        example: "#show: ieee.with(title: [My Paper], authors: ((name: \"Jane Doe\"),))",
    },
    TypstDocEntry {
        name: "#let",
        category: "Document",
        kind: "Keyword",
        signature: "#let name = value | #let fn(arg1, arg2: default) = body",
        insert_text: "#let name = value",
        summary: "Binds a variable or defines a reusable Typst function.",
        details: "Introduces immutable local bindings, helper functions with positional/named parameters, or content macros scoped to the current block or module.",
        example: "#let callout(body) = block(fill: luma(240), inset: 8pt, radius: 4pt, body)",
    },
    TypstDocEntry {
        name: "#import",
        category: "Document",
        kind: "Keyword",
        signature: "#import \"path.typ\": item1, item2 | #import \"@preview/pkg:0.1.0\": *",
        insert_text: "#import \"template.typ\": *",
        summary: "Imports variables, functions, and styles from a local file or package.",
        details: "Loads a local `.typ` module or `@preview`/`@local` Typst package and brings selected symbols (or `*`) into scope.",
        example: "#import \"@preview/cetz:0.3.2\": canvas, draw",
    },
    TypstDocEntry {
        name: "#include",
        category: "Document",
        kind: "Keyword",
        signature: "#include \"chapters/ch1.typ\"",
        insert_text: "#include \"chapter.typ\"",
        summary: "Evaluates another `.typ` file and inserts its rendered content inline.",
        details: "Ideal for splitting theses, books, and long reports into per-chapter files while preserving shared set/show rules from the main file.",
        example: "#include \"chapters/introduction.typ\"",
    },
    TypstDocEntry {
        name: "#context",
        category: "Document",
        kind: "Keyword",
        signature: "#context expr",
        insert_text: "#context counter(page).display()",
        summary: "Evaluates an expression with access to layout context, counters, state, and queries.",
        details: "Required in modern Typst whenever reading `counter.get()`, `state.get()`, `here()`, `query(...)`, `measure(...)`, or current `text` properties.",
        example: "#context [Page #counter(page).display() of #counter(page).final().first()]",
    },
    TypstDocEntry {
        name: "#if",
        category: "Document",
        kind: "Keyword",
        signature: "#if condition [then-body] else [else-body]",
        insert_text: "#if condition [ ... ] else [ ... ]",
        summary: "Conditionally evaluates content or code expressions.",
        details: "Supports `if ... else if ... else ...` in both code blocks `{ ... }` and markup blocks `[ ... ]`.",
        example: "#if sys.inputs.at(\"draft\", default: \"false\") == \"true\" [DRAFT]",
    },
    TypstDocEntry {
        name: "#for",
        category: "Document",
        kind: "Keyword",
        signature: "#for item in iterable [body]",
        insert_text: "#for item in items [\n  - #item\n]",
        summary: "Iterates over arrays, dictionaries, strings, or ranges to generate content.",
        details: "Repeats its body for each element, joining content iterations automatically in document order.",
        example: "#for i in range(1, 4) [Item #i\\ ]",
    },
    TypstDocEntry {
        name: "#while",
        category: "Document",
        kind: "Keyword",
        signature: "#while condition { body }",
        insert_text: "#while cond {\n  \n}",
        summary: "Loops while a boolean condition remains true.",
        details: "Evaluates its body repeatedly until `condition` becomes false or `break` is executed.",
        example: "#let n = 0; #while n < 3 { n += 1; [#n ] }",
    },
    // =========================================================================
    // Structure & References (18)
    // =========================================================================
    TypstDocEntry {
        name: "#outline",
        category: "Structure",
        kind: "Function",
        signature: "#outline(title: auto | content, target: selector, depth: int, indent: auto | length)",
        insert_text: "#outline(indent: auto)",
        summary: "Generates a table of contents, list of figures, or list of tables.",
        details: "Collects headings by default, or any locatable element such as `figure.where(kind: image)` or `figure.where(kind: table)`.",
        example: "#outline(title: [Contents], depth: 3, indent: auto)",
    },
    TypstDocEntry {
        name: "#figure",
        category: "Structure",
        kind: "Function",
        signature: "#figure(body, caption: content, kind: auto | str | function, supplement: auto | content, placement: none | auto | top | bottom)",
        insert_text: "#figure(\n  image(\"diagram.png\", width: 80%),\n  caption: [Caption text],\n) <fig:label>",
        summary: "Wraps an image, table, or code block with a numbered caption and label.",
        details: "Automatically infers kind (`image`, `table`, `raw`), tracks numbering counters, and integrates with `#outline` and `@fig:...` cross-references.",
        example: "#figure(rect(width: 4cm, height: 2cm), caption: [Sample box]) <fig:box>",
    },
    TypstDocEntry {
        name: "#table",
        category: "Structure",
        kind: "Function",
        signature: "#table(columns: int | array, rows: auto | array, align: alignment, fill: color, stroke: stroke, inset: length, ..cells)",
        insert_text: "#table(\n  columns: (auto, 1fr),\n  table.header([Key], [Value]),\n  [A], [1],\n)",
        summary: "Creates a structured table with headers, spanning cells, and flexible column tracks.",
        details: "Supports `table.header(...)`, `table.footer(...)`, `table.cell(colspan: 2, rowspan: 2)`, `table.hline()`, and `table.vline()`.",
        example: "#table(columns: 2, [*Metric*], [*Score*], [Precision], [98.4%])",
    },
    TypstDocEntry {
        name: "#grid",
        category: "Structure",
        kind: "Function",
        signature: "#grid(columns: int | array, rows: auto | array, gutter: length, column-gutter: length, row-gutter: length, ..cells)",
        insert_text: "#grid(\n  columns: (1fr, 1fr),\n  gutter: 12pt,\n  [Left], [Right],\n)",
        summary: "Arranges arbitrary content in a 2D CSS-grid-like layout without table semantics.",
        details: "Unlike `#table`, `#grid` is purely for visual layout (side-by-side figures, dashboards, CV columns) and defaults to no strokes or insets.",
        example: "#grid(columns: (1fr, 1fr), gutter: 1em, [Column A], [Column B])",
    },
    TypstDocEntry {
        name: "#bibliography",
        category: "Structure",
        kind: "Function",
        signature: "#bibliography(sources: str | array, title: auto | content, full: bool, style: str)",
        insert_text: "#bibliography(\"refs.bib\", style: \"ieee\")",
        summary: "Loads a BibTeX (`.bib`) or Hayagriva (`.yml`) file and renders the reference list.",
        details: "Supports 100+ built-in CSL citation styles (`\"ieee\"`, `\"apa\"`, `\"chicago-author-date\"`, `\"mla\"`, `\"springer-lecture-notes-in-computer-science\"`) as well as custom `.csl` files.",
        example: "#bibliography(\"references.bib\", title: [References], style: \"apa\")",
    },
    TypstDocEntry {
        name: "#cite",
        category: "Structure",
        kind: "Function",
        signature: "#cite(key: label, supplement: content, form: \"normal\" | \"prose\" | \"full\" | \"author\" | \"year\", style: auto | str)",
        insert_text: "#cite(<key>)",
        summary: "Inserts a formatted citation from the active bibliography.",
        details: "Alternative to `@key` shorthand when you need explicit citation forms such as `form: \"prose\"` or a custom page supplement.",
        example: "#cite(<knuth1984>, form: \"prose\", supplement: [p. 42])",
    },
    TypstDocEntry {
        name: "#ref",
        category: "Structure",
        kind: "Function",
        signature: "#ref(target: label, supplement: auto | content, form: \"normal\" | \"page\")",
        insert_text: "#ref(<label>)",
        summary: "Creates a hyperlinked cross-reference to a labeled heading, figure, equation, or citation.",
        details: "Function equivalent of `@label`. Supports custom supplements (e.g. `supplement: [Section]`) and page-number references (`form: \"page\"`).",
        example: "See #ref(<sec:intro>, supplement: [Chapter]).",
    },
    TypstDocEntry {
        name: "#link",
        category: "Structure",
        kind: "Function",
        signature: "#link(dest: str | label | location, body: content)",
        insert_text: "#link(\"https://typst.app\")[Typst]",
        summary: "Creates an external URL hyperlink or internal document link.",
        details: "Links to `https://...`, `mailto:...`, an internal `<label>`, or a `location` dictionary with page coordinates.",
        example: "#link(\"https://typst.app/docs\")[Typst Documentation]",
    },
    TypstDocEntry {
        name: "#footnote",
        category: "Structure",
        kind: "Function",
        signature: "#footnote(body: content | label, numbering: str | function)",
        insert_text: "#footnote[Footnote text.]",
        summary: "Inserts an automatically numbered footnote at the bottom of the page.",
        details: "Accepts inline content or a `<label>` to reference an existing footnote without duplicating its text.",
        example: "Typst compiles incrementally.#footnote[Usually in milliseconds.]",
    },
    TypstDocEntry {
        name: "#heading",
        category: "Structure",
        kind: "Function",
        signature: "#heading(level: int, depth: int, numbering: str | none, outlined: bool, body)",
        insert_text: "#heading(level: 1)[Section Title]",
        summary: "Creates a section heading programmatically.",
        details: "Function form of `= Title`, useful when setting `outlined: false`, `numbering: none`, or computing heading depth dynamically.",
        example: "#heading(level: 1, numbering: none, outlined: false)[Abstract]",
    },
    TypstDocEntry {
        name: "#pagebreak",
        category: "Structure",
        kind: "Function",
        signature: "#pagebreak(weak: bool, to: none | \"even\" | \"odd\")",
        insert_text: "#pagebreak(weak: true)",
        summary: "Forces a break to the next page (or next odd/even page).",
        details: "When `weak: true`, avoids creating a blank page if the cursor is already at the top of a fresh page.",
        example: "#pagebreak(weak: true, to: \"odd\")",
    },
    TypstDocEntry {
        name: "#colbreak",
        category: "Structure",
        kind: "Function",
        signature: "#colbreak(weak: bool)",
        insert_text: "#colbreak()",
        summary: "Forces a break to the next column inside a multi-column layout.",
        details: "Advances flow to the next column in `#page(columns: 2)` or `#columns(2)[...]`, falling back to a page break on the last column.",
        example: "#colbreak(weak: true)",
    },
    TypstDocEntry {
        name: "#numbering",
        category: "Structure",
        kind: "Function",
        signature: "#numbering(pattern: str | function, ..numbers)",
        insert_text: "#numbering(\"1.1\", 2, 3)",
        summary: "Formats one or more integers according to a Typst numbering pattern.",
        details: "Supports Arabic (`1`), letters (`a`, `A`), Roman numerals (`i`, `I`), circled numbers, and custom formatting functions.",
        example: "#numbering(\"I.a)\", 2, 3)",
    },
    TypstDocEntry {
        name: "#counter",
        category: "Structure",
        kind: "Function",
        signature: "#counter(key: str | label | selector | function)",
        insert_text: "#counter(page).display()",
        summary: "Accesses or updates a document counter (pages, headings, figures, or custom keys).",
        details: "Provides `.step()`, `.update(n)`, `.get()`, `.final()`, and `.display(pattern)` inside `#context` blocks.",
        example: "#let theorem = counter(\"theorem\"); #theorem.step()",
    },
    TypstDocEntry {
        name: "#state",
        category: "Structure",
        kind: "Function",
        signature: "#state(key: str, init: any)",
        insert_text: "#let s = state(\"key\", 0)",
        summary: "Manages arbitrary stateful values flowing across document layout order.",
        details: "Unlike `#counter`, `#state` holds any Typst value (dictionaries, arrays, strings, colors) with `.update(...)`, `.get()`, and `.final()`.",
        example: "#let section-note = state(\"note\", none); #section-note.update([Draft])",
    },
    TypstDocEntry {
        name: "#query",
        category: "Structure",
        kind: "Function",
        signature: "#query(target: selector)",
        insert_text: "#context query(heading.where(level: 1))",
        summary: "Queries all locatable elements matching a selector across the entire document.",
        details: "Used inside `#context` to build running headers, custom indices, word-list summaries, or CLI `typst query` metadata exports.",
        example: "#context query(selector(heading).before(here())).last().body",
    },
    TypstDocEntry {
        name: "#metadata",
        category: "Structure",
        kind: "Function",
        signature: "#metadata(value: any)",
        insert_text: "#metadata((version: \"1.0\")) <meta>",
        summary: "Embeds invisible structured data into the document for `#query` and `typst query`.",
        details: "Produces zero visual output while attaching arbitrary JSON/YAML-serializable data to a document location and optional `<label>`.",
        example: "#metadata((status: \"final\", revision: 3)) <doc-meta>",
    },
    TypstDocEntry {
        name: "#lorem",
        category: "Structure",
        kind: "Function",
        signature: "#lorem(words: int)",
        insert_text: "#lorem(40)",
        summary: "Generates placeholder Lorem Ipsum text of the specified word count.",
        details: "Useful for rapidly testing page grids, margins, typography, and multi-column template layouts.",
        example: "#lorem(60)",
    },
    // =========================================================================
    // Text & Formatting (16)
    // =========================================================================
    TypstDocEntry {
        name: "#emph",
        category: "Text",
        kind: "Function",
        signature: "#emph(body: content)",
        insert_text: "#emph[emphasized]",
        summary: "Emphasizes content by toggling italic styling.",
        details: "Function equivalent of `_emphasized_`. Nested `#emph` toggles back to upright text per typographic convention.",
        example: "#emph[This phrase is italicized.]",
    },
    TypstDocEntry {
        name: "#strong",
        category: "Text",
        kind: "Function",
        signature: "#strong(delta: int, body: content)",
        insert_text: "#strong[bold text]",
        summary: "Applies strong emphasis by increasing font weight.",
        details: "Function equivalent of `*bold*`. Default weight delta is `+300` (e.g. regular 400 to bold 700).",
        example: "#strong[Important notice]",
    },
    TypstDocEntry {
        name: "#underline",
        category: "Text",
        kind: "Function",
        signature: "#underline(stroke: auto | stroke, offset: auto | length, extent: length, evade: bool, body)",
        insert_text: "#underline[underlined]",
        summary: "Draws a customizable underline beneath text.",
        details: "Evades glyph descenders by default (`evade: true`) and accepts custom stroke colors, thicknesses, and dash patterns.",
        example: "#underline(stroke: 1pt + blue, offset: 2pt)[Key term]",
    },
    TypstDocEntry {
        name: "#strike",
        category: "Text",
        kind: "Function",
        signature: "#strike(stroke: auto | stroke, offset: auto | length, extent: length, body)",
        insert_text: "#strike[deleted text]",
        summary: "Strikes through text with a horizontal line.",
        details: "Supports custom stroke colors and thickness for editorial redlines and revision tracking.",
        example: "#strike(stroke: 1pt + red)[Deprecated approach]",
    },
    TypstDocEntry {
        name: "#overline",
        category: "Text",
        kind: "Function",
        signature: "#overline(stroke: auto | stroke, offset: auto | length, extent: length, evade: bool, body)",
        insert_text: "#overline[overlined]",
        summary: "Draws a horizontal line above text.",
        details: "Useful for textual annotations, repeating decimals, and logical negation in prose.",
        example: "#overline[A + B]",
    },
    TypstDocEntry {
        name: "#highlight",
        category: "Text",
        kind: "Function",
        signature: "#highlight(fill: color, stroke: stroke, top-edge: str, bottom-edge: str, radius: length, body)",
        insert_text: "#highlight(fill: yellow.lighten(40%))[highlighted]",
        summary: "Highlights inline text with a colored background.",
        details: "Supports rounded corners, borders, and arbitrary fill colors without disrupting line wrapping.",
        example: "#highlight(fill: rgb(\"#fff3a3\"), radius: 2pt)[Important finding]",
    },
    TypstDocEntry {
        name: "#smallcaps",
        category: "Text",
        kind: "Function",
        signature: "#smallcaps(all: bool, body: content)",
        insert_text: "#smallcaps[Small Caps]",
        summary: "Renders text in OpenType small capitals.",
        details: "Activates the font's `smcp` feature (and `c2sc` when `all: true`), ideal for acronyms, author names, and book running headers.",
        example: "#smallcaps[Typst & Tinymist]",
    },
    TypstDocEntry {
        name: "#sub",
        category: "Text",
        kind: "Function",
        signature: "#sub(typographic: bool, baseline: auto | length, size: auto | length, body)",
        insert_text: "#sub[2]",
        summary: "Renders inline subscript text (such as chemical formulas).",
        details: "Uses true OpenType subscript glyphs when available and falls back to scaled lowered text.",
        example: "H#sub[2]O and CO#sub[2]",
    },
    TypstDocEntry {
        name: "#super",
        category: "Text",
        kind: "Function",
        signature: "#super(typographic: bool, baseline: auto | length, size: auto | length, body)",
        insert_text: "#super[th]",
        summary: "Renders inline superscript text (such as ordinals and exponents).",
        details: "Uses native OpenType superscripts when available and falls back to scaled raised text.",
        example: "1#super[st] edition, 10#super[6]",
    },
    TypstDocEntry {
        name: "#raw",
        category: "Text",
        kind: "Function",
        signature: "#raw(text: str, block: bool, lang: none | str, align: alignment, tab-size: int)",
        insert_text: "#raw(\"fn main() {}\", lang: \"rust\", block: true)",
        summary: "Displays verbatim source code with optional syntax highlighting.",
        details: "Programmatic equivalent of backtick spans and fenced code blocks; pairs cleanly with `#read(\"file.rs\")` to embed external source files.",
        example: "#raw(read(\"main.rs\"), lang: \"rust\", block: true)",
    },
    TypstDocEntry {
        name: "#upper",
        category: "Text",
        kind: "Function",
        signature: "#upper(text: str | content)",
        insert_text: "#upper[uppercase text]",
        summary: "Converts a string or content block to Unicode uppercase.",
        details: "Applies full Unicode case mapping while preserving formatting nested inside content.",
        example: "#upper[chapter one]",
    },
    TypstDocEntry {
        name: "#lower",
        category: "Text",
        kind: "Function",
        signature: "#lower(text: str | content)",
        insert_text: "#lower[LOWERCASE TEXT]",
        summary: "Converts a string or content block to Unicode lowercase.",
        details: "Applies full Unicode case folding to strings and styled content blocks.",
        example: "#lower[ALL CAPS TITLE]",
    },
    TypstDocEntry {
        name: "#text",
        category: "Text",
        kind: "Function",
        signature: "#text(font: str, size: length, fill: color, weight: str | int, style: str, tracking: length, body)",
        insert_text: "#text(fill: navy, weight: \"semibold\")[Styled text]",
        summary: "Applies inline typographic styling to a specific span of content.",
        details: "Overrides font, size, color, weight, italic/oblique style, letter spacing (`tracking`), and OpenType features locally.",
        example: "#text(size: 14pt, weight: \"bold\", fill: rgb(\"#1e3a8a\"))[Ecclesia]",
    },
    TypstDocEntry {
        name: "#linebreak",
        category: "Text",
        kind: "Function",
        signature: "#linebreak(justify: bool)",
        insert_text: "#linebreak()",
        summary: "Inserts a forced line break within the current paragraph.",
        details: "Function equivalent of trailing `\\`. Set `justify: true` to stretch the broken line across the column width.",
        example: "First line #linebreak() Second line",
    },
    TypstDocEntry {
        name: "#parbreak",
        category: "Text",
        kind: "Function",
        signature: "#parbreak()",
        insert_text: "#parbreak()",
        summary: "Explicitly terminates the current paragraph and starts a new one.",
        details: "Equivalent to a blank line in markup mode; useful inside functions or `#for` loops.",
        example: "Paragraph one. #parbreak() Paragraph two.",
    },
    TypstDocEntry {
        name: "#smartquote",
        category: "Text",
        kind: "Function",
        signature: "#smartquote(double: bool, enabled: bool, alternative: bool, quotes: auto | dict)",
        insert_text: "#set smartquote(enabled: true)",
        summary: "Controls locale-aware typographic curly quotation marks.",
        details: "Automatically adapts quotes to `#set text(lang: ...)` (e.g. English `“...”`, German `„...”`, French `« ... »`).",
        example: "#set smartquote(quotes: (double: (\"«\", \"»\")))",
    },
    // =========================================================================
    // Layout & Geometry (23)
    // =========================================================================
    TypstDocEntry {
        name: "#align",
        category: "Layout",
        kind: "Function",
        signature: "#align(alignment, body)",
        insert_text: "#align(center)[Centered content]",
        summary: "Aligns its body horizontally and/or vertically within its parent container.",
        details: "Combines horizontal (`left`, `center`, `right`, `start`, `end`) and vertical (`top`, `horizon`, `bottom`) alignments via `+`.",
        example: "#align(right)[Date: #datetime.today().display()]",
    },
    TypstDocEntry {
        name: "#block",
        category: "Layout",
        kind: "Function",
        signature: "#block(width: auto | length, height: auto | length, breakable: bool, fill: color, stroke: stroke, inset: length, radius: length, body)",
        insert_text: "#block(fill: luma(245), inset: 10pt, radius: 4pt)[Block content]",
        summary: "Creates a block-level container with optional fill, border, padding, and page-break control.",
        details: "Use `breakable: false` to keep a callout, theorem, or code listing together on a single page.",
        example: "#block(breakable: false, stroke: (left: 3pt + blue), inset: (left: 10pt, y: 6pt))[Note]",
    },
    TypstDocEntry {
        name: "#box",
        category: "Layout",
        kind: "Function",
        signature: "#box(width: auto | length, height: auto | length, baseline: length, fill: color, stroke: stroke, inset: length, radius: length, body)",
        insert_text: "#box(fill: luma(235), inset: (x: 4pt, y: 2pt), radius: 3pt)[badge]",
        summary: "Creates an inline-level container that flows inside a line of text.",
        details: "Ideal for inline badges, keyboard shortcuts, icons, and baseline-aligned inline elements.",
        example: "Press #box(stroke: 0.5pt, inset: 2pt, radius: 2pt)[Ctrl+K]",
    },
    TypstDocEntry {
        name: "#columns",
        category: "Layout",
        kind: "Function",
        signature: "#columns(count: int, gutter: length, body)",
        insert_text: "#columns(2, gutter: 12pt)[\n  \n]",
        summary: "Flows content across multiple balanced or sequential columns.",
        details: "Splits an arbitrary region of a page into `count` columns without changing the global `#set page(columns: ...)` setting.",
        example: "#columns(2, gutter: 14pt)[#lorem(80)]",
    },
    TypstDocEntry {
        name: "#stack",
        category: "Layout",
        kind: "Function",
        signature: "#stack(dir: ttb | btt | ltr | rtl, spacing: length, ..children)",
        insert_text: "#stack(dir: ltr, spacing: 8pt, [A], [B], [C])",
        summary: "Arranges items linearly along a vertical or horizontal axis with fixed spacing.",
        details: "Accepts direction (`ttb`, `btt`, `ltr`, `rtl`), uniform `spacing`, and flexible `#h(1fr)` / `#v(1fr)` spacers.",
        example: "#stack(dir: ttb, spacing: 6pt, [*Title*], [Subtitle])",
    },
    TypstDocEntry {
        name: "#pad",
        category: "Layout",
        kind: "Function",
        signature: "#pad(left: length, top: length, right: length, bottom: length, x: length, y: length, rest: length, body)",
        insert_text: "#pad(x: 1em, y: 0.5em)[Padded content]",
        summary: "Adds outer spacing around an element.",
        details: "Accepts per-side lengths (`left`, `right`, `top`, `bottom`), axis shorthands (`x`, `y`), or uniform padding (`rest`).",
        example: "#pad(left: 1.5em)[Indented quotation]",
    },
    TypstDocEntry {
        name: "#h",
        category: "Layout",
        kind: "Function",
        signature: "#h(amount: relative | fraction, weak: bool)",
        insert_text: "#h(1fr)",
        summary: "Inserts horizontal whitespace or flexible fractional spacing.",
        details: "Use `#h(1fr)` to push subsequent content on the same line to the right margin.",
        example: "Left text #h(1fr) Right text",
    },
    TypstDocEntry {
        name: "#v",
        category: "Layout",
        kind: "Function",
        signature: "#v(amount: relative | fraction, weak: bool)",
        insert_text: "#v(1em)",
        summary: "Inserts vertical whitespace or flexible vertical spacing.",
        details: "When `weak: true`, collapses adjacent vertical spacing and disappears at page boundaries.",
        example: "#v(1.5em, weak: true)",
    },
    TypstDocEntry {
        name: "#place",
        category: "Layout",
        kind: "Function",
        signature: "#place(alignment, scope: \"column\" | \"parent\", float: bool, dx: length, dy: length, body)",
        insert_text: "#place(top + right, dx: -1cm, dy: 1cm)[Watermark]",
        summary: "Positions content absolutely or as a page/column float out of normal flow.",
        details: "Supports `scope: \"parent\"` for full-width spanning banners in two-column papers and `float: true` for floating figures.",
        example: "#place(top + center, scope: \"parent\", float: true)[Full-Width Banner]",
    },
    TypstDocEntry {
        name: "#move",
        category: "Layout",
        kind: "Function",
        signature: "#move(dx: length, dy: length, body)",
        insert_text: "#move(dx: 4pt, dy: -2pt)[Shifted]",
        summary: "Visually translates content without altering its reserved layout box.",
        details: "Useful for optical micro-adjustments of logos, superscripts, and decorative ornaments.",
        example: "#move(dy: -1pt)[↑]",
    },
    TypstDocEntry {
        name: "#rotate",
        category: "Layout",
        kind: "Function",
        signature: "#rotate(angle: angle, origin: alignment, reflow: bool, body)",
        insert_text: "#rotate(-90deg, reflow: true)[Vertical Label]",
        summary: "Rotates content by an angle (`deg` or `rad`), optionally reflowing its bounding box.",
        details: "Set `reflow: true` when rotating table headers or vertical axis labels so surrounding elements adapt to the rotated bounds.",
        example: "#rotate(45deg, reflow: true)[DRAFT]",
    },
    TypstDocEntry {
        name: "#scale",
        category: "Layout",
        kind: "Function",
        signature: "#scale(factor: ratio, x: ratio, y: ratio, origin: alignment, reflow: bool, body)",
        insert_text: "#scale(80%, reflow: true)[Scaled]",
        summary: "Scales content uniformly or independently along X and Y axes.",
        details: "Use `reflow: true` so the scaled dimensions affect surrounding page layout.",
        example: "#scale(x: 120%, y: 100%, reflow: true)[Expanded]",
    },
    TypstDocEntry {
        name: "#hide",
        category: "Layout",
        kind: "Function",
        signature: "#hide(body: content)",
        insert_text: "#hide[phantom space]",
        summary: "Hides content visually while preserving its exact layout dimensions.",
        details: "Analogous to LaTeX `\\phantom{...}`; useful for aligning equations, slides, and step-by-step reveals.",
        example: "A #hide[hidden gap] B",
    },
    TypstDocEntry {
        name: "#measure",
        category: "Layout",
        kind: "Function",
        signature: "#context measure(content, width: auto | length, height: auto | length)",
        insert_text: "#context { let size = measure([Hello]); size.width }",
        summary: "Measures the laid-out `(width, height)` of content in the current context.",
        details: "Must be called inside `#context`. Returns a dictionary `(width: length, height: length)`.",
        example: "#context { let m = measure([Title]); rect(width: m.width + 8pt)[Title] }",
    },
    TypstDocEntry {
        name: "#layout",
        category: "Layout",
        kind: "Function",
        signature: "#layout(size => body)",
        insert_text: "#layout(size => [Available width: #size.width])",
        summary: "Provides the available container `(width, height)` to a callback generating content.",
        details: "Enables responsive layouts, adaptive column counts, and dynamic graphics sized to the current region.",
        example: "#layout(sz => rect(width: sz.width * 0.5, height: 1cm))",
    },
    TypstDocEntry {
        name: "#rect",
        category: "Layout",
        kind: "Function",
        signature: "#rect(width: auto | length, height: auto | length, fill: color, stroke: stroke, radius: length, inset: length, body)",
        insert_text: "#rect(fill: luma(240), stroke: 1pt + gray, radius: 4pt, inset: 8pt)[Box]",
        summary: "Draws a rectangle with optional fill, stroke, rounded corners, and inner content.",
        details: "Frequently used for callout boxes, diagrams, title banners, and structured cards.",
        example: "#rect(width: 100%, fill: rgb(\"#eef2ff\"), stroke: (left: 3pt + navy), inset: 10pt)[Info]",
    },
    TypstDocEntry {
        name: "#square",
        category: "Layout",
        kind: "Function",
        signature: "#square(size: auto | length, width: auto | length, height: auto | length, fill: color, stroke: stroke, radius: length, body)",
        insert_text: "#square(size: 1.5cm, fill: blue.lighten(80%), stroke: 1pt + blue)[S]",
        summary: "Draws an equal-sided square shape with optional inner content.",
        details: "Automatically matches width and height to its content or explicit `size`.",
        example: "#square(size: 12pt, fill: navy)",
    },
    TypstDocEntry {
        name: "#circle",
        category: "Layout",
        kind: "Function",
        signature: "#circle(radius: auto | length, width: auto | length, fill: color, stroke: stroke, inset: length, body)",
        insert_text: "#circle(radius: 10pt, fill: teal)[1]",
        summary: "Draws a circle shape sized by radius or enclosed content.",
        details: "Supports fills, gradients, strokes, and centered content such as step badges.",
        example: "#circle(radius: 8pt, fill: navy, text(fill: white, size: 8pt)[1])",
    },
    TypstDocEntry {
        name: "#ellipse",
        category: "Layout",
        kind: "Function",
        signature: "#ellipse(width: auto | length, height: auto | length, fill: color, stroke: stroke, body)",
        insert_text: "#ellipse(width: 3cm, height: 1.5cm, stroke: 1pt)[Node]",
        summary: "Draws an ellipse shape with independent width and height.",
        details: "Wraps content cleanly inside an elliptical outline with optional fill and stroke.",
        example: "#ellipse(fill: luma(245), stroke: 1pt + black)[State A]",
    },
    TypstDocEntry {
        name: "#line",
        category: "Layout",
        kind: "Function",
        signature: "#line(start: (x, y), end: (x, y), length: length, angle: angle, stroke: stroke)",
        insert_text: "#line(length: 100%, stroke: 0.5pt + gray)",
        summary: "Draws a straight line segment or horizontal rule.",
        details: "Specify either `length` + `angle` (for horizontal rules and dividers) or explicit `start` and `end` points.",
        example: "#line(length: 100%, stroke: (paint: gray, thickness: 0.5pt, dash: \"dashed\"))",
    },
    TypstDocEntry {
        name: "#polygon",
        category: "Layout",
        kind: "Function",
        signature: "#polygon(fill: color, stroke: stroke, fill-rule: str, ..vertices)",
        insert_text: "#polygon(fill: blue.lighten(70%), stroke: 1pt + blue, (0pt, 20pt), (20pt, 0pt), (40pt, 20pt))",
        summary: "Draws a closed polygon connecting a sequence of `(x, y)` vertices.",
        details: "Supports `\"non-zero\"` and `\"even-odd\"` fill rules, solid or gradient fills, and arbitrary strokes.",
        example: "#polygon(stroke: 1pt, (0pt, 0pt), (24pt, 0pt), (12pt, 20pt))",
    },
    TypstDocEntry {
        name: "#curve",
        category: "Layout",
        kind: "Function",
        signature: "#curve(fill: color, stroke: stroke, ..components)",
        insert_text: "#curve(stroke: 1pt + blue, curve.move((0pt, 20pt)), curve.cubic((10pt, 0pt), (30pt, 0pt), (40pt, 20pt)))",
        summary: "Draws vector paths composed of lines, quadratic, and cubic Bézier curves.",
        details: "Modern Typst vector path primitive using `curve.move`, `curve.line`, `curve.quad`, `curve.cubic`, and `curve.close`.",
        example: "#curve(stroke: 1.2pt, curve.line((2cm, 0cm)), curve.quad((2cm, 1cm), (0cm, 1cm)), curve.close())",
    },
    TypstDocEntry {
        name: "#image",
        category: "Layout",
        kind: "Function",
        signature: "#image(path: str, width: auto | length, height: auto | length, alt: none | str, fit: \"cover\" | \"contain\" | \"stretch\")",
        insert_text: "#image(\"figure.png\", width: 80%)",
        summary: "Embeds a raster (PNG, JPEG, GIF, WebP) or vector (SVG) image.",
        details: "Resolves paths relative to the current `.typ` file (or project root with leading `/`). Supply `alt` text for PDF/UA accessibility.",
        example: "#image(\"assets/architecture.svg\", width: 90%, alt: \"System architecture\")",
    },
    // =========================================================================
    // Math (36)
    // =========================================================================
    TypstDocEntry {
        name: "math.frac",
        category: "Math",
        kind: "Math",
        signature: "math.frac(num, denom)",
        insert_text: "frac(a, b)",
        summary: "Builds a mathematical fraction `num / denom`.",
        details: "Explicit function form of `a / b` inside `$ ... $`, useful when numerator or denominator contains complex expressions.",
        example: "$ frac(partial f, partial x) $",
    },
    TypstDocEntry {
        name: "math.sqrt",
        category: "Math",
        kind: "Math",
        signature: "math.sqrt(radicand)",
        insert_text: "sqrt(x)",
        summary: "Renders a square root radical.",
        details: "Automatically sizes the radical bar to cover the full width and height of `radicand`.",
        example: "$ sqrt(a^2 + b^2) $",
    },
    TypstDocEntry {
        name: "math.root",
        category: "Math",
        kind: "Math",
        signature: "math.root(index, radicand)",
        insert_text: "root(n, x)",
        summary: "Renders an n-th root radical with an explicit index.",
        details: "Places `index` cleanly above the radical hook for cube roots and general n-th roots.",
        example: "$ root(3, x^2 + 1) $",
    },
    TypstDocEntry {
        name: "math.sum",
        category: "Math",
        kind: "Math",
        signature: "sum_(lower)^(upper)",
        insert_text: "sum_(i=1)^n ",
        summary: "N-ary summation operator with automatic display/inline limit placement.",
        details: "Places limits above/below in display equations (`$ ... $`) and to the side in inline equations (`$...$`).",
        example: "$ sum_(k=0)^infinity x^k / k! = e^x $",
    },
    TypstDocEntry {
        name: "math.product",
        category: "Math",
        kind: "Math",
        signature: "product_(lower)^(upper)",
        insert_text: "product_(i=1)^n ",
        summary: "N-ary product operator (`∏`) with automatic limit placement.",
        details: "Supports subscript and superscript bounds matching standard mathematical typesetting.",
        example: "$ product_(i=1)^n (1 + x_i) $",
    },
    TypstDocEntry {
        name: "math.integral",
        category: "Math",
        kind: "Math",
        signature: "integral_(lower)^(upper)",
        insert_text: "integral_a^b f(x) dif x",
        summary: "Integral operator (`∫`) with optional lower and upper bounds.",
        details: "Also supports variants `integral.double` (`∬`), `integral.triple` (`∭`), and `integral.cont` (`∮`).",
        example: "$ integral_0^infinity e^(-x^2) dif x = sqrt(pi) / 2 $",
    },
    TypstDocEntry {
        name: "math.lim",
        category: "Math",
        kind: "Math",
        signature: "lim_(var -> target)",
        insert_text: "lim_(x -> infinity) ",
        summary: "Upright limit operator with subscript limit target.",
        details: "Sets `lim` upright with limits placed underneath in display math mode.",
        example: "$ lim_(n -> infinity) (1 + 1/n)^n = e $",
    },
    TypstDocEntry {
        name: "math.vec",
        category: "Math",
        kind: "Math",
        signature: "vec(delim: \"(\", align: center, gap: length, ..elements)",
        insert_text: "vec(x_1, x_2, x_3)",
        summary: "Formats a column vector enclosed in delimiters.",
        details: "Defaults to parentheses `(...)`; customize delimiters via `delim: \"[\"` or `delim: none`.",
        example: "$ bold(v) = vec(1, 0, -1) $",
    },
    TypstDocEntry {
        name: "math.mat",
        category: "Math",
        kind: "Math",
        signature: "mat(delim: \"(\", align: center, augment: int | dict, gap: length, ..rows)",
        insert_text: "mat(a, b; c, d)",
        summary: "Formats a 2D matrix with semicolon-separated rows and optional augmented dividers.",
        details: "Supports `delim: \"[\"` / `\"|\"`, column/row gaps, and `augment: 2` for augmented linear systems.",
        example: "$ A = mat(delim: \"[\", 1, 2; 3, 4) $",
    },
    TypstDocEntry {
        name: "math.cases",
        category: "Math",
        kind: "Math",
        signature: "cases(delim: \"{\", reverse: bool, gap: length, ..branches)",
        insert_text: "cases(x \"if\" x >= 0, -x \"otherwise\")",
        summary: "Formats a piecewise case distinction with a scaling brace.",
        details: "Use `&` inside branches to align conditions neatly into columns.",
        example: "$ |x| = cases(x & \"if\" x >= 0, -x & \"if\" x < 0) $",
    },
    TypstDocEntry {
        name: "math.binom",
        category: "Math",
        kind: "Math",
        signature: "binom(upper, ..lower)",
        insert_text: "binom(n, k)",
        summary: "Formats a binomial or multinomial coefficient.",
        details: "Accepts one or more lower arguments for multinomial coefficients.",
        example: "$ (a + b)^n = sum_(k=0)^n binom(n, k) a^(n-k) b^k $",
    },
    TypstDocEntry {
        name: "math.abs",
        category: "Math",
        kind: "Math",
        signature: "abs(size: auto | relative, body)",
        insert_text: "abs(x)",
        summary: "Wraps an expression in auto-scaling absolute value bars `|...|`.",
        details: "Automatically stretches vertical bars to match tall fractions, sums, or integrals.",
        example: "$ abs(a + b) <= abs(a) + abs(b) $",
    },
    TypstDocEntry {
        name: "math.norm",
        category: "Math",
        kind: "Math",
        signature: "norm(size: auto | relative, body)",
        insert_text: "norm(x)",
        summary: "Wraps an expression in auto-scaling double norm bars `‖...‖`.",
        details: "Commonly combined with subscripts such as `norm(x)_2` or `norm(f)_infinity`.",
        example: "$ norm(A x - b)_2^2 $",
    },
    TypstDocEntry {
        name: "math.floor",
        category: "Math",
        kind: "Math",
        signature: "floor(size: auto | relative, body)",
        insert_text: "floor(x)",
        summary: "Wraps an expression in auto-scaling floor brackets `⌊...⌋`.",
        details: "Automatically scales delimiter height to enclose fractions and compound terms.",
        example: "$ floor(n / 2) $",
    },
    TypstDocEntry {
        name: "math.ceil",
        category: "Math",
        kind: "Math",
        signature: "ceil(size: auto | relative, body)",
        insert_text: "ceil(x)",
        summary: "Wraps an expression in auto-scaling ceiling brackets `⌈...⌉`.",
        details: "Automatically scales delimiter height to enclose fractions and compound terms.",
        example: "$ ceil(log_2 n) $",
    },
    TypstDocEntry {
        name: "math.lr",
        category: "Math",
        kind: "Math",
        signature: "lr(body, size: auto | relative)",
        insert_text: "lr((a / b))",
        summary: "Scales matched or asymmetric left/right delimiters around an expression.",
        details: "Useful for half-open intervals `lr([a, b))`, bra-ket notation `lr(angle.l psi | phi angle.r)`, or explicit scaling like `size: 150%`.",
        example: "$ lr(angle.l u, v angle.r) $",
    },
    TypstDocEntry {
        name: "math.cancel",
        category: "Math",
        kind: "Math",
        signature: "cancel(body, length: relative, inverted: bool, cross: bool, angle: auto | angle, stroke: stroke)",
        insert_text: "cancel(x)",
        summary: "Draws a diagonal cancellation slash or cross through a math term.",
        details: "Supports `cross: true`, `inverted: true`, and custom stroke colors for algebraic derivations.",
        example: "$ (x + cancel(y) - cancel(y)) = x $",
    },
    TypstDocEntry {
        name: "math.accent",
        category: "Math",
        kind: "Math",
        signature: "accent(base, accent, size: relative)",
        insert_text: "accent(x, hat)",
        summary: "Attaches a mathematical accent glyph above a base expression.",
        details: "Generalizes `hat(x)`, `tilde(x)`, `dot(x)`, `macron(x)`, and `arrow(v)` to any accent symbol.",
        example: "$ accent(theta, hat) $",
    },
    TypstDocEntry {
        name: "math.attach",
        category: "Math",
        kind: "Math",
        signature: "attach(base, t: content, b: content, tl: content, bl: content, tr: content, br: content)",
        insert_text: "attach(X, tl: a, bl: b, tr: c, br: d)",
        summary: "Attaches pre-scripts, post-scripts, and top/bottom limits to any math base.",
        details: "Enables chemical isotope notation (`attach(C, tl: 14, bl: 6)`), tensor indices, and custom operator limits.",
        example: "$ attach(C, tl: 14, bl: 6) $",
    },
    TypstDocEntry {
        name: "math.bb",
        category: "Math",
        kind: "Math",
        signature: "bb(body)",
        insert_text: "bb(R)",
        summary: "Renders blackboard bold (double-struck) math letters (`ℝ`, `ℕ`, `ℤ`, `𝔼`).",
        details: "Standard notation for number sets, probability expectation `bb(E)`, and indicator functions `bb(1)`.",
        example: "$ f: bb(R)^n -> bb(C) $",
    },
    TypstDocEntry {
        name: "math.cal",
        category: "Math",
        kind: "Math",
        signature: "cal(body)",
        insert_text: "cal(L)",
        summary: "Renders calligraphic script math letters (`ℒ`, `ℱ`, `𝒪`).",
        details: "Widely used for Lagrangians, Fourier transforms, Big-O complexity `cal(O)(n log n)`, and sigma-algebras.",
        example: "$ cal(O)(n log n) $",
    },
    TypstDocEntry {
        name: "math.frak",
        category: "Math",
        kind: "Math",
        signature: "frak(body)",
        insert_text: "frak(g)",
        summary: "Renders Fraktur math letters (`𝔤`, `𝔓`).",
        details: "Used in Lie algebras, prime ideals, and cardinal/continuum notation.",
        example: "$ frak(g) subset.eq frak(gl)(n, bb(C)) $",
    },
    TypstDocEntry {
        name: "math.bold",
        category: "Math",
        kind: "Math",
        signature: "bold(body)",
        insert_text: "bold(x)",
        summary: "Renders bold mathematical symbols for vectors and matrices.",
        details: "Applies mathematical bold Unicode variants while preserving italic or upright style.",
        example: "$ bold(A) bold(x) = bold(b) $",
    },
    TypstDocEntry {
        name: "math.italic",
        category: "Math",
        kind: "Math",
        signature: "italic(body)",
        insert_text: "italic(x)",
        summary: "Forces italic style inside math mode.",
        details: "Overrides upright defaults (such as uppercase Greek letters) when italic style is required.",
        example: "$ italic(Delta) x $",
    },
    TypstDocEntry {
        name: "math.upright",
        category: "Math",
        kind: "Math",
        signature: "upright(body)",
        insert_text: "upright(d)",
        summary: "Forces upright (roman) style inside math mode.",
        details: "Ideal for constants (`upright(e)`, `upright(i)`), units, and differential operators.",
        example: "$ upright(e)^(upright(i) pi) + 1 = 0 $",
    },
    TypstDocEntry {
        name: "math.serif",
        category: "Math",
        kind: "Math",
        signature: "serif(body)",
        insert_text: "serif(x)",
        summary: "Selects serif mathematical font style.",
        details: "Resets math typography back to the default serif style inside sans-serif or monospace math blocks.",
        example: "$ serif(A) $",
    },
    TypstDocEntry {
        name: "math.sans",
        category: "Math",
        kind: "Math",
        signature: "sans(body)",
        insert_text: "sans(T)",
        summary: "Renders sans-serif mathematical letters.",
        details: "Frequently used for tensors, categories, and complexity classes (`sans(NP)`).",
        example: "$ sans(P) != sans(NP) $",
    },
    TypstDocEntry {
        name: "math.mono",
        category: "Math",
        kind: "Math",
        signature: "mono(body)",
        insert_text: "mono(x)",
        summary: "Renders monospace mathematical letters.",
        details: "Useful for program identifiers, bitstrings, and formal semantics inside equations.",
        example: "$ mono(true) and mono(false) $",
    },
    TypstDocEntry {
        name: "math.op",
        category: "Math",
        kind: "Math",
        signature: "op(text, limits: bool)",
        insert_text: "op(\"argmax\", limits: true)",
        summary: "Defines a custom upright math operator with proper spacing and optional limits.",
        details: "Use `limits: true` for operators like `argmax`, `argmin`, or `supp` that place bounds underneath in display mode.",
        example: "$ op(\"arg min\", limits: true)_(theta in Theta) cal(L)(theta) $",
    },
    TypstDocEntry {
        name: "math.dif",
        category: "Math",
        kind: "Math",
        signature: "dif",
        insert_text: "dif x",
        summary: "Upright differential symbol `d` with proper thin math spacing.",
        details: "Idiomatic Typst differential for integrals and derivatives (`integral f(x) dif x`).",
        example: "$ (dif y) / (dif x) = 2x $",
    },
    TypstDocEntry {
        name: "math.display",
        category: "Math",
        kind: "Math",
        signature: "display(body, cramped: bool)",
        insert_text: "display(sum_(i=1)^n x_i)",
        summary: "Forces full display-style math sizing inside an inline equation or fraction.",
        details: "Analogous to LaTeX `\\displaystyle`.",
        example: "$display(integral_0^1 x^2 dif x)$",
    },
    TypstDocEntry {
        name: "math.inline",
        category: "Math",
        kind: "Math",
        signature: "inline(body, cramped: bool)",
        insert_text: "inline(sum_(i=1)^n x_i)",
        summary: "Forces compact inline-style math sizing inside a display equation.",
        details: "Analogous to LaTeX `\\textstyle`.",
        example: "$ inline(sum_(i=1)^n) x_i $",
    },
    TypstDocEntry {
        name: "math.overbrace",
        category: "Math",
        kind: "Math",
        signature: "overbrace(body, annotation)",
        insert_text: "overbrace(x + dots.c + x, n \"times\")",
        summary: "Places a horizontal curly brace and annotation above an expression.",
        details: "Automatically stretches to match the width of `body`.",
        example: "$ overbrace(a + b + c, \"sum\") $",
    },
    TypstDocEntry {
        name: "math.underbrace",
        category: "Math",
        kind: "Math",
        signature: "underbrace(body, annotation)",
        insert_text: "underbrace(x_1 + dots.c + x_n, n \"terms\")",
        summary: "Places a horizontal curly brace and annotation below an expression.",
        details: "Automatically stretches to match the width of `body`.",
        example: "$ underbrace(M N, \"matrix product\") $",
    },
    TypstDocEntry {
        name: "math.overline",
        category: "Math",
        kind: "Math",
        signature: "overline(body)",
        insert_text: "overline(z)",
        summary: "Draws a mathematical overline bar (complex conjugate, closure, mean).",
        details: "Stretches cleanly across single variables or compound expressions in math mode.",
        example: "$ overline(z_1 + z_2) = overline(z_1) + overline(z_2) $",
    },
    TypstDocEntry {
        name: "math.underline",
        category: "Math",
        kind: "Math",
        signature: "underline(body)",
        insert_text: "underline(x)",
        summary: "Draws a mathematical underline beneath an expression.",
        details: "Used in vector notation, lower bounds, and highlighting terms in derivations.",
        example: "$ underline(v) dot.op underline(w) = 0 $",
    },
    // =========================================================================
    // Colors & Styling (8)
    // =========================================================================
    TypstDocEntry {
        name: "#rgb",
        category: "Styling",
        kind: "Function",
        signature: "#rgb(hex: str) | #rgb(r, g, b, a)",
        insert_text: "#rgb(\"#2563eb\")",
        summary: "Constructs an sRGB color from a hex string or numeric/percentage channels.",
        details: "Supports `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, integer channels `0..=255`, or percentage ratios.",
        example: "#text(fill: rgb(\"#0f766e\"))[Teal accent]",
    },
    TypstDocEntry {
        name: "#oklch",
        category: "Styling",
        kind: "Function",
        signature: "#oklch(lightness: ratio, chroma: float | ratio, hue: angle, alpha: ratio)",
        insert_text: "#oklch(62%, 0.18, 255deg)",
        summary: "Constructs a perceptually uniform Oklch color.",
        details: "Ideal for accessible, harmonious color palettes and smooth perceptual gradients.",
        example: "#rect(fill: oklch(92%, 0.04, 240deg), inset: 8pt)[Soft card]",
    },
    TypstDocEntry {
        name: "#luma",
        category: "Styling",
        kind: "Function",
        signature: "#luma(lightness: int | ratio, alpha: ratio)",
        insert_text: "#luma(240)",
        summary: "Constructs a grayscale color from `0` (black) to `255` (white) or percentage.",
        details: "Concise helper for subtle borders (`luma(210)`), muted captions (`luma(100)`), and card surfaces (`luma(248)`).",
        example: "#block(fill: luma(246), stroke: 0.5pt + luma(200), inset: 8pt)[Box]",
    },
    TypstDocEntry {
        name: "#cmyk",
        category: "Styling",
        kind: "Function",
        signature: "#cmyk(cyan: ratio, magenta: ratio, yellow: ratio, key: ratio)",
        insert_text: "#cmyk(100%, 40%, 0%, 10%)",
        summary: "Constructs a print-ready CMYK color.",
        details: "Preserved natively in exported PDF color spaces for commercial print production.",
        example: "#text(fill: cmyk(0%, 85%, 75%, 0%))[Print Red]",
    },
    TypstDocEntry {
        name: "#color.linear-rgb",
        category: "Styling",
        kind: "Function",
        signature: "#color.linear-rgb(r, g, b, a)",
        insert_text: "#color.linear-rgb(20%, 50%, 90%)",
        summary: "Constructs a color in linear (non-gamma-encoded) RGB space.",
        details: "Useful for physically accurate color blending and scientific visualizations.",
        example: "#rect(fill: color.linear-rgb(15%, 45%, 80%), width: 2cm, height: 1cm)",
    },
    TypstDocEntry {
        name: "#gradient.linear",
        category: "Styling",
        kind: "Function",
        signature: "#gradient.linear(..stops, angle: angle, space: color-space)",
        insert_text: "#gradient.linear(rgb(\"#2563eb\"), rgb(\"#7c3aed\"), angle: 45deg)",
        summary: "Creates a linear color gradient usable in any `fill` or `stroke`.",
        details: "Supports custom stop positions `(color, 30%)`, interpolation color spaces (`oklab`, `srgb`), and angles.",
        example: "#rect(width: 100%, height: 4pt, fill: gradient.linear(blue, teal))",
    },
    TypstDocEntry {
        name: "#gradient.radial",
        category: "Styling",
        kind: "Function",
        signature: "#gradient.radial(..stops, center: (x, y), radius: ratio, focal-center: auto, space: color-space)",
        insert_text: "#gradient.radial(white, blue.lighten(60%))",
        summary: "Creates a radial color gradient radiating outward from a center point.",
        details: "Supports elliptical/circular fills, custom focal centers, and perceptual interpolation spaces.",
        example: "#circle(radius: 1.5cm, fill: gradient.radial(white, navy))",
    },
    TypstDocEntry {
        name: "#stroke",
        category: "Styling",
        kind: "Function",
        signature: "#stroke(paint: color | gradient, thickness: length, cap: str, join: str, dash: str | array)",
        insert_text: "#stroke(paint: gray, thickness: 0.75pt, dash: \"dashed\")",
        summary: "Defines a detailed line stroke for borders, rules, tables, and vector shapes.",
        details: "Shorthand `1pt + red` works for simple strokes; `#stroke(...)` adds `dash`, `cap` (`\"round\"`), `join`, and `miter-limit`.",
        example: "#rect(stroke: stroke(paint: navy, thickness: 1pt, dash: \"dotted\"))[Dotted]",
    },
];

/// Returns the complete offline Typst command & function documentation catalog (120+ entries).
#[must_use]
pub fn typst_command_catalog() -> &'static [TypstDocEntry] {
    TYPST_COMMANDS
}

/// Returns up to `limit` ranked Typst command/function completions matching `prefix`.
///
/// Strips leading `#` and `math.` transparently so users typing `#fig`, `fig`, `math.int`,
/// or `int` all receive crisp, instant completions.
#[must_use]
pub fn complete_typst_prefix(prefix: &str, limit: usize) -> Vec<&'static TypstDocEntry> {
    if limit == 0 {
        return Vec::new();
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return TYPST_COMMANDS.iter().take(limit).collect();
    }

    let raw_q = collapse_spaces(&trimmed.to_ascii_lowercase());
    let bare_q = strip_typst_prefixes(&raw_q);
    if bare_q.is_empty() {
        // User typed only `#` or `math.`: return relevant entries.
        if raw_q.starts_with("math.") {
            return TYPST_COMMANDS
                .iter()
                .filter(|e| e.name.starts_with("math."))
                .take(limit)
                .collect();
        }
        return TYPST_COMMANDS.iter().take(limit).collect();
    }

    let wants_math = raw_q.starts_with("math.");
    let wants_hash = raw_q.starts_with('#');

    let mut scored: Vec<(i32, &'static TypstDocEntry)> = TYPST_COMMANDS
        .iter()
        .filter_map(|entry| {
            let name_lower = entry.name.to_ascii_lowercase();
            let bare_name = strip_typst_prefixes(&name_lower);
            let summary_lower = entry.summary.to_ascii_lowercase();
            let cat_lower = entry.category.to_ascii_lowercase();

            let mut score = if name_lower == raw_q {
                1000
            } else if bare_name == bare_q {
                950
            } else if name_lower.starts_with(&raw_q) {
                860 - (name_lower.len() as i32)
            } else if bare_name.starts_with(bare_q) {
                820 - (bare_name.len() as i32)
            } else if name_lower.contains(&raw_q) {
                640 - (name_lower.len() as i32)
            } else if bare_name.contains(bare_q) {
                600 - (bare_name.len() as i32)
            } else if summary_lower.contains(bare_q) || cat_lower.contains(bare_q) {
                380
            } else if is_subsequence(bare_q, bare_name) {
                260 - (bare_name.len() as i32)
            } else {
                return None;
            };

            if wants_math && entry.name.starts_with("math.") {
                score += 60;
            }
            if wants_hash && entry.name.starts_with('#') {
                score += 30;
            }

            Some((score, entry))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    scored.into_iter().take(limit).map(|(_, e)| e).collect()
}

/// Looks up exact documentation for a Typst identifier or rule (such as `"#set page"`,
/// `"figure"`, `"#figure"`, `"math.integral"`, or `"integral"`).
#[must_use]
pub fn lookup_typst_doc(identifier: &str) -> Option<&'static TypstDocEntry> {
    let normalized = collapse_spaces(&identifier.trim().to_ascii_lowercase());
    if normalized.is_empty() {
        return None;
    }

    // 1. Exact match (case-insensitive, collapsed spaces).
    if let Some(found) = TYPST_COMMANDS
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(&normalized))
    {
        return Some(found);
    }

    // 2. Match after stripping leading `#` (e.g. `set page` -> `#set page`, `figure` -> `#figure`).
    let no_hash = normalized.strip_prefix('#').unwrap_or(&normalized);
    if let Some(found) = TYPST_COMMANDS.iter().find(|e| {
        let en = e.name.to_ascii_lowercase();
        en.strip_prefix('#').unwrap_or(&en) == no_hash
    }) {
        return Some(found);
    }

    // 3. Match after stripping `math.` (e.g. `integral` -> `math.integral`).
    let bare = strip_typst_prefixes(&normalized);
    if let Some(found) = TYPST_COMMANDS.iter().find(|e| {
        let en = e.name.to_ascii_lowercase();
        strip_typst_prefixes(&en) == bare
    }) {
        return Some(found);
    }

    // 4. Match `#set <element>` rules when looked up by element name (e.g. `#page` -> `#set page`).
    let set_candidate = format!("#set {no_hash}");
    TYPST_COMMANDS
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(&set_candidate))
}

/// Scans `source` for a user `#let <symbol_name>` or code-block `let <symbol_name>` definition
/// (handling both variable and function bindings) and extracts any contiguous `///` Tinymist /
/// `tidy` documentation comment block immediately above it.
///
/// Returns Markdown formatted as a fenced `typst` signature block followed by the extracted
/// documentation prose when at least one `///` doc line is present.
#[must_use]
pub fn extract_tidy_doc_comment(source: &str, symbol_name: &str) -> Option<String> {
    let raw = symbol_name.trim();
    let clean_name = raw.strip_prefix('#').unwrap_or(raw);
    if clean_name.is_empty() {
        return None;
    }

    let lines: Vec<&str> = source.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let after_let = if let Some(rest) = trimmed.strip_prefix("#let") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("let") {
            rest
        } else {
            continue;
        };

        // Require whitespace immediately after `let` / `#let`.
        if !after_let.starts_with([' ', '\t']) {
            continue;
        }
        let binding = after_let.trim_start();
        let Some(after_name) = binding.strip_prefix(clean_name) else {
            continue;
        };

        // Ensure an exact identifier boundary (`(`, `=`, `:`, whitespace, or end of line).
        let boundary_ok =
            after_name.is_empty() || after_name.starts_with(['(', '=', ':', ' ', '\t']);
        if !boundary_ok {
            continue;
        }

        // Collect contiguous `///` doc comment lines immediately above the definition.
        let mut doc_lines_rev: Vec<&str> = Vec::new();
        let mut cursor = idx;
        while cursor > 0 {
            let prev = lines[cursor - 1].trim_start();
            if let Some(rest) = prev.strip_prefix("///") {
                if rest.starts_with('/') {
                    break;
                }
                let cleaned = rest.strip_prefix(' ').unwrap_or(rest).trim_end();
                doc_lines_rev.push(cleaned);
                cursor -= 1;
            } else {
                break;
            }
        }

        if doc_lines_rev.is_empty() {
            continue;
        }
        doc_lines_rev.reverse();
        let docs = doc_lines_rev.join("\n");
        let docs_trimmed = docs.trim();
        if docs_trimmed.is_empty() {
            continue;
        }

        let signature = extract_let_signature(&lines, idx, clean_name);
        return Some(format!("```typst\n{signature}\n```\n\n{docs_trimmed}"));
    }

    None
}

/// Formats a rich interactive Typst documentation hover Markdown payload for a built-in [`TypstDocEntry`].
///
/// Includes an optional live evaluated value section (when `evaluated_tip` is non-empty and
/// distinct from `entry.signature`), a fenced `typst` signature, summary, details, parsed
/// parameter breakdown, and a runnable fenced `typst` example block.
#[must_use]
pub fn build_rich_typst_hover_markdown(
    entry: &TypstDocEntry,
    evaluated_tip: Option<&str>,
) -> String {
    let mut sections: Vec<String> = Vec::new();
    let sig_trimmed = entry.signature.trim();

    if let Some(val) = evaluated_tip
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != sig_trimmed)
    {
        sections.push(format!(
            "**Evaluated value**\n\n```typst\n{val}\n```\n\n---"
        ));
    }

    if !sig_trimmed.is_empty() {
        sections.push(format!("```typst\n{sig_trimmed}\n```"));
    }

    let summary = entry.summary.trim();
    if !summary.is_empty() {
        sections.push(summary.to_owned());
    }

    let details = entry.details.trim();
    if !details.is_empty() && details != summary {
        sections.push(details.to_owned());
    }

    let params = parse_signature_parameters(sig_trimmed);
    if !params.is_empty() {
        let mut param_block = String::from("**Parameters**\n\n");
        for (i, (name, ty)) in params.iter().enumerate() {
            if i > 0 {
                param_block.push('\n');
            }
            param_block.push_str("- `");
            param_block.push_str(name);
            param_block.push_str("`: ");
            param_block.push_str(ty);
        }
        sections.push(param_block);
    }

    let example = entry.example.trim();
    if !example.is_empty() {
        sections.push(format!("**Example**\n\n```typst\n{example}\n```"));
    }

    sections.join("\n\n")
}

fn extract_let_signature(lines: &[&str], def_idx: usize, symbol_name: &str) -> String {
    let first_line = lines[def_idx].trim();
    let Some(name_pos) = first_line.find(symbol_name) else {
        return truncate_signature_line(first_line);
    };
    let after_name = &first_line[name_pos + symbol_name.len()..];
    if after_name.starts_with('(') {
        let mut combined = first_line.to_owned();
        let paren_start = name_pos + symbol_name.len();
        if let Some(close_idx) = find_matching_paren_in_str(&combined, paren_start) {
            return combined[..=close_idx].trim().to_owned();
        }
        // Support multi-line function parameter lists (bounded to 12 lines).
        for extra in lines.iter().skip(def_idx + 1).take(12) {
            let trimmed = extra.trim();
            if trimmed.is_empty() {
                continue;
            }
            combined.push(' ');
            combined.push_str(trimmed);
            if let Some(close_idx) = find_matching_paren_in_str(&combined, paren_start) {
                return clean_multiline_signature(&combined[..=close_idx]);
            }
        }
        return truncate_signature_line(&clean_multiline_signature(&combined));
    }

    truncate_signature_line(first_line)
}

fn clean_multiline_signature(raw: &str) -> String {
    collapse_spaces(raw)
        .replace("( ", "(")
        .replace(", )", ")")
        .replace(" )", ")")
}

fn truncate_signature_line(line: &str) -> String {
    const MAX_SIG_CHARS: usize = 160;
    if line.chars().count() <= MAX_SIG_CHARS {
        return line.to_owned();
    }
    let truncated: String = line.chars().take(MAX_SIG_CHARS.saturating_sub(3)).collect();
    format!("{}...", truncated.trim_end())
}

fn find_matching_paren_in_str(s: &str, open_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate().skip(open_idx) {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_signature_parameters(signature: &str) -> Vec<(String, String)> {
    let bytes = signature.as_bytes();
    let mut open_idx = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'('
            && i > 0
            && (bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'-'))
        {
            open_idx = Some(i);
            break;
        }
    }
    let Some(start) = open_idx else {
        return Vec::new();
    };
    let Some(end) = find_matching_paren_in_str(signature, start) else {
        return Vec::new();
    };
    let inner = signature[start + 1..end].trim();
    if inner.is_empty() || inner.contains("=>") {
        return Vec::new();
    }

    let mut params = Vec::new();
    for raw_part in split_top_level_commas(inner) {
        let part = raw_part.trim();
        if part.is_empty() || part == "..." {
            continue;
        }
        if let Some((raw_name, raw_ty)) = split_first_top_level_colon(part) {
            let name = raw_name.trim();
            let ty = raw_ty.trim();
            if !name.is_empty() {
                params.push((
                    name.to_owned(),
                    if ty.is_empty() {
                        "any".to_owned()
                    } else {
                        ty.to_owned()
                    },
                ));
            }
        } else {
            let ty = if part.starts_with("..") {
                "variadic"
            } else {
                "positional"
            };
            params.push((part.to_owned(), ty.to_owned()));
        }
    }
    params
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut start = 0usize;

    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 && brace == 0 => {
                out.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= input.len() {
        out.push(&input[start..]);
    }
    out
}

fn split_first_top_level_colon(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                return Some((&input[..i], &input[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// Extracts the active Typst identifier, `#set <rule>`, `math.<fn>`, or `@ref` token at the
/// end of `source` for instant cursor-position completion or hover documentation.
#[must_use]
pub fn extract_identifier_at_end(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut start = bytes.len();
    while start > 0 && is_ident_tail_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == bytes.len() {
        // Allow lone `#` trigger at end of line/buffer.
        if bytes.last() == Some(&b'#') {
            return Some("#".to_owned());
        }
        return None;
    }

    // Include an immediate leading `#` or `@` prefix.
    if start > 0 && matches!(bytes[start - 1], b'#' | b'@') {
        start -= 1;
        return Some(source[start..].to_owned());
    }

    // Detect `#set <ident>` or `#show <ident>` rule prefix right before the word.
    let before = &source[..start];
    let trimmed_before = before.trim_end_matches([' ', '\t']);
    if trimmed_before.len() < before.len() {
        for kw in ["#set", "#show"] {
            if let Some(prefix_rest) = trimmed_before.strip_suffix(kw) {
                let boundary_ok = prefix_rest.is_empty()
                    || !prefix_rest
                        .as_bytes()
                        .last()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
                if boundary_ok {
                    return Some(format!("{kw} {}", &source[start..]));
                }
            }
        }
    }

    Some(source[start..].to_owned())
}

fn is_ident_tail_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':')
}

fn strip_typst_prefixes(s: &str) -> &str {
    let s = s.strip_prefix('#').unwrap_or(s);
    s.strip_prefix("math.").unwrap_or(s)
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut h_chars = haystack.chars();
    for nc in needle.chars() {
        if !h_chars.any(|hc| hc == nc) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// 12-Template Tinymist & Typst Universe Starter Gallery
// ---------------------------------------------------------------------------

/// Specification for one curated Typst / Tinymist Universe template in the Template Gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypstTemplateSpec {
    /// Unique template slug identifier (e.g. `"charged-ieee"`).
    pub id: &'static str,
    /// Human-readable template name.
    pub name: &'static str,
    /// Canonical Typst Universe package specification (`@preview/<name>:<version>`).
    pub package_spec: &'static str,
    /// Gallery category (`"Academic"`, `"Presentation"`, `"Diagram"`, `"CV"`, `"Letter"`, `"Poster"`, `"Code"`).
    pub category: &'static str,
    /// Concise description of the template's layout and use case.
    pub description: &'static str,
    /// Quick `#import` snippet for adding the package to an existing document.
    pub import_snippet: &'static str,
    /// Complete starter Typst document ready to insert or open in a new tab.
    pub starter_document: &'static str,
}

const TEMPLATE_GALLERY: &[TypstTemplateSpec] = &[
    TypstTemplateSpec {
        id: "charged-ieee",
        name: "IEEE Conference Paper",
        package_spec: "@preview/charged-ieee:0.1.3",
        category: "Academic",
        description: "Two-column IEEE Transactions & conference manuscript template with abstract, keywords, and IEEE citations.",
        import_snippet: "#import \"@preview/charged-ieee:0.1.3\": ieee",
        starter_document: r#"#import "@preview/charged-ieee:0.1.3": ieee

#show: ieee.with(
  title: [A Composable Architecture for Modern Document Editing],
  abstract: [
    We present an incremental native typesetting workflow combining low-latency
    compilation with bidirectional source-preview synchronization.
  ],
  authors: (
    (
      name: "Ada Lovelace",
      department: [Department of Computer Science],
      organization: [Ecclesia Research Institute],
      email: "ada@example.org",
    ),
  ),
  index-terms: ("Typesetting", "Incremental Compilation", "Typst"),
)

= Introduction <sec:intro>
Modern scientific writing benefits from instant feedback loops.

= Mathematical Formulation
$ cal(L)(theta) = 1 / N sum_(i=1)^N norm(f_theta(x_i) - y_i)_2^2 $ <eq:loss>

See @eq:loss and @sec:intro for details.
"#,
    },
    TypstTemplateSpec {
        id: "touying",
        name: "Touying Presentation Slides",
        package_spec: "@preview/touying:0.6.1",
        category: "Presentation",
        description: "Modern, Beamer-class Typst slide deck framework with progressive reveals, themes, and presenter notes.",
        import_snippet: "#import \"@preview/touying:0.6.1\": *\n#import themes.simple: *",
        starter_document: r#"#import "@preview/touying:0.6.1": *
#import themes.simple: *

#show: simple-theme.with(aspect-ratio: "16-9")

= Typst & Tinymist Workflow
== Live Slides in Ecclesia Editor

#slide[
  == Agenda
  - Instant incremental preview
  - Offline symbol & template gallery
  #pause
  - Bidirectional source-to-preview sync
]

#slide[
  == Key Equation
  $ integral_(-infinity)^infinity e^(-x^2) dif x = sqrt(pi) $
]
"#,
    },
    TypstTemplateSpec {
        id: "polylux",
        name: "Polylux Academic Slides",
        package_spec: "@preview/polylux:0.4.0",
        category: "Presentation",
        description: "Lightweight, hackable slide presentation package with dynamic `#uncover` / `#only` overlays.",
        import_snippet: "#import \"@preview/polylux:0.4.0\": *",
        starter_document: r#"#import "@preview/polylux:0.4.0": *

#set page(paper: "presentation-16-9")
#set text(size: 22pt)

#slide[
  #align(center + horizon)[
    = Research Seminar
    Subtitle: Ecclesia Editor
  ]
]

#slide[
  = Motivation
  - Clean markup syntax
  #uncover(2)[- Fast sub-50ms compilation]
  #uncover(3)[- Native PDF/UA and SVG export]
]
"#,
    },
    TypstTemplateSpec {
        id: "cetz",
        name: "CeTZ Vector Graphics & Plots",
        package_spec: "@preview/cetz:0.3.2",
        category: "Diagram",
        description: "TikZ-inspired programmable vector drawing canvas for geometry, plots, and technical illustrations.",
        import_snippet: "#import \"@preview/cetz:0.3.2\": canvas, draw",
        starter_document: r#"#import "@preview/cetz:0.3.2": canvas, draw

#set page(width: auto, height: auto, margin: 1cm)

#canvas({
  import draw: *
  grid((-2, -2), (2, 2), stroke: luma(220) + 0.5pt)
  line((-2.2, 0), (2.2, 0), mark: (end: ">"), name: "x-axis")
  line((0, -2.2), (0, 2.2), mark: (end: ">"), name: "y-axis")
  circle((0, 0), radius: 1.5, stroke: 1.2pt + blue)
  content((1.7, 0.3), $r = 1.5$)
})
"#,
    },
    TypstTemplateSpec {
        id: "fletcher",
        name: "Fletcher Commutative & Flow Diagrams",
        package_spec: "@preview/fletcher:0.5.5",
        category: "Diagram",
        description: "Declarative arrows-and-nodes diagramming package for category theory, state machines, and system pipelines.",
        import_snippet: "#import \"@preview/fletcher:0.5.5\" as fletcher: diagram, node, edge",
        starter_document: r#"#import "@preview/fletcher:0.5.5" as fletcher: diagram, node, edge

#set page(width: auto, height: auto, margin: 1cm)

#diagram(
  node-stroke: 1pt + navy,
  node((0, 0), [Source `.typ`], radius: 2em),
  edge("->", [parse]),
  node((2, 0), [Tinymist LSP], radius: 2em),
  edge("->", [render]),
  node((4, 0), [Live Preview], radius: 2em),
)
"#,
    },
    TypstTemplateSpec {
        id: "clean-math-paper",
        name: "Clean Math Paper & Preprint",
        package_spec: "@preview/clean-math-paper:0.2.2",
        category: "Academic",
        description: "Single-column arXiv-ready mathematics preprint layout with numbered theorems, proofs, and equations.",
        import_snippet: "#import \"@preview/clean-math-paper:0.2.2\": template",
        starter_document: r#"#import "@preview/clean-math-paper:0.2.2": template

#show: template.with(
  title: "On Spectral Convergence of Iterative Solvers",
  authors: ((name: "Leonhard Euler", affiliation-id: 1),),
  affiliations: ((id: 1, name: "Institute of Mathematics"),),
  date: "2026",
  abstract: [We establish sharp convergence bounds for preconditioned operators.],
)

= Preliminaries
Let $H$ be a separable Hilbert space over $bb(C)$.

$ angle.l T u, v angle.r = angle.l u, T^* v angle.r quad forall u, v in H $
"#,
    },
    TypstTemplateSpec {
        id: "modern-cv",
        name: "Modern Curriculum Vitae",
        package_spec: "@preview/modern-cv:0.8.0",
        category: "CV",
        description: "Polished, ATS-friendly academic and engineering resume with clean timeline entries and skills grid.",
        import_snippet: "#import \"@preview/modern-cv:0.8.0\": *",
        starter_document: r#"#import "@preview/modern-cv:0.8.0": *

#show: resume.with(
  author: (
    firstname: "Grace",
    lastname: "Hopper",
    email: "grace@example.org",
    positions: ("Principal Systems Engineer", "Compiler Architect"),
  ),
  date: datetime.today().display(),
)

= Experience
#resume-entry(
  title: "Lead Compiler Engineer",
  location: "Boston, MA",
  date: "2022 – Present",
  description: "Ecclesia Systems",
)
#resume-item[
  - Architected incremental Rust language tooling and live preview pipelines.
]
"#,
    },
    TypstTemplateSpec {
        id: "springer-lncs",
        name: "Springer LNCS Proceedings",
        package_spec: "@preview/springer-lncs:0.1.0",
        category: "Academic",
        description: "Lecture Notes in Computer Science (LNCS) camera-ready paper layout with Springer typography and abstract.",
        import_snippet: "#import \"@preview/springer-lncs:0.1.0\": lncs",
        starter_document: r#"#import "@preview/springer-lncs:0.1.0": lncs

#show: lncs.with(
  title: [Verified Incremental Document Synchronization],
  authors: ((name: "Alan Turing", insts: (1,)),),
  abstract: [This paper formalizes bidirectional spatial indexing for live editors.],
  keywords: ("Formal Methods", "Document Systems", "LNCS"),
)

= Introduction
We formalize bidirectional source-to-frame coordinate mapping.
"#,
    },
    TypstTemplateSpec {
        id: "academic-thesis",
        name: "University PhD / Master Thesis",
        package_spec: "@preview/academic-thesis:0.1.0",
        category: "Academic",
        description: "Multi-chapter book/thesis template with front matter, table of contents, chapter headers, and bibliography.",
        import_snippet: "#import \"@preview/academic-thesis:0.1.0\": thesis",
        starter_document: r#"#set page(paper: "a4", margin: (inside: 3cm, outside: 2.5cm, y: 2.5cm), numbering: "1")
#set text(font: "New Computer Modern", size: 11pt, lang: "en")
#set heading(numbering: "1.1")
#set par(justify: true)

#align(center + horizon)[
  #text(size: 22pt, weight: "bold")[Doctoral Dissertation Title]
  #v(1.5em)
  Author Name \
  Department of Computer Science \
  #datetime.today().display("[year]")
]
#pagebreak()

#outline(indent: auto)
#pagebreak()

= Introduction <ch:intro>
Begin your first chapter here.
"#,
    },
    TypstTemplateSpec {
        id: "letter-pro",
        name: "DIN 5008 / Business Letter Pro",
        package_spec: "@preview/letter-pro:3.0.0",
        category: "Letter",
        description: "Formal business and academic correspondence template with address window, subject line, and signature block.",
        import_snippet: "#import \"@preview/letter-pro:3.0.0\": letter-simple",
        starter_document: r#"#import "@preview/letter-pro:3.0.0": letter-simple

#show: letter-simple.with(
  sender: (name: "Jane Doe", address: "123 Research Way, Cambridge, MA"),
  recipient: [Admissions Committee\ University Hall],
  date: datetime.today().display(),
  subject: "Application for Visiting Fellowship",
)

Dear Committee Members,

I am writing to express my strong interest in the Visiting Fellowship program.

Sincerely,

Jane Doe
"#,
    },
    TypstTemplateSpec {
        id: "poster-grid",
        name: "Scientific Conference Poster (A0)",
        package_spec: "@preview/peace-of-posters:0.5.6",
        category: "Poster",
        description: "Large-format multi-column academic poster template with high-contrast header banner and card boxes.",
        import_snippet: "#import \"@preview/peace-of-posters:0.5.6\" as pop",
        starter_document: r#"#import "@preview/peace-of-posters:0.5.6" as pop

#set page("a0", margin: 1.5cm)
#pop.set-poster-layout(pop.layout-a0)
#set text(size: 32pt)

#pop.title-box(
  "High-Speed Incremental Typesetting in Rust",
  authors: "A. Researcher, B. Collaborator",
  institutes: "Ecclesia Computing Lab",
)

#columns(2, gutter: 2cm)[
  #pop.column-box(heading: "1. Overview")[
    Native Typst rendering with instant preview and full offline security.
  ]
  #colbreak()
  #pop.column-box(heading: "2. Results")[
    Sub-50ms watch mode latency on multi-chapter theses.
  ]
]
"#,
    },
    TypstTemplateSpec {
        id: "codly",
        name: "Codly Annotated Code Listings",
        package_spec: "@preview/codly:1.2.0",
        category: "Code",
        description: "Publication-grade code block renderer with line numbers, language badges, highlights, and callouts.",
        import_snippet: "#import \"@preview/codly:1.2.0\": *",
        starter_document: r##"#import "@preview/codly:1.2.0": *

#show: codly-init.with()
#codly(languages: (rust: (name: "Rust", color: rgb("#dea584"))))

= Annotated Code Example

```rust
fn fibonacci(n: u64) -> u64 {
    match n {
        0 | 1 => n,
        _ => fibonacci(n - 1) + fibonacci(n - 2),
    }
}
```
"##,
    },
];

/// Returns the curated 12-template Tinymist & Typst Universe starter gallery.
#[must_use]
pub fn typst_template_gallery() -> &'static [TypstTemplateSpec] {
    TEMPLATE_GALLERY
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::tools::PackageSpec;

    use super::*;

    #[test]
    fn command_catalog_has_at_least_85_unique_documented_entries() {
        let catalog = typst_command_catalog();
        assert!(
            catalog.len() >= 85,
            "expected >= 85 Typst command docs, got {}",
            catalog.len()
        );

        let mut names = HashSet::new();
        for entry in catalog {
            assert!(
                names.insert(entry.name),
                "duplicate command doc entry: `{}`",
                entry.name
            );
            assert!(!entry.summary.is_empty());
            assert!(!entry.details.is_empty());
            assert!(!entry.signature.is_empty());
            assert!(!entry.insert_text.is_empty());
            assert!(!entry.example.is_empty());
        }
    }

    #[test]
    fn completes_prefixes_with_ranking_and_prefix_stripping() {
        let fig = complete_typst_prefix("#fig", 5);
        assert!(!fig.is_empty());
        assert_eq!(fig[0].name, "#figure");

        let bare_fig = complete_typst_prefix("figure", 5);
        assert_eq!(bare_fig[0].name, "#figure");

        let set_page = complete_typst_prefix("#set pa", 5);
        assert!(set_page.iter().any(|e| e.name == "#set page"));
        assert!(set_page.iter().any(|e| e.name == "#set par"));

        let math_int = complete_typst_prefix("math.int", 5);
        assert_eq!(math_int[0].name, "math.integral");

        let bare_int = complete_typst_prefix("integral", 5);
        assert_eq!(bare_int[0].name, "math.integral");

        assert!(complete_typst_prefix("page", 0).is_empty());
    }

    #[test]
    fn looks_up_exact_hover_docs_and_extracts_trailing_identifiers() {
        assert_eq!(lookup_typst_doc("#set page").unwrap().name, "#set page");
        assert_eq!(lookup_typst_doc("set   page").unwrap().name, "#set page");
        assert_eq!(lookup_typst_doc("figure").unwrap().name, "#figure");
        assert_eq!(lookup_typst_doc("#figure").unwrap().name, "#figure");
        assert_eq!(
            lookup_typst_doc("math.integral").unwrap().name,
            "math.integral"
        );
        assert_eq!(lookup_typst_doc("integral").unwrap().name, "math.integral");
        assert!(lookup_typst_doc("nonexistent_cmd_xyz").is_none());

        assert_eq!(
            extract_identifier_at_end("Hello #fig").as_deref(),
            Some("#fig")
        );
        assert_eq!(
            extract_identifier_at_end("#set pa").as_deref(),
            Some("#set pa")
        );
        assert_eq!(
            extract_identifier_at_end("$ math.int").as_deref(),
            Some("math.int")
        );
        assert_eq!(
            extract_identifier_at_end("See @sec:intro").as_deref(),
            Some("@sec:intro")
        );
        assert_eq!(extract_identifier_at_end("hello   "), None);
    }

    #[test]
    fn template_gallery_has_12_valid_universe_templates() {
        let gallery = typst_template_gallery();
        assert!(
            gallery.len() >= 12,
            "expected >= 12 templates, got {}",
            gallery.len()
        );

        let mut ids = HashSet::new();
        for tmpl in gallery {
            assert!(ids.insert(tmpl.id), "duplicate template id `{}`", tmpl.id);
            assert!(
                PackageSpec::parse(tmpl.package_spec).is_ok(),
                "invalid package spec `{}` for template `{}`",
                tmpl.package_spec,
                tmpl.id
            );
            assert!(!tmpl.import_snippet.is_empty());
            assert!(!tmpl.starter_document.is_empty());
        }
    }

    #[test]
    fn extracts_tidy_doc_comments_for_functions_variables_and_code_blocks() {
        let source = r##"
/// Renders a highlighted callout box.
/// - title (content): Banner heading text
/// - accent (color): Border accent color
#let callout(title: [Note], accent: blue, body) = block(
  stroke: (left: 2pt + accent),
  [*#title* #body],
)

/// Primary brand accent used across headings.
#let brand-primary = rgb("#2563eb")

#{
  /// Computes a weighted score inside a code block.
  /// - base (float): Raw score
  /// - weight (float): Multiplier
  let weighted-score(
    base,
    weight: 1.0,
  ) = base * weight
}

#let undocumented(x) = x + 1
#let callout-extra(x) = x
"##;

        let fn_doc =
            extract_tidy_doc_comment(source, "#callout").expect("expected tidy doc for #callout");
        assert!(
            fn_doc.starts_with("```typst\n#let callout(title: [Note], accent: blue, body)\n```")
        );
        assert!(fn_doc.contains("Renders a highlighted callout box."));
        assert!(fn_doc.contains("- title (content): Banner heading text"));

        let var_doc = extract_tidy_doc_comment(source, "brand-primary")
            .expect("expected tidy doc for variable");
        assert!(var_doc.contains("#let brand-primary = rgb(\"#2563eb\")"));
        assert!(var_doc.contains("Primary brand accent used across headings."));

        let code_fn_doc = extract_tidy_doc_comment(source, "weighted-score")
            .expect("expected tidy doc for code-block let function");
        assert!(code_fn_doc.contains("let weighted-score(base, weight: 1.0)"));
        assert!(code_fn_doc.contains("Computes a weighted score inside a code block."));

        assert!(extract_tidy_doc_comment(source, "undocumented").is_none());
        assert!(extract_tidy_doc_comment(source, "call").is_none());
        assert!(extract_tidy_doc_comment(source, "").is_none());
    }

    #[test]
    fn builds_rich_typst_hover_markdown_with_params_examples_and_evaluated_value() {
        let figure = lookup_typst_doc("#figure").expect("#figure doc");
        let md = build_rich_typst_hover_markdown(figure, None);
        assert!(!md.contains("**Evaluated value**"));
        assert!(md.contains(&format!("```typst\n{}\n```", figure.signature)));
        assert!(md.contains(figure.summary));
        assert!(md.contains(figure.details));
        assert!(md.contains("**Parameters**"));
        assert!(md.contains("- `body`: positional"));
        assert!(md.contains("- `caption`: content"));
        assert!(md.contains("**Example**"));
        assert!(md.contains(&format!("```typst\n{}\n```", figure.example)));
        assert!(!md.contains('\u{2014}'));

        let with_eval = build_rich_typst_hover_markdown(figure, Some("figure(..)"));
        assert!(with_eval.starts_with("**Evaluated value**\n\n```typst\nfigure(..)\n```\n\n---"));

        // Evaluated value equal to signature or blank should be omitted.
        let same_sig = build_rich_typst_hover_markdown(figure, Some(figure.signature));
        assert!(!same_sig.contains("**Evaluated value**"));
        let blank_eval = build_rich_typst_hover_markdown(figure, Some("   "));
        assert!(!blank_eval.contains("**Evaluated value**"));

        // Nested parens inside parameter types stay intact (`center: (x, y)`).
        let radial = lookup_typst_doc("#gradient.radial").expect("#gradient.radial doc");
        let radial_md = build_rich_typst_hover_markdown(radial, None);
        assert!(radial_md.contains("- `..stops`: variadic"));
        assert!(radial_md.contains("- `center`: (x, y)"));

        // Zero-arg command omits the Parameters heading cleanly.
        let parbreak = lookup_typst_doc("#parbreak").expect("#parbreak doc");
        let parbreak_md = build_rich_typst_hover_markdown(parbreak, None);
        assert!(!parbreak_md.contains("**Parameters**"));
        assert!(parbreak_md.contains("**Example**"));

        // `#page` resolves to `#set page` via fallback lookup.
        assert_eq!(lookup_typst_doc("#page").unwrap().name, "#set page");
    }
}
