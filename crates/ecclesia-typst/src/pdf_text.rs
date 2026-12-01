//! Pure-Rust Typst PDF text & bounding-box extractor powering native text selection and copy
//! directly on Typst preview pages (matching VS Code Tinymist's preview text layer).
//!
//! Typst compiles extraordinarily clean PDF 1.7 streams (`FlateDecode`) with exact per-glyph
//! `/ToUnicode` CMaps (`beginbfchar` / `beginbfrange`), font `/W` glyph advance widths, and exact
//! `cm` / `Tm` placement matrices in Typst points (`1 pt = 1/72 in`). Parsing these directly in
//! pure Rust gives per-run and per-character bounding rectangles with zero browser or C library
//! overhead.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use ecclesia_net::{NetGate, NetworkMode};
use flate2::read::ZlibDecoder;

use crate::backend::{apply_offline_env, configure_background_command};

/// A single positioned text run extracted from a compiled Typst page (in top-left Typst points).
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    /// Decoded UTF-8 text of this run.
    pub text: String,
    /// Left X coordinate in Typst points from page left edge.
    pub x_pt: f32,
    /// Top Y coordinate in Typst points from page top edge.
    pub y_pt: f32,
    /// Rendered width of the text run in Typst points.
    pub width_pt: f32,
    /// Rendered line height (≈ `font_size_pt * 1.15`) in Typst points.
    pub height_pt: f32,
    /// Font size in Typst points.
    pub font_size_pt: f32,
}

impl TextRun {
    /// Right edge X coordinate in Typst points.
    #[must_use]
    pub fn max_x(&self) -> f32 {
        self.x_pt + self.width_pt
    }

    /// Bottom edge Y coordinate in Typst points.
    #[must_use]
    pub fn max_y(&self) -> f32 {
        self.y_pt + self.height_pt
    }

    /// Vertical midpoint Y coordinate in Typst points.
    #[must_use]
    pub fn mid_y(&self) -> f32 {
        self.y_pt + self.height_pt * 0.5
    }
}

/// Visual selection highlight rectangle on a specific preview page (in top-left Typst points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionHighlightRect {
    /// 0-based page index.
    pub page_index: usize,
    /// Left X coordinate in Typst points.
    pub x_pt: f32,
    /// Top Y coordinate in Typst points.
    pub y_pt: f32,
    /// Width in Typst points.
    pub width_pt: f32,
    /// Height in Typst points.
    pub height_pt: f32,
}

/// Extracted selectable text layer for a single Typst preview page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTextLayer {
    /// 0-based page index.
    pub page_index: usize,
    /// Page width in Typst points.
    pub width_pt: f32,
    /// Page height in Typst points.
    pub height_pt: f32,
    /// Positioned text runs ordered in natural reading order (top-to-bottom, left-to-right).
    pub runs: Vec<TextRun>,
}

impl PageTextLayer {
    /// Selects all text and highlight rectangles between drag anchor `(x0, y0)` and drag end
    /// `(x1, y1)` on this page (in top-left Typst points).
    ///
    /// Supports both single-line partial character selection and multi-line / multi-column box
    /// selection cleanly.
    #[must_use]
    pub fn select_range(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    ) -> (String, Vec<SelectionHighlightRect>) {
        if self.runs.is_empty() {
            return (String::new(), Vec::new());
        }
        // Normalize reading direction: anchor is whichever point is earlier vertically (or left on same line).
        let same_line = (y1 - y0).abs() <= 9.0;
        let ((sx, sy), (ex, ey)) = if same_line {
            if x0 <= x1 {
                ((x0, y0), (x1, y1))
            } else {
                ((x1, y1), (x0, y0))
            }
        } else if y0 <= y1 {
            ((x0, y0), (x1, y1))
        } else {
            ((x1, y1), (x0, y0))
        };

        let mut selected_text = String::new();
        let mut rects = Vec::new();
        let mut prev_line_y: Option<f32> = None;

        for run in &self.runs {
            if run.text.is_empty() {
                continue;
            }
            let mid_y = run.mid_y();
            let top_y = run.y_pt;
            let bot_y = run.max_y();

            // Check if this run intersects the vertical span `[sy, ey]` (with small vertical tolerance).
            let in_y = if same_line {
                sy >= top_y - 4.0 && sy <= bot_y + 4.0
            } else {
                bot_y >= sy - 2.0 && top_y <= ey + 2.0
            };
            if !in_y {
                continue;
            }

            // Restrict horizontal bounds for the first/last line (or single-line drag), and also
            // respect column boundaries in multi-column layouts!
            let on_start_line = (mid_y - sy).abs() <= (run.height_pt * 0.65).max(7.0);
            let on_end_line = (mid_y - ey).abs() <= (run.height_pt * 0.65).max(7.0);

            let clip_left = if same_line || on_start_line {
                sx
            } else {
                // Multi-column guard: if drag stays entirely inside right or left half, don't grab the opposite column.
                let min_x = sx.min(ex);
                let max_x = sx.max(ex);
                if min_x > self.width_pt * 0.48 {
                    self.width_pt * 0.45
                } else if max_x < self.width_pt * 0.52 && run.x_pt > self.width_pt * 0.48 {
                    self.width_pt + 1.0
                } else {
                    0.0
                }
            };
            let clip_right = if same_line || on_end_line {
                ex
            } else {
                let max_x = sx.max(ex);
                if max_x < self.width_pt * 0.52 {
                    self.width_pt * 0.52
                } else {
                    self.width_pt
                }
            };

            if run.max_x() < clip_left || run.x_pt > clip_right {
                continue;
            }

            let (slice, hx0, hx1) = slice_run_horizontally(run, clip_left, clip_right);
            if slice.is_empty() {
                continue;
            }

            if let Some(py) = prev_line_y {
                if (run.y_pt - py).abs() > (run.height_pt * 0.55).max(6.0) {
                    if !selected_text.ends_with('\n') {
                        selected_text.push('\n');
                    }
                } else if !selected_text.is_empty()
                    && !selected_text.ends_with(' ')
                    && !slice.starts_with(' ')
                {
                    selected_text.push(' ');
                }
            }
            selected_text.push_str(slice);
            prev_line_y = Some(run.y_pt);

            rects.push(SelectionHighlightRect {
                page_index: self.page_index,
                x_pt: hx0,
                y_pt: run.y_pt,
                width_pt: (hx1 - hx0).max(2.0),
                height_pt: run.height_pt,
            });
        }

        (selected_text.trim().to_owned(), rects)
    }

    /// Selects the single word under `(x_pt, y_pt)` (used for double-click word selection).
    #[must_use]
    pub fn select_word_at(&self, x_pt: f32, y_pt: f32) -> Option<(String, SelectionHighlightRect)> {
        let run = self.runs.iter().find(|r| {
            x_pt >= r.x_pt - 3.0
                && x_pt <= r.max_x() + 3.0
                && y_pt >= r.y_pt - 3.0
                && y_pt <= r.max_y() + 3.0
        })?;
        let chars: Vec<(usize, char)> = run.text.char_indices().collect();
        if chars.is_empty() {
            return None;
        }
        let frac = ((x_pt - run.x_pt) / run.width_pt.max(1.0)).clamp(0.0, 0.9999);
        let idx = ((frac * chars.len() as f32) as usize).min(chars.len() - 1);
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        let mut lo = idx;
        while lo > 0 && is_word(chars[lo - 1].1) {
            lo -= 1;
        }
        let mut hi = idx;
        while hi + 1 < chars.len() && is_word(chars[hi + 1].1) {
            hi += 1;
        }
        let byte_start = chars[lo].0;
        let byte_end = if hi + 1 < chars.len() {
            chars[hi + 1].0
        } else {
            run.text.len()
        };
        let word = run.text[byte_start..byte_end].trim();
        if word.is_empty() {
            return None;
        }
        let n = chars.len() as f32;
        let wx0 = run.x_pt + (lo as f32 / n) * run.width_pt;
        let wx1 = run.x_pt + ((hi + 1) as f32 / n) * run.width_pt;
        Some((
            word.to_owned(),
            SelectionHighlightRect {
                page_index: self.page_index,
                x_pt: wx0,
                y_pt: run.y_pt,
                width_pt: (wx1 - wx0).max(4.0),
                height_pt: run.height_pt,
            },
        ))
    }
}

fn slice_run_horizontally(run: &TextRun, clip_left: f32, clip_right: f32) -> (&str, f32, f32) {
    let chars: Vec<(usize, char)> = run.text.char_indices().collect();
    if chars.is_empty() || run.width_pt <= 0.1 {
        return ("", run.x_pt, run.x_pt);
    }
    let n = chars.len() as f32;
    let start_frac = ((clip_left - run.x_pt) / run.width_pt).clamp(0.0, 1.0);
    let end_frac = ((clip_right - run.x_pt) / run.width_pt).clamp(0.0, 1.0);
    let start_i = (start_frac * n).floor() as usize;
    let end_i = (end_frac * n).ceil() as usize;
    let start_i = start_i.min(chars.len());
    let end_i = end_i.min(chars.len());
    if start_i >= end_i {
        return ("", run.x_pt, run.x_pt);
    }
    let byte_start = chars[start_i].0;
    let byte_end = if end_i < chars.len() {
        chars[end_i].0
    } else {
        run.text.len()
    };
    let hx0 = run.x_pt + (start_i as f32 / n) * run.width_pt;
    let hx1 = run.x_pt + (end_i as f32 / n) * run.width_pt;
    (&run.text[byte_start..byte_end], hx0, hx1)
}

/// Compiles `source` to an ephemeral PDF via `typst` and extracts per-page [`PageTextLayer`]s
/// for native preview text selection & copy.
#[must_use]
pub fn extract_typst_pdf_text_layers(
    typst_binary: &Path,
    source: &str,
    working_dir: Option<&Path>,
    net_gate: &NetGate,
) -> Vec<PageTextLayer> {
    static PDF_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = PDF_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "ecclesia_typst_pdftext_{}_{seq}",
        std::process::id()
    ));
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return Vec::new();
    }
    let pdf_path = tmp_dir.join("text_layer.pdf");
    let active_dir = working_dir.filter(|d| d.is_dir());

    let mut cmd = Command::new(typst_binary);
    cmd.arg("compile");
    let use_stdin = active_dir.is_some();
    if let Some(dir) = active_dir {
        cmd.arg("-")
            .arg(&pdf_path)
            .arg("--format")
            .arg("pdf")
            .arg("--no-pdf-tags")
            .arg("--root")
            .arg(dir)
            .arg("--font-path")
            .arg(dir)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    } else {
        let input_path = tmp_dir.join("input.typ");
        if std::fs::write(&input_path, source.as_bytes()).is_err() {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Vec::new();
        }
        cmd.arg(&input_path)
            .arg(&pdf_path)
            .arg("--format")
            .arg("pdf")
            .arg("--no-pdf-tags")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    configure_background_command(&mut cmd);
    if net_gate.mode() == NetworkMode::Offline {
        apply_offline_env(&mut cmd);
    }

    let ok = if use_stdin {
        cmd.spawn().ok().is_some_and(|mut child| {
            let stdin_h = child.stdin.take();
            let bytes = source.as_bytes();
            std::thread::scope(|s| {
                if let Some(mut stdin) = stdin_h {
                    s.spawn(move || {
                        use std::io::Write as _;
                        let _ = stdin.write_all(bytes);
                    });
                }
                child.wait().ok().is_some_and(|st| st.success())
            })
        })
    } else {
        cmd.status().ok().is_some_and(|st| st.success())
    };

    let layers = if ok {
        std::fs::read(&pdf_path)
            .ok()
            .map(|bytes| parse_pdf_text_layers(&bytes))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let _ = std::fs::remove_dir_all(&tmp_dir);
    layers
}

// ---------------------------------------------------------------------------
// Pure-Rust PDF object, ToUnicode CMap, and content-stream parser for Typst PDFs
// ---------------------------------------------------------------------------

struct PdfObj<'a> {
    header: &'a [u8],
    stream: Option<&'a [u8]>,
}

#[derive(Default)]
struct FontInfo {
    to_unicode: HashMap<u16, String>,
    /// Glyph advance widths in 1/1000 em units (indexed by 16-bit CID).
    widths: HashMap<u16, f32>,
    default_width: f32,
}

impl FontInfo {
    fn decode_cid(&self, cid: u16) -> Option<&str> {
        self.to_unicode.get(&cid).map(String::as_str)
    }

    fn width_em(&self, cid: u16) -> f32 {
        let w = self
            .widths
            .get(&cid)
            .copied()
            .unwrap_or(if self.default_width > 0.0 {
                self.default_width
            } else {
                520.0
            });
        w / 1000.0
    }
}

/// Extracts per-page [`PageTextLayer`]s from raw PDF bytes produced by Typst.
#[must_use]
pub fn parse_pdf_text_layers(pdf_bytes: &[u8]) -> Vec<PageTextLayer> {
    let objects = parse_pdf_objects(pdf_bytes);
    if objects.is_empty() {
        return Vec::new();
    }

    // Collect pages in document order via `/Type /Page` (excluding `/Type /Pages`), preserving
    // `/Pages` `/Kids` order when available.
    let page_ids = collect_ordered_page_ids(&objects);
    let mut font_cache: HashMap<u32, FontInfo> = HashMap::new();
    let mut layers = Vec::with_capacity(page_ids.len());

    for (page_index, page_obj_id) in page_ids.into_iter().enumerate() {
        let Some(page_obj) = objects.get(&page_obj_id) else {
            continue;
        };
        let header_str = String::from_utf8_lossy(page_obj.header);
        let (width_pt, height_pt) = parse_media_box(&header_str).unwrap_or((595.28, 841.89));

        // Resolve font map (`/f0 -> obj_id`) from `/Resources` (inline or indirect).
        let font_map = resolve_page_fonts(&header_str, &objects);
        for &font_obj_id in font_map.values() {
            font_cache
                .entry(font_obj_id)
                .or_insert_with(|| build_font_info(font_obj_id, &objects));
        }

        // Resolve `/Contents` stream(s).
        let content_ids = extract_contents_refs(&header_str);
        let mut combined_stream = Vec::new();
        for cid in content_ids {
            if let Some(cobj) = objects.get(&cid)
                && let Some(raw_stream) = cobj.stream
            {
                let chdr = String::from_utf8_lossy(cobj.header);
                if chdr.contains("/FlateDecode") {
                    if let Some(dec) = inflate_zlib(raw_stream) {
                        combined_stream.extend_from_slice(&dec);
                        combined_stream.push(b'\n');
                    }
                } else {
                    combined_stream.extend_from_slice(raw_stream);
                    combined_stream.push(b'\n');
                }
            }
        }

        let mut runs =
            extract_runs_from_content_stream(&combined_stream, height_pt, &font_map, &font_cache);
        // Sort in natural top-to-bottom, left-to-right reading order.
        runs.sort_by(|a, b| {
            let dy = a.y_pt - b.y_pt;
            if dy.abs() <= 4.0 {
                a.x_pt.total_cmp(&b.x_pt)
            } else {
                a.y_pt.total_cmp(&b.y_pt)
            }
        });

        layers.push(PageTextLayer {
            page_index,
            width_pt,
            height_pt,
            runs,
        });
    }

    layers
}

fn parse_pdf_objects(data: &[u8]) -> HashMap<u32, PdfObj<'_>> {
    let mut map = HashMap::new();
    let mut i = 0usize;
    let len = data.len();

    while i < len {
        // Skip whitespace/comments until a line starting with `<num> <gen> obj`.
        while i < len && matches!(data[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        let line_start = i;
        if i < len && data[i].is_ascii_digit() {
            let num_start = i;
            while i < len && data[i].is_ascii_digit() {
                i += 1;
            }
            if i < len && data[i] == b' ' {
                let obj_id: Option<u32> = std::str::from_utf8(&data[num_start..i])
                    .ok()
                    .and_then(|s| s.parse().ok());
                i += 1;
                let gen_start = i;
                while i < len && data[i].is_ascii_digit() {
                    i += 1;
                }
                if i > gen_start
                    && i + 4 <= len
                    && &data[i..i + 4] == b" obj"
                    && let Some(id) = obj_id
                {
                    let body_start = i + 4;
                    if let Some(end_rel) = find_subslice(&data[body_start..], b"endobj") {
                        let body = &data[body_start..body_start + end_rel];
                        let (header, stream) = split_obj_stream(body);
                        map.insert(id, PdfObj { header, stream });
                        i = body_start + end_rel + 6;
                        continue;
                    }
                }
            }
        }
        // Advance to next newline.
        i = line_start;
        while i < len && data[i] != b'\n' {
            i += 1;
        }
        if i < len {
            i += 1;
        }
    }
    map
}

fn split_obj_stream(body: &[u8]) -> (&[u8], Option<&[u8]>) {
    let Some(pos) = find_subslice(body, b"stream") else {
        return (body, None);
    };
    let header = &body[..pos];
    let mut s_start = pos + 6;
    if body.get(s_start) == Some(&b'\r') && body.get(s_start + 1) == Some(&b'\n') {
        s_start += 2;
    } else if body.get(s_start) == Some(&b'\n') {
        s_start += 1;
    }
    let Some(end_rel) = rfind_subslice(&body[s_start..], b"endstream") else {
        return (header, None);
    };
    let mut s_end = s_start + end_rel;
    while s_end > s_start && matches!(body[s_end - 1], b'\r' | b'\n') {
        s_end -= 1;
    }
    (header, Some(&body[s_start..s_end]))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn inflate_zlib(raw: &[u8]) -> Option<Vec<u8>> {
    let mut dec = ZlibDecoder::new(raw);
    let mut out = Vec::new();
    dec.read_to_end(&mut out).ok()?;
    Some(out)
}

fn collect_ordered_page_ids(objects: &HashMap<u32, PdfObj<'_>>) -> Vec<u32> {
    // Prefer traversing `/Type /Pages` tree from the root `/Catalog` -> `/Pages`.
    for obj in objects.values() {
        let s = String::from_utf8_lossy(obj.header);
        if (s.contains("/Type /Catalog") || s.contains("/Type/Catalog"))
            && let Some(pages_root) = extract_single_ref(&s, "/Pages")
        {
            let mut out = Vec::new();
            collect_pages_recursive(pages_root, objects, &mut out, 0);
            if !out.is_empty() {
                return out;
            }
        }
    }
    // Fallback: collect all `/Type /Page` objects sorted by object ID.
    let mut fallback: Vec<u32> = objects
        .iter()
        .filter(|(_, obj)| {
            let s = String::from_utf8_lossy(obj.header);
            (s.contains("/Type /Page") || s.contains("/Type/Page"))
                && !s.contains("/Type /Pages")
                && !s.contains("/Type/Pages")
        })
        .map(|(&id, _)| id)
        .collect();
    fallback.sort_unstable();
    fallback
}

fn collect_pages_recursive(
    node_id: u32,
    objects: &HashMap<u32, PdfObj<'_>>,
    out: &mut Vec<u32>,
    depth: u8,
) {
    if depth > 16 {
        return;
    }
    let Some(obj) = objects.get(&node_id) else {
        return;
    };
    let s = String::from_utf8_lossy(obj.header);
    if s.contains("/Type /Pages") || s.contains("/Type/Pages") {
        if let Some(kids_idx) = s.find("/Kids")
            && let Some(bracket_rel) = s[kids_idx..].find('[')
            && let Some(close_rel) = s[kids_idx + bracket_rel..].find(']')
        {
            let slice = &s[kids_idx + bracket_rel + 1..kids_idx + bracket_rel + close_rel];
            for kid in extract_all_refs(slice) {
                collect_pages_recursive(kid, objects, out, depth + 1);
            }
        }
    } else if s.contains("/Type /Page") || s.contains("/Type/Page") {
        out.push(node_id);
    }
}

fn extract_single_ref(s: &str, key: &str) -> Option<u32> {
    let idx = s.find(key)?;
    let tail = s[idx + key.len()..].trim_start();
    let mut parts = tail.split_whitespace();
    let id: u32 = parts.next()?.parse().ok()?;
    let _gen: u32 = parts.next()?.parse().ok()?;
    if parts.next()?.starts_with('R') {
        Some(id)
    } else {
        None
    }
}

fn extract_all_refs(s: &str) -> Vec<u32> {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    let mut refs = Vec::new();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if let (Ok(id), Ok(_gen)) = (tokens[i].parse::<u32>(), tokens[i + 1].parse::<u32>())
            && tokens[i + 2].starts_with('R')
        {
            refs.push(id);
            i += 3;
            continue;
        }
        i += 1;
    }
    refs
}

fn extract_contents_refs(page_hdr: &str) -> Vec<u32> {
    let Some(idx) = page_hdr.find("/Contents") else {
        return Vec::new();
    };
    let tail = page_hdr[idx + "/Contents".len()..].trim_start();
    if let Some(rest) = tail.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        return extract_all_refs(&rest[..end]);
    }
    extract_single_ref(page_hdr, "/Contents")
        .into_iter()
        .collect()
}

fn parse_media_box(page_hdr: &str) -> Option<(f32, f32)> {
    let idx = page_hdr.find("/MediaBox")?;
    let rest = &page_hdr[idx + "/MediaBox".len()..];
    let lb = rest.find('[')?;
    let rb = rest[lb..].find(']')?;
    let nums: Vec<f32> = rest[lb + 1..lb + rb]
        .split_whitespace()
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    if nums.len() >= 4 {
        Some(((nums[2] - nums[0]).abs(), (nums[3] - nums[1]).abs()))
    } else {
        None
    }
}

fn resolve_page_fonts(page_hdr: &str, objects: &HashMap<u32, PdfObj<'_>>) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    let res_text = if let Some(res_id) = extract_single_ref(page_hdr, "/Resources") {
        objects
            .get(&res_id)
            .map(|o| String::from_utf8_lossy(o.header).into_owned())
            .unwrap_or_default()
    } else {
        page_hdr.to_owned()
    };

    let font_dict_str = if let Some(font_id) = extract_single_ref(&res_text, "/Font") {
        objects
            .get(&font_id)
            .map(|o| String::from_utf8_lossy(o.header).into_owned())
            .unwrap_or_default()
    } else if let Some(fidx) = res_text.find("/Font") {
        let rest = &res_text[fidx + "/Font".len()..];
        if let Some(start) = rest.find("<<")
            && let Some(end) = rest[start..].find(">>")
        {
            rest[start..start + end + 2].to_owned()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    // Parse `/f0 12 0 R` pairs inside font dict.
    let bytes = font_dict_str.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' {
            let name_start = i + 1;
            let mut j = name_start;
            while j < bytes.len()
                && !matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'<' | b'>')
            {
                j += 1;
            }
            let name = &font_dict_str[name_start..j];
            let tail = font_dict_str[j..].trim_start();
            let mut parts = tail.split_whitespace();
            if let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(id), Ok(_gen)) = (a.parse::<u32>(), b.parse::<u32>())
                && c.starts_with('R')
            {
                out.insert(name.to_owned(), id);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn build_font_info(font_obj_id: u32, objects: &HashMap<u32, PdfObj<'_>>) -> FontInfo {
    let mut info = FontInfo::default();
    let Some(font_obj) = objects.get(&font_obj_id) else {
        return info;
    };
    let hdr = String::from_utf8_lossy(font_obj.header);

    // 1. Parse `/ToUnicode` CMap stream.
    if let Some(tu_id) = extract_single_ref(&hdr, "/ToUnicode")
        && let Some(tu_obj) = objects.get(&tu_id)
        && let Some(raw) = tu_obj.stream
    {
        let tu_hdr = String::from_utf8_lossy(tu_obj.header);
        let decoded = if tu_hdr.contains("/FlateDecode") {
            inflate_zlib(raw).unwrap_or_default()
        } else {
            raw.to_vec()
        };
        let cmap_text = String::from_utf8_lossy(&decoded);
        parse_tounicode_cmap(&cmap_text, &mut info.to_unicode);
    }

    // 2. Parse `/DescendantFonts [N 0 R]` -> `/W [...]` and `/DW`.
    if let Some(df_idx) = hdr.find("/DescendantFonts")
        && let Some(lb) = hdr[df_idx..].find('[')
        && let Some(rb) = hdr[df_idx + lb..].find(']')
    {
        let refs = extract_all_refs(&hdr[df_idx + lb + 1..df_idx + lb + rb]);
        if let Some(&cid_font_id) = refs.first()
            && let Some(cid_obj) = objects.get(&cid_font_id)
        {
            let cid_hdr = String::from_utf8_lossy(cid_obj.header);
            if let Some(dw_idx) = cid_hdr.find("/DW")
                && let Some(dw) = cid_hdr[dw_idx + 3..]
                    .split_whitespace()
                    .next()
                    .and_then(|t| t.parse::<f32>().ok())
            {
                info.default_width = dw;
            }
            parse_cid_widths(&cid_hdr, &mut info.widths);
        }
    }

    info
}

fn parse_tounicode_cmap(cmap: &str, out: &mut HashMap<u16, String>) {
    let mut in_bfchar = false;
    let mut in_bfrange = false;

    for raw_line in cmap.lines() {
        let line = raw_line.trim();
        if line.contains("beginbfchar") {
            in_bfchar = true;
            continue;
        }
        if line.contains("endbfchar") {
            in_bfchar = false;
            continue;
        }
        if line.contains("beginbfrange") {
            in_bfrange = true;
            continue;
        }
        if line.contains("endbfrange") {
            in_bfrange = false;
            continue;
        }

        if in_bfchar {
            let hexes = extract_angle_hex_tokens(line);
            if hexes.len() >= 2
                && let Ok(cid) = u16::from_str_radix(hexes[0], 16)
                && let Some(unicode) = decode_utf16be_hex(hexes[1])
            {
                out.insert(cid, unicode);
            }
        } else if in_bfrange {
            let hexes = extract_angle_hex_tokens(line);
            if hexes.len() >= 3
                && let (Ok(start), Ok(end)) = (
                    u16::from_str_radix(hexes[0], 16),
                    u16::from_str_radix(hexes[1], 16),
                )
            {
                if line.contains('[') {
                    for (offset, dst) in hexes.iter().skip(2).enumerate() {
                        let cid = start.saturating_add(offset as u16);
                        if cid <= end
                            && let Some(u) = decode_utf16be_hex(dst)
                        {
                            out.insert(cid, u);
                        }
                    }
                } else if let Ok(base_cp) = u32::from_str_radix(hexes[2], 16) {
                    for cid in start..=end {
                        let cp = base_cp.saturating_add(u32::from(cid - start));
                        if let Some(ch) = char::from_u32(cp) {
                            out.insert(cid, ch.to_string());
                        }
                    }
                }
            }
        }
    }
}

fn extract_angle_hex_tokens(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(l) = rest.find('<') {
        let after = &rest[l + 1..];
        let Some(r) = after.find('>') else {
            break;
        };
        let tok = after[..r].trim();
        if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push(tok);
        }
        rest = &after[r + 1..];
    }
    out
}

fn decode_utf16be_hex(hex: &str) -> Option<String> {
    if hex.len() < 2 || !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).ok()?);
    }
    if bytes.len() == 1 {
        return char::from_u32(u32::from(bytes[0])).map(|c| c.to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

fn parse_cid_widths(cid_hdr: &str, out: &mut HashMap<u16, f32>) {
    let Some(w_idx) = cid_hdr.find("/W") else {
        return;
    };
    let rest = &cid_hdr[w_idx + 2..];
    let Some(lb) = rest.find('[') else {
        return;
    };
    // Find matching closing bracket handling nested `[...]`.
    let bytes = rest.as_bytes();
    let mut depth = 0i32;
    let mut end = None;
    for (offset, &b) in bytes[lb..].iter().enumerate() {
        if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth -= 1;
            if depth == 0 {
                end = Some(lb + offset);
                break;
            }
        }
    }
    let Some(rb) = end else {
        return;
    };
    let inner = &rest[lb + 1..rb];
    let mut i = 0;
    let ib = inner.as_bytes();
    while i < ib.len() {
        while i < ib.len() && ib[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= ib.len() {
            break;
        }
        let Some((c1, next_i)) = read_u16_token(inner, i) else {
            i += 1;
            continue;
        };
        i = next_i;
        while i < ib.len() && ib[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < ib.len() && ib[i] == b'[' {
            // Form: `c [w1 w2 w3 ...]`
            i += 1;
            let mut cid = c1;
            while i < ib.len() && ib[i] != b']' {
                while i < ib.len() && ib[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < ib.len() && ib[i] == b']' {
                    break;
                }
                if let Some((w, ni)) = read_f32_token(inner, i) {
                    out.insert(cid, w);
                    cid = cid.saturating_add(1);
                    i = ni;
                } else {
                    i += 1;
                }
            }
            if i < ib.len() && ib[i] == b']' {
                i += 1;
            }
        } else if let Some((c2, ni)) = read_u16_token(inner, i) {
            i = ni;
            while i < ib.len() && ib[i].is_ascii_whitespace() {
                i += 1;
            }
            if let Some((w, ni2)) = read_f32_token(inner, i) {
                for cid in c1..=c2 {
                    out.insert(cid, w);
                }
                i = ni2;
            }
        }
    }
}

fn read_u16_token(s: &str, start: usize) -> Option<(u16, usize)> {
    let b = s.as_bytes();
    let mut j = start;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    Some((s[start..j].parse::<u16>().ok()?, j))
}

fn read_f32_token(s: &str, start: usize) -> Option<(f32, usize)> {
    let b = s.as_bytes();
    let mut j = start;
    while j < b.len() && (b[j].is_ascii_digit() || matches!(b[j], b'-' | b'+' | b'.')) {
        j += 1;
    }
    if j == start {
        return None;
    }
    Some((s[start..j].parse::<f32>().ok()?, j))
}

// ---------------------------------------------------------------------------
// PDF content stream interpreter (`q/Q/cm`, `BT/ET/Tf/Tm/Td/Tj/TJ`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Mat2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Mat2D {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn mul(self, rhs: Self) -> Self {
        // PDF row-vector concat: `rhs * self`
        Self {
            a: rhs.a * self.a + rhs.b * self.c,
            b: rhs.a * self.b + rhs.b * self.d,
            c: rhs.c * self.a + rhs.d * self.c,
            d: rhs.c * self.b + rhs.d * self.d,
            e: rhs.e * self.a + rhs.f * self.c + self.e,
            f: rhs.e * self.b + rhs.f * self.d + self.f,
        }
    }

    fn apply(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
}

#[derive(Debug)]
enum PdfToken {
    Num(f32),
    Name(String),
    Str(Vec<u8>),
    Array(Vec<PdfToken>),
    Op(String),
}

fn extract_runs_from_content_stream(
    stream: &[u8],
    page_height_pt: f32,
    font_map: &HashMap<String, u32>,
    font_cache: &HashMap<u32, FontInfo>,
) -> Vec<TextRun> {
    let tokens = tokenize_pdf_stream(stream);
    let mut ctm = Mat2D::IDENTITY;
    let mut ctm_stack: Vec<Mat2D> = Vec::new();
    let mut tm = Mat2D::IDENTITY;
    let mut tlm = Mat2D::IDENTITY;
    let mut cur_font_id: Option<u32> = None;
    let mut cur_font_size: f32 = 11.0;
    let mut operands: Vec<PdfToken> = Vec::new();
    let mut runs = Vec::new();

    for tok in tokens {
        match tok {
            PdfToken::Op(op) => {
                match op.as_str() {
                    "q" => ctm_stack.push(ctm),
                    "Q" => {
                        if let Some(prev) = ctm_stack.pop() {
                            ctm = prev;
                        }
                    }
                    "cm" if operands.len() >= 6 => {
                        let n = operands.len();
                        if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                            as_num(&operands[n - 6]),
                            as_num(&operands[n - 5]),
                            as_num(&operands[n - 4]),
                            as_num(&operands[n - 3]),
                            as_num(&operands[n - 2]),
                            as_num(&operands[n - 1]),
                        ) {
                            ctm = ctm.mul(Mat2D { a, b, c, d, e, f });
                        }
                    }
                    "BT" => {
                        tm = Mat2D::IDENTITY;
                        tlm = Mat2D::IDENTITY;
                    }
                    "Tf" if operands.len() >= 2 => {
                        let n = operands.len();
                        if let (PdfToken::Name(fname), Some(sz)) =
                            (&operands[n - 2], as_num(&operands[n - 1]))
                        {
                            cur_font_id = font_map.get(fname).copied();
                            cur_font_size = sz.abs().max(1.0);
                        }
                    }
                    "Tm" if operands.len() >= 6 => {
                        let n = operands.len();
                        if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                            as_num(&operands[n - 6]),
                            as_num(&operands[n - 5]),
                            as_num(&operands[n - 4]),
                            as_num(&operands[n - 3]),
                            as_num(&operands[n - 2]),
                            as_num(&operands[n - 1]),
                        ) {
                            tm = Mat2D { a, b, c, d, e, f };
                            tlm = tm;
                        }
                    }
                    "Td" | "TD" if operands.len() >= 2 => {
                        let n = operands.len();
                        if let (Some(tx), Some(ty)) =
                            (as_num(&operands[n - 2]), as_num(&operands[n - 1]))
                        {
                            tlm = tlm.mul(Mat2D {
                                a: 1.0,
                                b: 0.0,
                                c: 0.0,
                                d: 1.0,
                                e: tx,
                                f: ty,
                            });
                            tm = tlm;
                        }
                    }
                    "Tj" => {
                        if let Some(PdfToken::Str(bytes)) = operands.last() {
                            emit_text_run(
                                &[PdfToken::Str(bytes.clone())],
                                ctm,
                                &mut tm,
                                page_height_pt,
                                cur_font_id.and_then(|id| font_cache.get(&id)),
                                cur_font_size,
                                &mut runs,
                            );
                        }
                    }
                    "TJ" => {
                        if let Some(PdfToken::Array(arr)) = operands.last() {
                            emit_text_run(
                                arr,
                                ctm,
                                &mut tm,
                                page_height_pt,
                                cur_font_id.and_then(|id| font_cache.get(&id)),
                                cur_font_size,
                                &mut runs,
                            );
                        }
                    }
                    _ => {}
                }
                operands.clear();
            }
            other => operands.push(other),
        }
    }

    runs
}

fn emit_text_run(
    items: &[PdfToken],
    ctm: Mat2D,
    tm: &mut Mat2D,
    page_height_pt: f32,
    font: Option<&FontInfo>,
    font_size: f32,
    runs: &mut Vec<TextRun>,
) {
    let Some(font) = font else {
        return;
    };
    let combined = ctm.mul(*tm);
    let (x_pt, pdf_y_baseline) = combined.apply(0.0, 0.0);
    let eff_size = (font_size * (combined.a * combined.a + combined.b * combined.b).sqrt())
        .abs()
        .max(4.0);
    let top_y_pt = (page_height_pt - pdf_y_baseline - eff_size * 0.85).max(0.0);

    let mut text = String::new();
    let mut advance_pt = 0.0_f32;

    for item in items {
        match item {
            PdfToken::Str(bytes) => {
                // Typst emits 2-byte big-endian CID glyph indices.
                if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
                    for pair in bytes.as_chunks::<2>().0 {
                        let cid = u16::from_be_bytes([pair[0], pair[1]]);
                        if let Some(decoded) = font.decode_cid(cid) {
                            text.push_str(decoded);
                        }
                        advance_pt += font.width_em(cid) * eff_size;
                    }
                } else {
                    for &b in bytes {
                        if let Some(decoded) = font.decode_cid(u16::from(b)) {
                            text.push_str(decoded);
                        } else if b.is_ascii_graphic() || b == b' ' {
                            text.push(char::from(b));
                        }
                        advance_pt += font.width_em(u16::from(b)) * eff_size;
                    }
                }
            }
            PdfToken::Num(kern) => {
                // Negative kern moves right; large negative kern (< -140) implies a word space.
                let delta_pt = (-kern / 1000.0) * eff_size;
                if *kern < -140.0 && !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
                advance_pt += delta_pt;
            }
            _ => {}
        }
    }

    if !text.trim().is_empty() {
        let width_pt = advance_pt.max(text.chars().count() as f32 * eff_size * 0.45);
        runs.push(TextRun {
            text,
            x_pt: x_pt.max(0.0),
            y_pt: top_y_pt,
            width_pt,
            height_pt: eff_size * 1.18,
            font_size_pt: eff_size,
        });
    }
    tm.e += advance_pt;
}

fn as_num(tok: &PdfToken) -> Option<f32> {
    match tok {
        PdfToken::Num(v) => Some(*v),
        _ => None,
    }
}

fn tokenize_pdf_stream(data: &[u8]) -> Vec<PdfToken> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let len = data.len();

    while i < len {
        match data[i] {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0C => i += 1,
            b'%' => {
                while i < len && data[i] != b'\n' {
                    i += 1;
                }
            }
            b'(' => {
                let (s, next) = parse_literal_string(data, i + 1);
                out.push(PdfToken::Str(s));
                i = next;
            }
            b'<' if data.get(i + 1) == Some(&b'<') => {
                // Skip inline dictionary `<< ... >>` (e.g. `/Span<</MCID 0>>`).
                i += 2;
                let mut depth = 1i32;
                while i + 1 < len && depth > 0 {
                    if data[i] == b'<' && data[i + 1] == b'<' {
                        depth += 1;
                        i += 2;
                    } else if data[i] == b'>' && data[i + 1] == b'>' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'<' => {
                let (s, next) = parse_hex_string(data, i + 1);
                out.push(PdfToken::Str(s));
                i = next;
            }
            b'[' => {
                let (arr, next) = parse_array(data, i + 1);
                out.push(PdfToken::Array(arr));
                i = next;
            }
            b'/' => {
                i += 1;
                let start = i;
                while i < len && !is_pdf_delimiter(data[i]) {
                    i += 1;
                }
                out.push(PdfToken::Name(
                    String::from_utf8_lossy(&data[start..i]).into_owned(),
                ));
            }
            _ => {
                let start = i;
                while i < len && !is_pdf_delimiter(data[i]) {
                    i += 1;
                }
                let word = String::from_utf8_lossy(&data[start..i]);
                if let Ok(num) = word.parse::<f32>() {
                    out.push(PdfToken::Num(num));
                } else if !word.is_empty() {
                    out.push(PdfToken::Op(word.into_owned()));
                }
            }
        }
    }
    out
}

fn parse_array(data: &[u8], mut i: usize) -> (Vec<PdfToken>, usize) {
    let mut arr = Vec::new();
    let len = data.len();
    while i < len {
        match data[i] {
            b']' => return (arr, i + 1),
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'(' => {
                let (s, next) = parse_literal_string(data, i + 1);
                arr.push(PdfToken::Str(s));
                i = next;
            }
            b'<' => {
                let (s, next) = parse_hex_string(data, i + 1);
                arr.push(PdfToken::Str(s));
                i = next;
            }
            _ => {
                let start = i;
                while i < len && !is_pdf_delimiter(data[i]) {
                    i += 1;
                }
                let word = String::from_utf8_lossy(&data[start..i]);
                if let Ok(num) = word.parse::<f32>() {
                    arr.push(PdfToken::Num(num));
                }
            }
        }
    }
    (arr, i)
}

fn parse_literal_string(data: &[u8], mut i: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut depth = 1i32;
    let len = data.len();

    while i < len && depth > 0 {
        match data[i] {
            b'\\' => {
                i += 1;
                if i >= len {
                    break;
                }
                match data[i] {
                    b'n' => {
                        out.push(b'\n');
                        i += 1;
                    }
                    b'r' => {
                        out.push(b'\r');
                        i += 1;
                    }
                    b't' => {
                        out.push(b'\t');
                        i += 1;
                    }
                    b'b' => {
                        out.push(0x08);
                        i += 1;
                    }
                    b'f' => {
                        out.push(0x0C);
                        i += 1;
                    }
                    b'(' | b')' | b'\\' => {
                        out.push(data[i]);
                        i += 1;
                    }
                    b'\r' => {
                        i += 1;
                        if data.get(i) == Some(&b'\n') {
                            i += 1;
                        }
                    }
                    b'\n' => i += 1,
                    d if (b'0'..=b'7').contains(&d) => {
                        let mut val = u16::from(d - b'0');
                        i += 1;
                        for _ in 0..2 {
                            if i < len && (b'0'..=b'7').contains(&data[i]) {
                                val = val * 8 + u16::from(data[i] - b'0');
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        out.push((val & 0xFF) as u8);
                    }
                    other => {
                        out.push(other);
                        i += 1;
                    }
                }
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b')');
                }
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    (out, i)
}

fn parse_hex_string(data: &[u8], mut i: usize) -> (Vec<u8>, usize) {
    let mut hex = Vec::new();
    let len = data.len();
    while i < len && data[i] != b'>' {
        if data[i].is_ascii_hexdigit() {
            hex.push(data[i]);
        }
        i += 1;
    }
    if i < len && data[i] == b'>' {
        i += 1;
    }
    if !hex.len().is_multiple_of(2) {
        hex.push(b'0');
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_chunks::<2>().0 {
        if let Ok(s) = std::str::from_utf8(pair)
            && let Ok(v) = u8::from_str_radix(s, 16)
        {
            out.push(v);
        }
    }
    (out, i)
}

fn is_pdf_delimiter(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | 0x0C
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::detect_typst_binary;

    #[test]
    fn extracts_selectable_text_and_bounding_boxes_from_real_typst_pdf() {
        let Some(tool) = detect_typst_binary(None) else {
            return;
        };
        let src = "#set page(paper: \"a4\", margin: 2cm)\n= Hello World\nThis is selectable Typst text on page one.\n";
        let layers = extract_typst_pdf_text_layers(&tool.path, src, None, &NetGate::default());
        assert_eq!(layers.len(), 1, "expected 1 page text layer");
        let page = &layers[0];
        let joined: String = page
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            joined.contains("Hello") && joined.contains("World"),
            "missing heading text in extracted runs: {joined:?}"
        );
        assert!(
            joined.contains("selectable") && joined.contains("Typst"),
            "missing body text in extracted runs: {joined:?}"
        );

        // Drag-selecting across the top content band must return selected text & highlight rects.
        let (sel, rects) = page.select_range(50.0, 50.0, 450.0, 110.0);
        assert!(
            sel.contains("Hello") && sel.contains("selectable"),
            "drag selection did not capture expected text: {sel:?}"
        );
        assert!(!rects.is_empty(), "expected visual highlight rectangles");
    }
}
