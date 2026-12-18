//! Authentic Typst vector SVG glyph catalog for the Typst Studio Symbol Picker.
//!
//! Mirrors VS Code Tinymist's Symbol View (`tinymist.showSymbolView`) by compiling every entry in
//! [`crate::tools::typst_symbol_catalog`] in a single in-process Typst math typesetting pass with
//! `New Computer Modern Math` and exporting vector `<svg>` glyph outlines via `typst-svg`.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, World};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;
use typst_svg::SvgOptions;

use crate::in_process::{run_on_large_stack, shared_font_store, shared_library};
use crate::tools::{SymbolEntry, typst_symbol_catalog};

/// Uniform square Typst SVG canvas size in points (`pt`) for every symbol tile.
///
/// The compiled vector artwork fills up to `95%` (`22.8pt` inside `24pt`) so the UI's user-configurable
/// `Symbol Fill (%)` setting (default `92%`, range `50%..=100%`) controls visual box fill live on the GPU
/// without ever recompiling SVGs, while keeping true relative typographic proportions (`dot.op` vs
/// `alpha` vs `Gamma` vs `integral` vs `arrow.l.r.double.long`).
const SYMBOL_PAGE_SIZE_PT: f32 = 24.0;

/// Base Typst math font size in points (`pt`) inside the `24pt x 24pt` square canvas.
const SYMBOL_FONT_SIZE_PT: f32 = 20.5;

/// Safe maximum width inside the `24pt x 24pt` canvas (`3.0pt` horizontal margin per side so
/// italic swashes on double/surface integrals, wide long arrows, and wide glyph ink overhangs
/// never touch the SVG edge).
const SYMBOL_FIT_LIMIT_W_PT: f32 = 18.0;

/// Safe maximum height inside the `24pt x 24pt` canvas (`3.6pt` vertical margin per side so
/// tall integrals, stacked relations, musical accidentals, and stacked accents never touch the edge).
const SYMBOL_FIT_LIMIT_H_PT: f32 = 16.8;

/// Typographic em-strut height in points (`0.75em` ascent + `0.25em` descent centered on the
/// OpenType `MATH` axis) matching `SYMBOL_FONT_SIZE_PT` so Greek letters share a consistent
/// baseline while `degree` vs `compose` preserve distinct vertical positions.
const SYMBOL_STRUT_HEIGHT_PT: f32 = 20.5;

/// Typographic em-strut baseline descent in points (`0.25em` of `SYMBOL_STRUT_HEIGHT_PT`).
const SYMBOL_STRUT_BASELINE_PT: f32 = 5.125;

/// Pre-rendered vector `<svg>` markup and inline `data:image/svg+xml;base64,...` URI for one symbol.
#[derive(Debug, Clone)]
struct SymbolSvgAsset {
    svg: Box<str>,
    data_uri: Box<str>,
}

/// Minimal zero-disk in-memory [`typst::World`] backed by [`shared_font_store`] and [`shared_library`].
struct SymbolCatalogWorld {
    main_id: FileId,
    source: Source,
    library: Arc<LazyHash<Library>>,
    fonts: Arc<FontStore>,
}

impl SymbolCatalogWorld {
    fn new(source_text: String) -> Self {
        let vpath = VirtualPath::new("symbol_catalog.typ").expect("static virtual path is valid");
        let main_id = FileId::new(RootedPath::new(VirtualRoot::Project, vpath));
        let source = Source::new(main_id, source_text);
        Self {
            main_id,
            source,
            library: Arc::clone(shared_library()),
            fonts: Arc::clone(shared_font_store()),
        }
    }
}

impl World for SymbolCatalogWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_id {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(PathBuf::from("symbol_catalog.typ")))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main_id {
            Ok(Bytes::from_string(self.source.text().to_owned()))
        } else {
            Err(FileError::NotFound(PathBuf::from("symbol_catalog.typ")))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

static SYMBOL_SVG_CACHE: OnceLock<HashMap<&'static str, SymbolSvgAsset>> = OnceLock::new();

/// Returns `true` when the process-wide Typst SVG symbol glyph cache is already initialized.
#[must_use]
pub fn is_typst_symbol_svg_cache_warm() -> bool {
    SYMBOL_SVG_CACHE.get().is_some()
}

/// Eagerly initializes the process-wide authentic Typst SVG symbol glyph cache.
///
/// Safe to call from a background worker thread during editor or Typst Studio startup so opening
/// the Symbol Picker grid renders immediately with zero compilation delay.
pub fn warm_typst_symbol_svg_cache() {
    let _ = symbol_svg_catalog();
}

/// Returns the authentic Typst-rendered vector `<svg ...>...</svg>` markup for `typst_name`,
/// or `None` if `typst_name` is not in [`typst_symbol_catalog`].
#[must_use]
pub fn typst_symbol_svg(typst_name: &str) -> Option<&'static str> {
    symbol_svg_catalog()
        .get(typst_name)
        .map(|asset| &*asset.svg)
}

/// Returns the cached `"data:image/svg+xml;base64,..."` URI for `typst_name` rendered by Typst's
/// math engine (`New Computer Modern Math` + `typst-svg`), or `None` if unknown.
#[must_use]
pub fn typst_symbol_svg_data_uri(typst_name: &str) -> Option<&'static str> {
    symbol_svg_catalog()
        .get(typst_name)
        .map(|asset| &*asset.data_uri)
}

/// Abbreviates verbose Typst symbol identifiers (`> 10` characters) without dropping distinguishing
/// suffixes so adjacent arrow, integral, delimiter, and relation tiles remain distinct and readable.
#[must_use]
pub fn compact_symbol_tile_label(typst_name: &str) -> String {
    if typst_name.len() <= 10 {
        return typst_name.to_owned();
    }
    let raw_parts: Vec<&str> = typst_name.split('.').collect();
    let multi_hop = raw_parts.len() >= 4;
    let mut parts: Vec<&str> = Vec::with_capacity(raw_parts.len());
    let mut idx = 0usize;
    while idx < raw_parts.len() {
        if multi_hop && idx + 1 < raw_parts.len() {
            match (raw_parts[idx], raw_parts[idx + 1]) {
                ("l", "r") => {
                    parts.push("lr");
                    idx += 2;
                    continue;
                }
                ("t", "b") => {
                    parts.push("tb");
                    idx += 2;
                    continue;
                }
                _ => {}
            }
        }
        let mapped = match raw_parts[idx] {
            "arrow" => "arr",
            "arrows" => "arrs",
            "arrowhead" => "arrhd",
            "integral" => "int",
            "double" => "dbl",
            "triple" => "trp",
            "harpoon" => "hrp",
            "harpoons" => "hrps",
            "triangle" => "tri",
            "bracket" => "brk",
            "brace" => "brc",
            "paren" => "par",
            "chevron" => "chv",
            "mustache" => "mstch",
            "squiggly" => "sqg",
            "stroked" => "str",
            "filled" => "fil",
            "circle" => "cir",
            "ellipse" => "ell",
            "parallelogram" => "prlg",
            "times" => "tms",
            "square" => "sq",
            "diamond" => "dia",
            "lozenge" => "loz",
            "pentagon" => "pent",
            "hexagon" => "hex",
            "epsilon" => "eps",
            "subset" => "sub",
            "supset" => "sup",
            "tilde" => "tld",
            "equiv" => "eqv",
            "nequiv" => "neqv",
            "approx" => "apx",
            "napprox" => "napx",
            "slant" => "slnt",
            "slanted" => "slnt",
            "parallel" => "parl",
            "divides" => "divd",
            "dagger" => "dag",
            "angle" => "ang",
            "spheric" => "sphr",
            "spatial" => "sptl",
            "azimuth" => "azim",
            "twohead" if multi_hop => "2h",
            "twohead" => "2hd",
            "dashed" => "dsh",
            "dotted" => "dtd",
            "closed" => "cls",
            "nested" => "nst",
            "rounded" => "rnd",
            "struck" => "stk",
            "dstruck" if multi_hop => "ds",
            "dstruck" => "dstk",
            "tail" if multi_hop => "tl",
            "three" => "3",
            "four" => "4",
            "reduce" => "red",
            "quarter" => "qtr",
            "eighth" => "8th",
            "sixteenth" => "16th",
            "beamed" => "bmd",
            "multiple" => "mult",
            "measure" => "msr",
            "spade" => "spd",
            "heart" => "hrt",
            "club" => "clb",
            "nobreak" => "nbrk",
            "narrow" => "nrw",
            "errorbar" => "errb",
            "control" => "ctrl",
            "gender" => "gnd",
            "female" => "fem",
            "intersex" => "isx",
            "stroke" => "stk",
            "bowtie" => "bwt",
            "hourglass" => "hrg",
            "standby" => "stby",
            "checkmark" => "chk",
            "crossmark" => "xmk",
            "trademark" => "tm",
            "registered" => "reg",
            "service" => "svc",
            "copyright" => "cpy",
            "interleave" => "intlv",
            "interrobang" => "intbg",
            "complement" => "cmpl",
            "underscore" => "uscr",
            "backslash" => "bslh",
            "permyriad" => "pmyr",
            "permille" => "pml",
            "philippine" => "php",
            "currency" => "cur",
            "incomplete" => "incmp",
            "infinity" => "inf",
            "emptyset" => "emp",
            "nothing" => "nth",
            "medium" => "med",
            "small" => "sm",
            "heavy" => "hvy",
            "light" => "lgt",
            "public" => "pub",
            "single" => "sng",
            "serif" => "srf",
            "curly" => "crl",
            "right" => "rt",
            "long" if multi_hop => "lg",
            other => other,
        };
        parts.push(mapped);
        idx += 1;
    }
    parts.join(".")
}

/// Builds a hover tooltip label for a symbol tile using `|` separators (`name | description (U+XXXX)`).
#[must_use]
pub fn format_symbol_tooltip(typst_name: &str, description: &str, unicode: &str) -> String {
    let codepoints: Vec<String> = unicode
        .chars()
        .map(|ch| format!("U+{:04X}", u32::from(ch)))
        .collect();
    let clean_desc = description.replace(['\u{00B7}', '\u{2014}'], ":");
    if codepoints.is_empty() {
        format!("{typst_name} | {clean_desc}")
    } else {
        format!("{typst_name} | {clean_desc} ({})", codepoints.join(" "))
    }
}

fn symbol_svg_catalog() -> &'static HashMap<&'static str, SymbolSvgAsset> {
    SYMBOL_SVG_CACHE.get_or_init(build_symbol_svg_catalog)
}

fn build_symbol_svg_catalog() -> HashMap<&'static str, SymbolSvgAsset> {
    let catalog = typst_symbol_catalog();
    let source = build_batch_typst_source(catalog);
    let compiled = run_on_large_stack(move || {
        let world = SymbolCatalogWorld::new(source);
        let warned = typst::compile::<PagedDocument>(&world);
        (world, warned)
    });

    let Ok((_world, warned)) = compiled else {
        log::error!("Typst symbol SVG catalog compilation worker panicked");
        return HashMap::new();
    };

    let Ok(doc) = warned.output else {
        log::error!("Typst symbol SVG catalog failed to compile");
        return HashMap::new();
    };

    let pages = doc.pages();
    if pages.len() != catalog.len() {
        log::error!(
            "Typst symbol SVG catalog page count mismatch: got {}, expected {}",
            pages.len(),
            catalog.len()
        );
        return HashMap::new();
    }

    let svg_opts = SvgOptions::default();
    let mut map = HashMap::with_capacity(catalog.len());
    for (entry, page) in catalog.iter().zip(pages.iter()) {
        let svg_str = typst_svg::svg(page, &svg_opts);
        let encoded = base64::engine::general_purpose::STANDARD.encode(svg_str.as_bytes());
        let uri = format!("data:image/svg+xml;base64,{encoded}");
        map.insert(
            entry.typst_name,
            SymbolSvgAsset {
                svg: svg_str.into_boxed_str(),
                data_uri: uri.into_boxed_str(),
            },
        );
    }
    map
}

fn build_batch_typst_source(catalog: &[SymbolEntry]) -> String {
    let mut src = String::with_capacity(catalog.len() * 52 + 1024);
    let font_stack = "(\"New Computer Modern Math\", \"New Computer Modern\", \"DejaVu Sans\", \"Segoe UI Symbol\", \"Segoe UI Historic\", \"Cambria Math\", \"Nirmala UI\", \"Leelawadee UI\", \"Ebrima\", \"Noto Sans\", \"Yu Gothic\", \"Arial\")";
    let _ = writeln!(
        src,
        "#set page(width: {SYMBOL_PAGE_SIZE_PT}pt, height: {SYMBOL_PAGE_SIZE_PT}pt, margin: 0pt, fill: none)"
    );
    let _ = writeln!(
        src,
        "#set text(font: {font_stack}, size: {SYMBOL_FONT_SIZE_PT}pt, fill: rgb(\"#000000\"))"
    );
    let _ = writeln!(src, "#show math.equation: set text(font: {font_stack})");
    let _ = writeln!(
        src,
        "#let strut = box(width: 0pt, height: {SYMBOL_STRUT_HEIGHT_PT}pt, baseline: {SYMBOL_STRUT_BASELINE_PT}pt)"
    );
    let _ = writeln!(
        src,
        "#let sym-tile(raw, dy: 0pt, shrink: 1.0) = {{\n  let m = measure(raw)\n  let sx = if m.width > {SYMBOL_FIT_LIMIT_W_PT}pt {{ {SYMBOL_FIT_LIMIT_W_PT}pt / m.width }} else {{ 1.0 }}\n  let sy = if m.height > {SYMBOL_FIT_LIMIT_H_PT}pt {{ {SYMBOL_FIT_LIMIT_H_PT}pt / m.height }} else {{ 1.0 }}\n  let factor = calc.min(sx, sy) * shrink\n  if factor < 0.999 {{\n    place(center + horizon, dy: dy, scale(x: factor * 100%, y: factor * 100%, reflow: true, raw))\n  }} else {{\n    place(center + horizon, dy: dy)[#strut#raw]\n  }}\n}}"
    );
    let _ = writeln!(src, "#context {{");
    for (idx, entry) in catalog.iter().enumerate() {
        if idx > 0 {
            let _ = writeln!(src, "  pagebreak()");
        }
        if let Some(noprint_label) = noprint_symbol_label(entry.typst_name) {
            let _ = writeln!(
                src,
                "  sym-tile($italic(\"{noprint_label}\")$, shrink: 0.92)"
            );
            continue;
        }
        let expr = symbol_typst_math_expr(entry);
        if is_diacritic_accent_symbol(entry.typst_name) || entry.typst_name == "angstrom" {
            let _ = writeln!(src, "  sym-tile(${expr}$, dy: 2.0pt, shrink: 0.90)");
        } else if let Some((dy, shrink)) = symbol_tile_fit_override(entry.typst_name) {
            if dy.abs() > f32::EPSILON {
                let _ = writeln!(src, "  sym-tile(${expr}$, dy: {dy}pt, shrink: {shrink})");
            } else {
                let _ = writeln!(src, "  sym-tile(${expr}$, shrink: {shrink})");
            }
        } else {
            let _ = writeln!(src, "  sym-tile(${expr}$)");
        }
    }
    let _ = writeln!(src, "}}");
    src
}

/// Optional `(dy_pt, shrink)` override for glyphs whose visual ink overhangs typographic advance
/// metrics or exceeds the default em-strut height (tall fences, stacked relations, wide braces,
/// microtonal accidentals, and tall gender/astronomical glyphs).
fn symbol_tile_fit_override(typst_name: &str) -> Option<(f32, f32)> {
    match typst_name {
        "integral.double" | "integral.triple" | "integral.quad" | "integral.surf"
        | "integral.vol" | "product" | "product.co" => Some((0.0, 0.88)),
        "brace.b" | "shell.b" => Some((-2.5, 0.72)),
        "arrows.lll" | "arrows.rrr" => Some((0.0, 0.68)),
        "shell.t"
        | "square.stroked.dotted"
        | "angle.azimuth"
        | "angzarr"
        | "taka"
        | "earth.alt"
        | "uranus" => Some((0.0, 0.82)),
        "fence.l"
        | "fence.l.double"
        | "fence.r"
        | "fence.r.double"
        | "mustache.l"
        | "mustache.r"
        | "gt.eq.lt"
        | "lt.eq.gt"
        | "lt.napprox"
        | "prec.approx"
        | "prec.napprox"
        | "succ.approx"
        | "succ.napprox"
        | "flat.quarter"
        | "natural.b"
        | "sharp.b"
        | "sharp.quarter"
        | "sharp.t"
        | "harpoon.tl.bl"
        | "harpoon.tr.br"
        | "gender.male.stroke"
        | "gender.male.stroke.t"
        | "gender.trans" => Some((0.0, 0.78)),
        _ => None,
    }
}

/// Tinymist `NOPRINT_SYMBOLS` display text for invisible control and whitespace symbols.
fn noprint_symbol_label(typst_name: &str) -> Option<&'static str> {
    match typst_name {
        "space" => Some("\u{2423}"),
        "space.nobreak" => Some("nbsp"),
        "space.nobreak.narrow" => Some("nnbsp"),
        "space.en" => Some("ensp"),
        "space.quad" => Some("emsp"),
        "space.third" => Some("\u{2153}emsp"),
        "space.quarter" => Some("\u{00BC}emsp"),
        "space.sixth" => Some("\u{2159}emsp"),
        "space.med" => Some("mmsp"),
        "space.fig" => Some("numsp"),
        "space.punct" => Some("punctsp"),
        "space.thin" => Some("thinsp"),
        "space.hair" => Some("hairsp"),
        "wj" => Some("wj"),
        "zwj" => Some("zwj"),
        "zwnj" => Some("zwnj"),
        "zws" => Some("zwsp"),
        "lrm" => Some("lrm"),
        "rlm" => Some("rlm"),
        "hyph.soft" => Some("shy"),
        _ => None,
    }
}

/// Returns `true` for standalone diacritics and combining marks rendered over a dotted-circle base (`◌`).
fn is_diacritic_accent_symbol(typst_name: &str) -> bool {
    matches!(
        typst_name,
        "acute"
            | "acute.double"
            | "breve"
            | "caron"
            | "hat"
            | "diaer"
            | "grave"
            | "macron"
            | "dot.double"
            | "dot.triple"
            | "dot.quad"
    )
}

/// Maps a [`SymbolEntry`] from [`typst_symbol_catalog`] to an inline Typst math expression (`$...$`).
fn symbol_typst_math_expr(entry: &SymbolEntry) -> String {
    match entry.typst_name {
        "hat" => "hat(\u{25CC})".to_owned(),
        "macron" => "macron(\u{25CC})".to_owned(),
        "breve" => "breve(\u{25CC})".to_owned(),
        "caron" => "caron(\u{25CC})".to_owned(),
        "acute" => "acute(\u{25CC})".to_owned(),
        "acute.double" => "accent(\u{25CC}, \u{030B})".to_owned(),
        "grave" => "grave(\u{25CC})".to_owned(),
        "diaer" => "diaer(\u{25CC})".to_owned(),
        "dot.double" => "dot.double(\u{25CC})".to_owned(),
        "dot.triple" => "dot.triple(\u{25CC})".to_owned(),
        "dot.quad" => "dot.quad(\u{25CC})".to_owned(),
        other => format!("#sym.{other}"),
    }
}

#[cfg(test)]
mod tests {
    use typst::WorldExt as _;
    use typst::layout::{Frame, FrameItem};

    use super::*;

    fn collect_glyph_stats(
        frame: &Frame,
        glyph_count: &mut usize,
        notdef_count: &mut usize,
        shape_count: &mut usize,
    ) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(group) => {
                    collect_glyph_stats(&group.frame, glyph_count, notdef_count, shape_count);
                }
                FrameItem::Text(text) => {
                    for g in &text.glyphs {
                        *glyph_count += 1;
                        if g.id == 0 {
                            *notdef_count += 1;
                        }
                    }
                }
                FrameItem::Shape(_, _) => {
                    *shape_count += 1;
                }
                _ => {}
            }
        }
    }

    #[test]
    fn all_official_catalog_symbols_render_authentic_typst_svg_glyphs() {
        let catalog = typst_symbol_catalog();
        assert!(
            catalog.len() >= 1000,
            "expected >= 1000 official Typst 0.15.1 symbols, got {}",
            catalog.len()
        );

        let source = build_batch_typst_source(catalog);
        let world = SymbolCatalogWorld::new(source);
        let started = std::time::Instant::now();
        let warned = typst::compile::<PagedDocument>(&world);
        let compile_ms = started.elapsed().as_millis();
        eprintln!(
            "compiled {} official Typst symbols in {compile_ms} ms",
            catalog.len()
        );

        if !warned.warnings.is_empty() {
            let msgs: Vec<String> = warned
                .warnings
                .iter()
                .map(|w| format!("{:?}: {}", w.span, w.message))
                .collect();
            panic!(
                "symbol catalog emitted Typst warnings:\n{}",
                msgs.join("\n")
            );
        }

        let doc = match warned.output {
            Ok(doc) => doc,
            Err(errs) => {
                let src = world.source.clone();
                let msgs: Vec<String> = errs
                    .iter()
                    .map(|e| {
                        let line_info = world
                            .range(e.span)
                            .and_then(|r| src.lines().byte_to_line(r.start))
                            .map(|line_idx| {
                                let sym_idx = line_idx.saturating_sub(1);
                                let sym_name =
                                    catalog.get(sym_idx).map_or("<header>", |s| s.typst_name);
                                format!("line {} (sym #{sym_idx} `{sym_name}`)", line_idx + 1)
                            })
                            .unwrap_or_else(|| "unknown span".to_owned());
                        format!("{line_info}: {}", e.message)
                    })
                    .collect();
                panic!(
                    "symbol catalog failed Typst compilation:\n{}",
                    msgs.join("\n")
                );
            }
        };

        assert_eq!(
            doc.pages().len(),
            catalog.len(),
            "expected strictly 1 page per symbol"
        );

        let mut bad_glyphs = Vec::new();
        for (idx, (entry, page)) in catalog.iter().zip(doc.pages().iter()).enumerate() {
            let mut glyphs = 0usize;
            let mut notdefs = 0usize;
            let mut shapes = 0usize;
            collect_glyph_stats(&page.frame, &mut glyphs, &mut notdefs, &mut shapes);
            if glyphs + shapes == 0 {
                bad_glyphs.push(format!(
                    "symbol #{idx} `{}` produced empty frame",
                    entry.typst_name
                ));
            }
            if notdefs > 0 {
                bad_glyphs.push(format!(
                    "symbol #{idx} `{}` ({}) rendered with .notdef glyph id 0",
                    entry.typst_name, entry.unicode
                ));
            }
        }
        assert!(
            bad_glyphs.is_empty(),
            "found {} symbols with missing/empty glyphs:\n{}",
            bad_glyphs.len(),
            bad_glyphs.join("\n")
        );

        let render_opts = typst_render::RenderOptions {
            pixel_per_pt: typst::utils::Scalar::new(2.0),
            render_bleed: false,
        };
        let mut clipped = Vec::new();
        for (idx, (entry, page)) in catalog.iter().zip(doc.pages().iter()).enumerate() {
            let pixmap = typst_render::render(page, &render_opts);
            let w = pixmap.width() as usize;
            let h = pixmap.height() as usize;
            let data = pixmap.data();
            let mut visible_px = 0usize;
            let mut edge_ink = false;
            for y in 0..h {
                for x in 0..w {
                    let alpha = data[(y * w + x) * 4 + 3];
                    if alpha > 8 {
                        visible_px += 1;
                        if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                            edge_ink = true;
                        }
                    }
                }
            }
            if visible_px == 0 {
                clipped.push(format!(
                    "symbol #{idx} `{}` rasterized 0 visible pixels",
                    entry.typst_name
                ));
            }
            if edge_ink {
                clipped.push(format!(
                    "symbol #{idx} `{}` touches/clips canvas edge",
                    entry.typst_name
                ));
            }
        }
        assert!(
            clipped.is_empty(),
            "found {} clipped or blank symbols:\n{}",
            clipped.len(),
            clipped.join("\n")
        );

        warm_typst_symbol_svg_cache();
        for entry in catalog {
            let svg = typst_symbol_svg(entry.typst_name)
                .unwrap_or_else(|| panic!("missing SVG for `{}`", entry.typst_name));
            assert!(
                svg.starts_with("<svg") && (svg.contains("<path") || svg.contains("<use")),
                "unexpected SVG markup for `{}`: {svg}",
                entry.typst_name
            );
            let uri = typst_symbol_svg_data_uri(entry.typst_name)
                .unwrap_or_else(|| panic!("missing SVG data URI for `{}`", entry.typst_name));
            assert!(
                uri.starts_with("data:image/svg+xml;base64,"),
                "unexpected data URI prefix for `{}`",
                entry.typst_name
            );
        }

        assert_ne!(
            typst_symbol_svg("phi"),
            typst_symbol_svg("phi.alt"),
            "phi and phi.alt must render distinct Typst NewCM Math glyph outlines"
        );
        assert_ne!(
            typst_symbol_svg("epsilon"),
            typst_symbol_svg("epsilon.alt"),
            "epsilon and epsilon.alt must render distinct Typst NewCM Math glyph outlines"
        );
        assert_ne!(
            typst_symbol_svg("degree"),
            typst_symbol_svg("compose"),
            "degree and compose must preserve distinct typographic vertical positions and outlines"
        );
        // Verify Tinymist NOPRINT_SYMBOLS (spaces, invisible controls, soft hyphen) render distinct SVGs.
        for noprint in [
            "space",
            "space.nobreak",
            "space.quad",
            "wj",
            "zws",
            "hyph.soft",
        ] {
            let svg = typst_symbol_svg(noprint)
                .unwrap_or_else(|| panic!("missing SVG for noprint symbol `{noprint}`"));
            assert!(
                svg.starts_with("<svg") && (svg.contains("<path") || svg.contains("<use")),
                "noprint symbol `{noprint}` must render visible SVG artwork"
            );
        }
        assert_ne!(
            typst_symbol_svg("space.nobreak"),
            typst_symbol_svg("space.quad"),
            "distinct noprint space labels must produce distinct SVG artwork"
        );
        // Spot-check newly covered official Tinymist categories (control pictures, currency, music,
        // astronomical, double-struck, Cyrillic, Hebrew, miscellany).
        for sample in [
            "control.nul",
            "naira",
            "euro",
            "note.quarter",
            "earth",
            "AA",
            "sha",
            "aleph",
            "gender.female",
        ] {
            let svg =
                typst_symbol_svg(sample).unwrap_or_else(|| panic!("missing SVG for `{sample}`"));
            assert!(
                svg.starts_with("<svg") && (svg.contains("<path") || svg.contains("<use")),
                "sample symbol `{sample}` must render visible SVG artwork"
            );
        }
        assert!(is_typst_symbol_svg_cache_warm());
        assert_eq!(typst_symbol_svg("nonexistent.symbol.xyz"), None);
    }

    #[test]
    fn compact_symbol_tile_labels_and_tooltips_are_unique_across_all_catalog_symbols() {
        let catalog = typst_symbol_catalog();
        assert!(catalog.len() >= 1000);
        let mut seen = std::collections::HashSet::with_capacity(catalog.len());
        let mut over_budget = Vec::new();
        let mut dupes = Vec::new();
        for entry in catalog {
            let label = compact_symbol_tile_label(entry.typst_name);
            if entry.typst_name.len() <= 10 {
                assert_eq!(label, entry.typst_name);
            }
            if label.chars().count() > 16 {
                over_budget.push(format!(
                    "`{label}` ({} chars) for `{}`",
                    label.chars().count(),
                    entry.typst_name
                ));
            }
            if !seen.insert(label.clone()) {
                dupes.push(format!("duplicate `{label}` for `{}`", entry.typst_name));
            }

            let tip = format_symbol_tooltip(entry.typst_name, entry.description, entry.unicode);
            assert!(
                tip.contains(" | ") && tip.contains("U+"),
                "unexpected tooltip format `{tip}`"
            );
            assert!(
                !tip.contains('\u{00B7}') && !tip.contains('\u{2014}'),
                "tooltip `{tip}` must not contain centered dots or em dashes"
            );
        }
        assert!(
            over_budget.is_empty(),
            "compact labels exceeding budget:\n{}",
            over_budget.join("\n")
        );
        assert!(
            dupes.is_empty(),
            "duplicate compact labels:\n{}",
            dupes.join("\n")
        );
    }
}
