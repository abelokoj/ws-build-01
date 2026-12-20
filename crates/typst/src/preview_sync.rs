//! Bidirectional Preview <-> Source spatial index backed by a per-page 2D R-Tree,
//! native rendered text search, and preview layout modes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::normalize_lexical;

/// Maximum entries per leaf or internal R-Tree node before splitting.
const RTREE_MAX_ENTRIES: usize = 8;

/// Axis-aligned bounding box on a specific rendered document page (in Typst points).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageRect {
    /// 0-based page index.
    pub page: usize,
    /// Left X coordinate in points.
    pub x: f32,
    /// Top Y coordinate in points.
    pub y: f32,
    /// Box width in points.
    pub width: f32,
    /// Box height in points.
    pub height: f32,
}

impl PageRect {
    /// Creates a new [`PageRect`] clamping negative dimensions to `0.0`.
    #[must_use]
    pub fn new(page: usize, x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            page,
            x,
            y,
            width: width.max(0.0),
            height: height.max(0.0),
        }
    }

    /// Rightmost X coordinate (`x + width`).
    #[must_use]
    pub fn max_x(&self) -> f32 {
        self.x + self.width
    }

    /// Bottommost Y coordinate (`y + height`).
    #[must_use]
    pub fn max_y(&self) -> f32 {
        self.y + self.height
    }

    /// Returns `true` if `(px, py)` lies within this rectangle (inclusive of edges).
    #[must_use]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.max_x() && py >= self.y && py <= self.max_y()
    }

    /// Area of the rectangle in square points.
    #[must_use]
    pub fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    /// Squared Euclidean distance from `(px, py)` to the nearest point on or inside this rectangle.
    #[must_use]
    pub fn distance_sq_to_point(&self, px: f32, py: f32) -> f32 {
        let dx = if px < self.x {
            self.x - px
        } else if px > self.max_x() {
            px - self.max_x()
        } else {
            0.0
        };
        let dy = if py < self.y {
            self.y - py
        } else if py > self.max_y() {
            py - self.max_y()
        } else {
            0.0
        };
        dx * dx + dy * dy
    }

    /// Returns the minimal bounding rectangle enclosing both `self` and `other` on `self.page`.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let min_x = self.x.min(other.x);
        let min_y = self.y.min(other.y);
        let max_x = self.max_x().max(other.max_x());
        let max_y = self.max_y().max(other.max_y());
        Self::new(self.page, min_x, min_y, max_x - min_x, max_y - min_y)
    }

    /// Returns `true` if `self` and `other` share the same page and overlap.
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.page == other.page
            && self.x <= other.max_x()
            && self.max_x() >= other.x
            && self.y <= other.max_y()
            && self.max_y() >= other.y
    }
}

/// Source code location mapped to a rendered frame item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    /// Path of the originating `.typ` file.
    pub file: PathBuf,
    /// Inclusive UTF-8 start byte offset.
    pub start_byte: usize,
    /// Exclusive UTF-8 end byte offset.
    pub end_byte: usize,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number (UTF-8 char offset within the line).
    pub col: usize,
}

impl SourceSpan {
    /// Byte length covered by this span.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.end_byte.saturating_sub(self.start_byte)
    }

    /// Returns `true` when `byte_offset` lies inside `[start_byte, end_byte]`.
    #[must_use]
    pub fn contains_offset(&self, byte_offset: usize) -> bool {
        if self.start_byte == self.end_byte {
            byte_offset == self.start_byte
        } else {
            byte_offset >= self.start_byte && byte_offset < self.end_byte
        }
    }
}

/// Single rendered frame item stored in [`PreviewSpatialIndex`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpatialItem {
    /// Rendered bounding box on its page.
    pub rect: PageRect,
    /// Originating Typst source span.
    pub span: SourceSpan,
    /// Optional rendered text content for native in-preview search.
    pub text_box: Option<String>,
}

/// Preview presentation layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum PreviewLayoutMode {
    /// Vertically scrolling continuous page stream.
    #[default]
    Continuous,
    /// Single page fit view.
    SinglePage,
    /// Two-page book spread with optional standalone cover page.
    TwoPageSpread {
        /// When `true`, page 0 (cover) is displayed alone and spreads start at `[1, 2]`.
        cover_alone: bool,
    },
    /// Full-frame slide presentation mode (`tinymist.previewSlideMode`).
    SlidePresentation,
}

impl PreviewLayoutMode {
    /// Computes which 0-based page indices should be rendered for `current_page`
    /// in a document with `total_pages` pages.
    #[must_use]
    pub fn visible_pages(&self, current_page: usize, total_pages: usize) -> Vec<usize> {
        if total_pages == 0 {
            return Vec::new();
        }
        let clamped = current_page.min(total_pages - 1);
        match *self {
            Self::Continuous => (0..total_pages).collect(),
            Self::SinglePage | Self::SlidePresentation => vec![clamped],
            Self::TwoPageSpread { cover_alone } => {
                if cover_alone {
                    if clamped == 0 {
                        vec![0]
                    } else {
                        let left = if clamped % 2 == 1 {
                            clamped
                        } else {
                            clamped - 1
                        };
                        if left + 1 < total_pages {
                            vec![left, left + 1]
                        } else {
                            vec![left]
                        }
                    }
                } else {
                    let left = (clamped / 2) * 2;
                    if left + 1 < total_pages {
                        vec![left, left + 1]
                    } else {
                        vec![left]
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum RTreeNode {
    Leaf {
        mbr: PageRect,
        entries: Vec<(PageRect, usize)>,
    },
    Internal {
        mbr: PageRect,
        children: Vec<RTreeNode>,
    },
}

impl RTreeNode {
    fn mbr(&self) -> PageRect {
        match self {
            Self::Leaf { mbr, .. } | Self::Internal { mbr, .. } => *mbr,
        }
    }

    fn insert(&mut self, rect: PageRect, item_idx: usize) -> Option<Self> {
        match self {
            Self::Leaf { mbr, entries } => {
                *mbr = if entries.is_empty() {
                    rect
                } else {
                    mbr.union(&rect)
                };
                entries.push((rect, item_idx));
                if entries.len() > RTREE_MAX_ENTRIES {
                    return Some(Self::split_leaf(mbr, entries));
                }
                None
            }
            Self::Internal { mbr, children } => {
                *mbr = mbr.union(&rect);
                let best_idx = choose_subtree(children, &rect);
                let split = children[best_idx].insert(rect, item_idx);
                if let Some(sibling) = split {
                    children.push(sibling);
                    if children.len() > RTREE_MAX_ENTRIES {
                        return Some(Self::split_internal(mbr, children));
                    }
                }
                None
            }
        }
    }

    fn split_leaf(mbr: &mut PageRect, entries: &mut Vec<(PageRect, usize)>) -> Self {
        let split_x = mbr.width >= mbr.height;
        entries.sort_by(|(a, _), (b, _)| {
            let ca = if split_x {
                a.x + a.width * 0.5
            } else {
                a.y + a.height * 0.5
            };
            let cb = if split_x {
                b.x + b.width * 0.5
            } else {
                b.y + b.height * 0.5
            };
            ca.total_cmp(&cb)
        });

        let mid = entries.len() / 2;
        let right_entries = entries.split_off(mid);
        *mbr = compute_entries_mbr(entries, mbr.page);
        let right_mbr = compute_entries_mbr(&right_entries, mbr.page);
        Self::Leaf {
            mbr: right_mbr,
            entries: right_entries,
        }
    }

    fn split_internal(mbr: &mut PageRect, children: &mut Vec<RTreeNode>) -> Self {
        let split_x = mbr.width >= mbr.height;
        children.sort_by(|a, b| {
            let ra = a.mbr();
            let rb = b.mbr();
            let ca = if split_x {
                ra.x + ra.width * 0.5
            } else {
                ra.y + ra.height * 0.5
            };
            let cb = if split_x {
                rb.x + rb.width * 0.5
            } else {
                rb.y + rb.height * 0.5
            };
            ca.total_cmp(&cb)
        });

        let mid = children.len() / 2;
        let right_children = children.split_off(mid);
        *mbr = compute_children_mbr(children, mbr.page);
        let right_mbr = compute_children_mbr(&right_children, mbr.page);
        Self::Internal {
            mbr: right_mbr,
            children: right_children,
        }
    }

    fn query_point(&self, px: f32, py: f32, out: &mut Vec<usize>) {
        if !self.mbr().contains(px, py) {
            return;
        }
        match self {
            Self::Leaf { entries, .. } => {
                for (rect, idx) in entries {
                    if rect.contains(px, py) {
                        out.push(*idx);
                    }
                }
            }
            Self::Internal { children, .. } => {
                for child in children {
                    child.query_point(px, py, out);
                }
            }
        }
    }

    fn query_nearest(
        &self,
        px: f32,
        py: f32,
        best_dist_sq: &mut f32,
        best_idx: &mut Option<usize>,
    ) {
        if self.mbr().distance_sq_to_point(px, py) > *best_dist_sq {
            return;
        }
        match self {
            Self::Leaf { entries, .. } => {
                for (rect, idx) in entries {
                    let dist_sq = rect.distance_sq_to_point(px, py);
                    if dist_sq <= *best_dist_sq {
                        *best_dist_sq = dist_sq;
                        *best_idx = Some(*idx);
                    }
                }
            }
            Self::Internal { children, .. } => {
                let mut ordered: Vec<(f32, usize)> = children
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (c.mbr().distance_sq_to_point(px, py), i))
                    .collect();
                ordered.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (dist_sq, child_idx) in ordered {
                    if dist_sq > *best_dist_sq {
                        break;
                    }
                    children[child_idx].query_nearest(px, py, best_dist_sq, best_idx);
                }
            }
        }
    }
}

fn choose_subtree(children: &[RTreeNode], rect: &PageRect) -> usize {
    let mut best_idx = 0usize;
    let mut best_enlargement = f32::INFINITY;
    let mut best_area = f32::INFINITY;

    for (idx, child) in children.iter().enumerate() {
        let cur = child.mbr();
        let area = cur.area();
        let enlarged = cur.union(rect).area();
        let enlargement = enlarged - area;
        if enlargement < best_enlargement
            || ((enlargement - best_enlargement).abs() <= f32::EPSILON && area < best_area)
        {
            best_idx = idx;
            best_enlargement = enlargement;
            best_area = area;
        }
    }
    best_idx
}

fn compute_entries_mbr(entries: &[(PageRect, usize)], page: usize) -> PageRect {
    let mut iter = entries.iter();
    let Some((first, _)) = iter.next() else {
        return PageRect::new(page, 0.0, 0.0, 0.0, 0.0);
    };
    let mut acc = *first;
    for (r, _) in iter {
        acc = acc.union(r);
    }
    acc
}

fn compute_children_mbr(children: &[RTreeNode], page: usize) -> PageRect {
    let mut iter = children.iter();
    let Some(first) = iter.next() else {
        return PageRect::new(page, 0.0, 0.0, 0.0, 0.0);
    };
    let mut acc = first.mbr();
    for c in iter {
        acc = acc.union(&c.mbr());
    }
    acc
}

#[derive(Debug, Clone)]
struct PageRTree {
    root: RTreeNode,
}

impl PageRTree {
    fn new(page: usize) -> Self {
        Self {
            root: RTreeNode::Leaf {
                mbr: PageRect::new(page, 0.0, 0.0, 0.0, 0.0),
                entries: Vec::new(),
            },
        }
    }

    fn insert(&mut self, rect: PageRect, item_idx: usize) {
        if let Some(sibling) = self.root.insert(rect, item_idx) {
            let old_root = std::mem::replace(
                &mut self.root,
                RTreeNode::Leaf {
                    mbr: PageRect::new(rect.page, 0.0, 0.0, 0.0, 0.0),
                    entries: Vec::new(),
                },
            );
            let combined_mbr = old_root.mbr().union(&sibling.mbr());
            self.root = RTreeNode::Internal {
                mbr: combined_mbr,
                children: vec![old_root, sibling],
            };
        }
    }
}

/// Bidirectional spatial index linking rendered Typst page rectangles and source spans.
///
/// Uses a per-page 2D R-Tree for fast click-to-jump (`hit_test`), a per-file span lookup
/// for editor-to-preview `cursorIndicator` synchronization (`locate_source`), and native
/// case-insensitive search over rendered page text boxes (`search_preview_text`).
#[derive(Debug, Clone, Default)]
pub struct PreviewSpatialIndex {
    items: Vec<SpatialItem>,
    page_trees: BTreeMap<usize, PageRTree>,
    by_file: BTreeMap<String, Vec<usize>>,
}

impl PreviewSpatialIndex {
    /// Creates an empty [`PreviewSpatialIndex`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes all indexed items.
    pub fn clear(&mut self) {
        self.items.clear();
        self.page_trees.clear();
        self.by_file.clear();
    }

    /// Returns the total number of indexed spatial frame items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` if no items have been inserted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Inserts one rendered `Frame` item into the per-page R-Tree and source index.
    pub fn insert_item(&mut self, rect: PageRect, span: SourceSpan, text_box: Option<String>) {
        let item_idx = self.items.len();
        let file_key = file_lookup_key(&span.file);
        self.items.push(SpatialItem {
            rect,
            span,
            text_box,
        });
        self.page_trees
            .entry(rect.page)
            .or_insert_with(|| PageRTree::new(rect.page))
            .insert(rect, item_idx);
        self.by_file.entry(file_key).or_default().push(item_idx);
    }

    /// Resolves Preview -> Source click-to-jump at `(x, y)` on `page`.
    ///
    /// When nested boxes overlap (such as a word inside a paragraph inside a section),
    /// returns the tightest enclosing [`SourceSpan`] (smallest byte span length, tie-broken
    /// by smallest rendered rectangle area).
    #[must_use]
    pub fn hit_test(&self, page: usize, x: f32, y: f32) -> Option<&SourceSpan> {
        let tree = self.page_trees.get(&page)?;
        let mut hits = Vec::new();
        tree.root.query_point(x, y, &mut hits);
        if hits.is_empty() {
            return None;
        }

        hits.into_iter()
            .filter_map(|idx| self.items.get(idx))
            .min_by(|a, b| {
                a.span
                    .len_bytes()
                    .cmp(&b.span.len_bytes())
                    .then_with(|| a.rect.area().total_cmp(&b.rect.area()))
            })
            .map(|item| &item.span)
    }

    /// Resolves the nearest [`SourceSpan`] within `max_distance` points of `(x, y)` on `page`.
    ///
    /// Falls back to exact tightest containment when `(x, y)` lies directly inside an item.
    #[must_use]
    pub fn hit_test_nearest(
        &self,
        page: usize,
        x: f32,
        y: f32,
        max_distance: f32,
    ) -> Option<&SourceSpan> {
        if let Some(exact) = self.hit_test(page, x, y) {
            return Some(exact);
        }
        let tree = self.page_trees.get(&page)?;
        let mut best_dist_sq = max_distance.max(0.0) * max_distance.max(0.0);
        let mut best_idx = None;
        tree.root
            .query_nearest(x, y, &mut best_dist_sq, &mut best_idx);
        best_idx.and_then(|idx| self.items.get(idx).map(|item| &item.span))
    }

    /// Resolves Source -> Preview `cursorIndicator` position for `(file, byte_offset)`.
    ///
    /// Prefers the tightest span in `file` enclosing `byte_offset`. If the cursor sits in
    /// whitespace between spans, falls back to the nearest span in `file` by byte distance.
    #[must_use]
    pub fn locate_source(&self, file: &Path, byte_offset: usize) -> Option<PageRect> {
        let key = file_lookup_key(file);
        let indices = self.by_file.get(&key)?;
        if indices.is_empty() {
            return None;
        }

        let enclosing = indices
            .iter()
            .filter_map(|&idx| self.items.get(idx))
            .filter(|item| item.span.contains_offset(byte_offset))
            .min_by(|a, b| {
                a.span
                    .len_bytes()
                    .cmp(&b.span.len_bytes())
                    .then_with(|| a.rect.area().total_cmp(&b.rect.area()))
            });

        if let Some(best) = enclosing {
            return Some(best.rect);
        }

        // Fall back to the closest span in the same file.
        indices
            .iter()
            .filter_map(|&idx| self.items.get(idx))
            .min_by_key(|item| {
                if byte_offset < item.span.start_byte {
                    item.span.start_byte - byte_offset
                } else {
                    byte_offset.saturating_sub(item.span.end_byte)
                }
            })
            .map(|item| item.rect)
    }

    /// Performs native case-insensitive text search across all rendered text boxes,
    /// returning matching [`PageRect`]s ordered by `(page, y, x)`.
    #[must_use]
    pub fn search_preview_text(&self, query: &str) -> Vec<PageRect> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }

        let mut matches: Vec<PageRect> = self
            .items
            .iter()
            .filter(|item| {
                item.text_box
                    .as_ref()
                    .is_some_and(|txt| txt.to_lowercase().contains(&needle))
            })
            .map(|item| item.rect)
            .collect();

        matches.sort_by(|a, b| {
            a.page
                .cmp(&b.page)
                .then_with(|| a.y.total_cmp(&b.y))
                .then_with(|| a.x.total_cmp(&b.x))
        });
        matches
    }

    /// Returns all indexed items belonging to a specific 0-based `page`.
    #[must_use]
    pub fn items_on_page(&self, page: usize) -> Vec<&SpatialItem> {
        self.items
            .iter()
            .filter(|item| item.rect.page == page)
            .collect()
    }
}

fn file_lookup_key(file: &Path) -> String {
    let norm = normalize_lexical(file);
    let forward = norm.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        forward.to_ascii_lowercase()
    } else {
        forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(file: &str, start: usize, end: usize, line: usize, col: usize) -> SourceSpan {
        SourceSpan {
            file: PathBuf::from(file),
            start_byte: start,
            end_byte: end,
            line,
            col,
        }
    }

    #[test]
    fn rtree_hit_test_picks_tightest_enclosing_span_across_many_items() {
        let mut index = PreviewSpatialIndex::new();

        // Insert a large section container + a paragraph + 25 fine-grained word boxes to trigger R-Tree splits.
        index.insert_item(
            PageRect::new(0, 40.0, 40.0, 500.0, 700.0),
            span("main.typ", 0, 2000, 1, 1),
            None,
        );
        index.insert_item(
            PageRect::new(0, 50.0, 80.0, 460.0, 120.0),
            span("main.typ", 100, 450, 5, 1),
            Some("Typst native spatial R-Tree synchronization".to_owned()),
        );
        for i in 0..25usize {
            let x = 50.0 + (i % 5) as f32 * 90.0;
            let y = 80.0 + (i / 5) as f32 * 22.0;
            let start = 100 + i * 10;
            index.insert_item(
                PageRect::new(0, x, y, 80.0, 18.0),
                span("main.typ", start, start + 8, 5 + i / 5, 1 + (i % 5) * 10),
                Some(format!("token-{i}")),
            );
        }

        // Click inside token-7 (row 1, col 2 => x in 230..310, y in 102..120).
        let hit = index.hit_test(0, 250.0, 110.0).unwrap();
        assert_eq!(hit.start_byte, 170);
        assert_eq!(hit.end_byte, 178);

        // Source -> Preview locates the tightest word box for byte 173.
        let cursor_rect = index.locate_source(Path::new("main.typ"), 173).unwrap();
        assert_eq!(cursor_rect.page, 0);
        assert!((cursor_rect.x - 230.0).abs() < 0.01);
        assert!((cursor_rect.y - 102.0).abs() < 0.01);

        // Native preview text search finds both phrase and token matches.
        let found = index.search_preview_text("TOKEN-7");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0], cursor_rect);
    }

    #[test]
    fn layout_mode_computes_spreads_with_and_without_cover() {
        let with_cover = PreviewLayoutMode::TwoPageSpread { cover_alone: true };
        assert_eq!(with_cover.visible_pages(0, 6), vec![0]);
        assert_eq!(with_cover.visible_pages(1, 6), vec![1, 2]);
        assert_eq!(with_cover.visible_pages(2, 6), vec![1, 2]);
        assert_eq!(with_cover.visible_pages(5, 6), vec![5]);

        let no_cover = PreviewLayoutMode::TwoPageSpread { cover_alone: false };
        assert_eq!(no_cover.visible_pages(0, 6), vec![0, 1]);
        assert_eq!(no_cover.visible_pages(3, 6), vec![2, 3]);
    }

    #[test]
    fn hit_test_nearest_accepts_exact_boundary_and_unicode_search_matches() {
        let mut index = PreviewSpatialIndex::new();
        index.insert_item(
            PageRect::new(0, 10.0, 10.0, 20.0, 10.0),
            span("main.typ", 0, 10, 1, 1),
            Some("Überprüfung".to_owned()),
        );

        // Point at (35.0, 15.0) is exactly 5.0 pt away from rect right edge x = 30.0.
        let nearest = index.hit_test_nearest(0, 35.0, 15.0, 5.0);
        assert!(nearest.is_some());

        // Unicode case-insensitive search matches uppercase/lowercase umlaut.
        let found = index.search_preview_text("überprüfung");
        assert_eq!(found.len(), 1);
    }
}
