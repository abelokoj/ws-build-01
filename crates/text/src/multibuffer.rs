//! Two-way editable [`MultiBuffer`] projecting live excerpts across buffers (`ecclesia-text`).
//!
//! Projects multiple non-contiguous excerpts from one or more underlying [`Rope`] buffers into a
//! single continuous editable view anchored by stable logical [`Anchor`]s:
//! - Editing inside any excerpt maps directly back to exact [`MappedEdit`] spans on the underlying
//!   buffers.
//! - Calling [`MultiBuffer::notify_underlying_edit`] shifts every subsequent [`Anchor`] in the
//!   modified buffer according to its [`AnchorBias`] so sibling excerpts stay pinned to their
//!   intended code or prose.
//! - Header rows dividing excerpts are protected from accidental edits.

use std::collections::{BTreeMap, HashMap};
use std::hash::BuildHasher;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::rope::Rope;

/// Unique identifier for an underlying text buffer participating in a [`MultiBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BufferId(pub u64);

/// Unique identifier for an excerpt within a [`MultiBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExcerptId(pub u64);

/// Directional affinity controlling how an [`Anchor`] moves when text is inserted or replaced
/// directly at its byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnchorBias {
    /// Sticks to the content immediately preceding the anchor (stays at `edit_start` on insert).
    Left,
    /// Sticks to the content immediately following the anchor (advances to `new_end` on insert).
    Right,
}

/// Stable logical position inside an underlying buffer that tracks edits via [`AnchorBias`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Anchor {
    /// Underlying buffer containing this anchor.
    pub buffer_id: BufferId,
    /// Current UTF-8 byte offset within `buffer_id`.
    pub byte_offset: usize,
    /// Directional bias applied on boundary edits.
    pub bias: AnchorBias,
}

impl Anchor {
    /// Constructs a new [`Anchor`] in `buffer_id` at `byte_offset` with `bias`.
    #[must_use]
    pub const fn new(buffer_id: BufferId, byte_offset: usize, bias: AnchorBias) -> Self {
        Self {
            buffer_id,
            byte_offset,
            bias,
        }
    }

    /// Updates `self.byte_offset` in place after replacing `edit_start..old_end` with
    /// `edit_start..new_end` in the anchor's buffer.
    pub fn adjust_for_edit(&mut self, edit_start: usize, old_end: usize, new_end: usize) {
        debug_assert!(
            edit_start <= old_end && edit_start <= new_end,
            "invalid edit bounds: start={edit_start}, old_end={old_end}, new_end={new_end}"
        );
        if self.byte_offset < edit_start {
            return;
        }
        if self.byte_offset > old_end || (self.byte_offset == old_end && old_end > edit_start) {
            self.byte_offset = new_end + (self.byte_offset - old_end);
            return;
        }
        match self.bias {
            AnchorBias::Left => self.byte_offset = edit_start,
            AnchorBias::Right => self.byte_offset = new_end,
        }
    }

    /// Returns a copy of this anchor adjusted for replacing `edit_start..old_end` with
    /// `edit_start..new_end`.
    #[must_use]
    pub fn adjusted_for_edit(&self, edit_start: usize, old_end: usize, new_end: usize) -> Self {
        let mut copy = *self;
        copy.adjust_for_edit(edit_start, old_end, new_end);
        copy
    }
}

/// Specification of a single anchored excerpt hosted inside a [`MultiBuffer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcerptSpec {
    /// Unique identifier of this excerpt within the [`MultiBuffer`].
    pub id: ExcerptId,
    /// Underlying buffer from which this excerpt is projected.
    pub buffer_id: BufferId,
    /// Display header title rendered above this excerpt (e.g., relative file path or symbol).
    pub title: String,
    /// Start anchor of the core excerpt span in `buffer_id`.
    pub start_anchor: Anchor,
    /// End anchor of the core excerpt span in `buffer_id`.
    pub end_anchor: Anchor,
    /// Number of extra context lines included above `start_anchor` and below `end_anchor`.
    pub context_lines: usize,
}

/// Visual row produced when projecting a [`MultiBuffer`] over its underlying buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultiBufferRow {
    /// Non-editable section header announcing an excerpt.
    Header {
        /// Excerpt introduced by this header.
        excerpt_id: ExcerptId,
        /// Underlying buffer identifier.
        buffer_id: BufferId,
        /// Display title shown in the header.
        title: String,
    },
    /// Editable content line corresponding directly to a byte span in an underlying buffer.
    Line {
        /// Owning excerpt identifier.
        excerpt_id: ExcerptId,
        /// Underlying buffer identifier.
        buffer_id: BufferId,
        /// 0-based line number in the underlying buffer.
        buffer_line: usize,
        /// Exact UTF-8 byte range of this line (excluding trailing `\n`) in the underlying buffer.
        buffer_byte_range: Range<usize>,
        /// Line text content (without trailing `\n`).
        text: String,
    },
}

/// Concrete underlying-buffer mutation translated from a [`MultiBuffer`] edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedEdit {
    /// Underlying buffer to mutate.
    pub buffer_id: BufferId,
    /// Byte range within `buffer_id` to replace.
    pub byte_range: Range<usize>,
    /// Replacement UTF-8 text to splice into `byte_range`.
    pub inserted: String,
}

/// Error returned by [`MultiBuffer`] resolution and edit-mapping operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MultiBufferError {
    /// Referenced underlying buffer was not present in the supplied buffer map.
    #[error("underlying buffer {0:?} is not loaded")]
    MissingBuffer(BufferId),
    /// Referenced excerpt does not exist in this multibuffer.
    #[error("excerpt {0:?} was not found")]
    ExcerptNotFound(ExcerptId),
    /// Anchors passed for a single excerpt referenced different buffers.
    #[error("excerpt anchors belong to different buffers ({start:?} vs {end:?})")]
    MismatchedAnchorBuffers {
        /// Buffer ID of the start anchor.
        start: BufferId,
        /// Buffer ID of the end anchor.
        end: BufferId,
    },
    /// Requested multibuffer byte range is inverted or out of bounds.
    #[error("multibuffer range {range:?} out of bounds for rendered length {len}")]
    InvalidRange {
        /// Requested byte range.
        range: Range<usize>,
        /// Total rendered byte length of the multibuffer.
        len: usize,
    },
    /// Attempted edit touched a non-editable excerpt header or synthetic separator.
    #[error("cannot edit protected header or boundary for excerpt {excerpt_id:?}")]
    HeaderEditForbidden {
        /// Excerpt whose header or separator was overlapped by the edit.
        excerpt_id: ExcerptId,
    },
}

/// Read-only buffer lookup abstraction accepted by [`MultiBuffer`] projection methods.
pub trait BufferStore {
    /// Returns a shared reference to the [`Rope`] for `id`, if present.
    fn buffer(&self, id: BufferId) -> Option<&Rope>;
}

/// Mutable buffer lookup abstraction accepted by [`MultiBuffer::apply_multibuffer_edit`].
pub trait BufferStoreMut: BufferStore {
    /// Returns a mutable reference to the [`Rope`] for `id`, if present.
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Rope>;
}

impl BufferStore for BTreeMap<BufferId, Rope> {
    fn buffer(&self, id: BufferId) -> Option<&Rope> {
        self.get(&id)
    }
}

impl BufferStoreMut for BTreeMap<BufferId, Rope> {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Rope> {
        self.get_mut(&id)
    }
}

impl<S: BuildHasher> BufferStore for HashMap<BufferId, Rope, S> {
    fn buffer(&self, id: BufferId) -> Option<&Rope> {
        self.get(&id)
    }
}

impl<S: BuildHasher> BufferStoreMut for HashMap<BufferId, Rope, S> {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Rope> {
        self.get_mut(&id)
    }
}

/// Computed layout of one excerpt inside the rendered multibuffer byte space.
#[derive(Debug, Clone)]
struct ExcerptLayout {
    excerpt_id: ExcerptId,
    buffer_id: BufferId,
    header_mb_range: Range<usize>,
    body_mb_range: Range<usize>,
    separator_mb_range: Range<usize>,
    buffer_range: Range<usize>,
}

/// Two-way editable composite view combining anchored excerpts from one or more [`Rope`] buffers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiBuffer {
    next_excerpt_id: u64,
    excerpts: Vec<ExcerptSpec>,
}

impl Default for MultiBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl MultiBuffer {
    /// Creates an empty [`MultiBuffer`] with no excerpts.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next_excerpt_id: 1,
            excerpts: Vec::new(),
        }
    }

    /// Returns the number of excerpts currently hosted in this multibuffer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.excerpts.len()
    }

    /// Returns `true` if no excerpts have been added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.excerpts.is_empty()
    }

    /// Returns all hosted [`ExcerptSpec`] definitions in display order.
    #[must_use]
    pub fn excerpts(&self) -> &[ExcerptSpec] {
        &self.excerpts
    }

    /// Looks up a single [`ExcerptSpec`] by its [`ExcerptId`].
    #[must_use]
    pub fn excerpt(&self, id: ExcerptId) -> Option<&ExcerptSpec> {
        self.excerpts.iter().find(|spec| spec.id == id)
    }

    /// Appends a new excerpt covering `byte_range` in `buffer_id` with `context_lines` of
    /// surrounding context.
    ///
    /// Uses [`AnchorBias::Left`] for `start_anchor` and [`AnchorBias::Right`] for `end_anchor` so
    /// insertions right at either boundary remain inside the excerpt.
    pub fn add_excerpt(
        &mut self,
        buffer_id: BufferId,
        title: impl Into<String>,
        byte_range: Range<usize>,
        context_lines: usize,
    ) -> ExcerptId {
        let start = byte_range.start.min(byte_range.end);
        let end = byte_range.start.max(byte_range.end);
        let id = ExcerptId(self.next_excerpt_id);
        self.next_excerpt_id = self.next_excerpt_id.saturating_add(1);
        self.excerpts.push(ExcerptSpec {
            id,
            buffer_id,
            title: title.into(),
            start_anchor: Anchor::new(buffer_id, start, AnchorBias::Left),
            end_anchor: Anchor::new(buffer_id, end, AnchorBias::Right),
            context_lines,
        });
        id
    }

    /// Appends an excerpt with caller-specified [`Anchor`] biases.
    ///
    /// # Errors
    ///
    /// Returns [`MultiBufferError::MismatchedAnchorBuffers`] if `start_anchor.buffer_id` differs
    /// from `end_anchor.buffer_id`.
    pub fn add_excerpt_anchored(
        &mut self,
        title: impl Into<String>,
        start_anchor: Anchor,
        end_anchor: Anchor,
        context_lines: usize,
    ) -> Result<ExcerptId, MultiBufferError> {
        if start_anchor.buffer_id != end_anchor.buffer_id {
            return Err(MultiBufferError::MismatchedAnchorBuffers {
                start: start_anchor.buffer_id,
                end: end_anchor.buffer_id,
            });
        }
        let id = ExcerptId(self.next_excerpt_id);
        self.next_excerpt_id = self.next_excerpt_id.saturating_add(1);
        self.excerpts.push(ExcerptSpec {
            id,
            buffer_id: start_anchor.buffer_id,
            title: title.into(),
            start_anchor,
            end_anchor,
            context_lines,
        });
        Ok(id)
    }

    /// Removes the excerpt with `id`, returning its [`ExcerptSpec`] if present.
    pub fn remove_excerpt(&mut self, id: ExcerptId) -> Option<ExcerptSpec> {
        let pos = self.excerpts.iter().position(|spec| spec.id == id)?;
        Some(self.excerpts.remove(pos))
    }

    /// Expands the surrounding context of excerpt `id` by `additional_lines`, returning the new
    /// total `context_lines`.
    ///
    /// # Errors
    ///
    /// Returns [`MultiBufferError::ExcerptNotFound`] if `id` is not in this multibuffer.
    pub fn expand_excerpt_context(
        &mut self,
        id: ExcerptId,
        additional_lines: usize,
    ) -> Result<usize, MultiBufferError> {
        let spec = self
            .excerpts
            .iter_mut()
            .find(|spec| spec.id == id)
            .ok_or(MultiBufferError::ExcerptNotFound(id))?;
        spec.context_lines = spec.context_lines.saturating_add(additional_lines);
        Ok(spec.context_lines)
    }

    /// Projects all excerpts into ordered [`MultiBufferRow`] entries (headers plus mapped lines).
    ///
    /// # Errors
    ///
    /// Returns [`MultiBufferError::MissingBuffer`] if any excerpt references a buffer absent from
    /// `buffers`.
    pub fn rows<S: BufferStore + ?Sized>(
        &self,
        buffers: &S,
    ) -> Result<Vec<MultiBufferRow>, MultiBufferError> {
        let mut out = Vec::new();
        for spec in &self.excerpts {
            let rope = buffers
                .buffer(spec.buffer_id)
                .ok_or(MultiBufferError::MissingBuffer(spec.buffer_id))?;
            out.push(MultiBufferRow::Header {
                excerpt_id: spec.id,
                buffer_id: spec.buffer_id,
                title: spec.title.clone(),
            });

            let eff = effective_buffer_range(spec, rope);
            let body = rope.slice(eff.clone());
            if body.is_empty() {
                continue;
            }
            let trimmed = body.strip_suffix('\n').unwrap_or(&body);
            let mut rel = 0_usize;
            for line_text in trimmed.split('\n') {
                let line_start = eff.start + rel;
                let line_end = line_start + line_text.len();
                let buffer_line = rope.byte_to_line(line_start);
                out.push(MultiBufferRow::Line {
                    excerpt_id: spec.id,
                    buffer_id: spec.buffer_id,
                    buffer_line,
                    buffer_byte_range: line_start..line_end,
                    text: line_text.to_owned(),
                });
                rel += line_text.len() + 1;
            }
        }
        Ok(out)
    }

    /// Renders the complete composite text of the multibuffer (headers + excerpt bodies).
    ///
    /// # Errors
    ///
    /// Returns [`MultiBufferError::MissingBuffer`] if any referenced buffer is absent from
    /// `buffers`.
    pub fn render_text<S: BufferStore + ?Sized>(
        &self,
        buffers: &S,
    ) -> Result<String, MultiBufferError> {
        let (rendered, _) = self.build_layout(buffers)?;
        Ok(rendered)
    }

    /// Returns the editable byte range of excerpt `id`'s body inside [`Self::render_text`].
    ///
    /// # Errors
    ///
    /// Returns [`MultiBufferError::MissingBuffer`] or [`MultiBufferError::ExcerptNotFound`].
    pub fn excerpt_body_range_in_multibuffer<S: BufferStore + ?Sized>(
        &self,
        buffers: &S,
        id: ExcerptId,
    ) -> Result<Range<usize>, MultiBufferError> {
        let (_, layouts) = self.build_layout(buffers)?;
        layouts
            .into_iter()
            .find(|layout| layout.excerpt_id == id)
            .map(|layout| layout.body_mb_range)
            .ok_or(MultiBufferError::ExcerptNotFound(id))
    }

    /// Translates an edit in rendered multibuffer coordinates (`mb_range` replaced by
    /// `replacement`) into one or more [`MappedEdit`] operations targeting the exact underlying
    /// buffers.
    ///
    /// # Errors
    ///
    /// - [`MultiBufferError::MissingBuffer`] if a referenced buffer is missing.
    /// - [`MultiBufferError::InvalidRange`] if `mb_range` is inverted or out of bounds.
    /// - [`MultiBufferError::HeaderEditForbidden`] if `mb_range` touches a protected excerpt
    ///   header or inter-excerpt separator.
    pub fn map_multibuffer_edit<S: BufferStore + ?Sized>(
        &self,
        buffers: &S,
        mb_range: Range<usize>,
        replacement: &str,
    ) -> Result<Vec<MappedEdit>, MultiBufferError> {
        let (rendered, layouts) = self.build_layout(buffers)?;
        let total_len = rendered.len();
        if mb_range.start > mb_range.end
            || mb_range.end > total_len
            || !rendered.is_char_boundary(mb_range.start)
            || !rendered.is_char_boundary(mb_range.end)
        {
            return Err(MultiBufferError::InvalidRange {
                range: mb_range,
                len: total_len,
            });
        }

        // Pure insertion: accept any offset inside `body_mb_range.start..=body_mb_range.end`.
        if mb_range.is_empty() {
            let pos = mb_range.start;
            for layout in &layouts {
                if pos >= layout.body_mb_range.start && pos <= layout.body_mb_range.end {
                    let local = pos - layout.body_mb_range.start;
                    let buf_pos = layout.buffer_range.start + local;
                    return Ok(vec![MappedEdit {
                        buffer_id: layout.buffer_id,
                        byte_range: buf_pos..buf_pos,
                        inserted: replacement.to_owned(),
                    }]);
                }
            }
            // Offset fell inside a header or separator.
            for layout in &layouts {
                if (pos >= layout.header_mb_range.start && pos < layout.header_mb_range.end)
                    || (pos >= layout.separator_mb_range.start
                        && pos <= layout.separator_mb_range.end)
                {
                    return Err(MultiBufferError::HeaderEditForbidden {
                        excerpt_id: layout.excerpt_id,
                    });
                }
            }
            return Err(MultiBufferError::InvalidRange {
                range: mb_range,
                len: total_len,
            });
        }

        // Non-empty replacement/deletion: reject any overlap with a header or separator.
        for layout in &layouts {
            if ranges_overlap(&mb_range, &layout.header_mb_range)
                || ranges_overlap(&mb_range, &layout.separator_mb_range)
            {
                return Err(MultiBufferError::HeaderEditForbidden {
                    excerpt_id: layout.excerpt_id,
                });
            }
        }

        for layout in &layouts {
            if mb_range.start >= layout.body_mb_range.start
                && mb_range.end <= layout.body_mb_range.end
            {
                let start_delta = mb_range.start - layout.body_mb_range.start;
                let end_delta = mb_range.end - layout.body_mb_range.start;
                let buf_start = layout.buffer_range.start + start_delta;
                let buf_end = layout.buffer_range.start + end_delta;
                return Ok(vec![MappedEdit {
                    buffer_id: layout.buffer_id,
                    byte_range: buf_start..buf_end,
                    inserted: replacement.to_owned(),
                }]);
            }
        }

        Err(MultiBufferError::InvalidRange {
            range: mb_range,
            len: total_len,
        })
    }

    /// Shifts every [`Anchor`] belonging to `buffer_id` after replacing `edit_start..old_end`
    /// with `edit_start..new_end`.
    pub fn notify_underlying_edit(
        &mut self,
        buffer_id: BufferId,
        edit_start: usize,
        old_end: usize,
        new_end: usize,
    ) {
        for spec in &mut self.excerpts {
            if spec.buffer_id == buffer_id {
                spec.start_anchor
                    .adjust_for_edit(edit_start, old_end, new_end);
                spec.end_anchor
                    .adjust_for_edit(edit_start, old_end, new_end);
                if spec.end_anchor.byte_offset < spec.start_anchor.byte_offset {
                    spec.end_anchor.byte_offset = spec.start_anchor.byte_offset;
                }
            }
        }
    }

    /// Maps an edit in multibuffer coordinates, applies each resulting [`MappedEdit`] to the
    /// underlying [`Rope`] buffers, and calls [`Self::notify_underlying_edit`] to shift all
    /// affected anchors.
    ///
    /// # Errors
    ///
    /// Propagates any error from [`Self::map_multibuffer_edit`].
    pub fn apply_multibuffer_edit<S: BufferStoreMut + ?Sized>(
        &mut self,
        buffers: &mut S,
        mb_range: Range<usize>,
        replacement: &str,
    ) -> Result<Vec<MappedEdit>, MultiBufferError> {
        let edits = self.map_multibuffer_edit(buffers, mb_range, replacement)?;
        for edit in &edits {
            let rope = buffers
                .buffer_mut(edit.buffer_id)
                .ok_or(MultiBufferError::MissingBuffer(edit.buffer_id))?;
            let edit_start = edit.byte_range.start;
            let old_end = edit.byte_range.end;
            let new_end = edit_start + edit.inserted.len();
            rope.replace(edit.byte_range.clone(), &edit.inserted);
            self.notify_underlying_edit(edit.buffer_id, edit_start, old_end, new_end);
        }
        Ok(edits)
    }

    fn build_layout<S: BufferStore + ?Sized>(
        &self,
        buffers: &S,
    ) -> Result<(String, Vec<ExcerptLayout>), MultiBufferError> {
        let mut rendered = String::new();
        let mut layouts = Vec::with_capacity(self.excerpts.len());

        for (idx, spec) in self.excerpts.iter().enumerate() {
            let rope = buffers
                .buffer(spec.buffer_id)
                .ok_or(MultiBufferError::MissingBuffer(spec.buffer_id))?;

            let header_start = rendered.len();
            rendered.push_str("--- ");
            rendered.push_str(&spec.title);
            rendered.push_str(" ---\n");
            let header_end = rendered.len();

            let buffer_range = effective_buffer_range(spec, rope);
            let body_text = rope.slice(buffer_range.clone());
            let body_start = rendered.len();
            rendered.push_str(&body_text);
            let body_end = rendered.len();

            let sep_start = rendered.len();
            if idx + 1 < self.excerpts.len() && !body_text.ends_with('\n') {
                rendered.push('\n');
            }
            let sep_end = rendered.len();

            layouts.push(ExcerptLayout {
                excerpt_id: spec.id,
                buffer_id: spec.buffer_id,
                header_mb_range: header_start..header_end,
                body_mb_range: body_start..body_end,
                separator_mb_range: sep_start..sep_end,
                buffer_range,
            });
        }

        Ok((rendered, layouts))
    }
}

fn effective_buffer_range(spec: &ExcerptSpec, rope: &Rope) -> Range<usize> {
    let len = rope.len_bytes();
    let start = spec.start_anchor.byte_offset.min(len);
    let end = spec.end_anchor.byte_offset.min(len).max(start);

    if spec.context_lines == 0 {
        return start..end;
    }

    let start_line = rope.byte_to_line(start);
    let ctx_start_line = start_line.saturating_sub(spec.context_lines);
    let eff_start = rope.line_to_byte(ctx_start_line).min(start);

    let raw_end_line = rope.byte_to_line(end);
    let end_line = if end > start && raw_end_line > 0 && rope.line_to_byte(raw_end_line) == end {
        raw_end_line - 1
    } else {
        raw_end_line
    };
    let last_line = rope.len_lines().saturating_sub(1);
    let ctx_end_line = end_line.saturating_add(spec.context_lines).min(last_line);
    let eff_end = if ctx_end_line + 1 < rope.len_lines() {
        rope.line_to_byte(ctx_end_line + 1)
    } else {
        len
    }
    .max(end);

    eff_start..eff_end
}

fn ranges_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    !a.is_empty() && !b.is_empty() && a.start < b.end && b.start < a.end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_excerpt_one_shifts_excerpt_two_anchors_in_same_buffer() {
        let src = concat!(
            "fn alpha() {\n",
            "    let x = 1;\n",
            "}\n",
            "\n",
            "fn middle() {}\n",
            "\n",
            "fn beta() {\n",
            "    let y = 2;\n",
            "}\n",
        );
        let buf_id = BufferId(1);
        let mut buffers = BTreeMap::new();
        buffers.insert(buf_id, Rope::from_text(src));

        let alpha_start = src.find("fn alpha").unwrap();
        let alpha_end = src.find("}\n").unwrap() + 2;
        let beta_start = src.find("fn beta").unwrap();
        let beta_end = src.len();

        let mut mb = MultiBuffer::new();
        let ex1 = mb.add_excerpt(buf_id, "src/lib.rs:alpha", alpha_start..alpha_end, 0);
        let ex2 = mb.add_excerpt(buf_id, "src/lib.rs:beta", beta_start..beta_end, 0);

        let before = mb.render_text(&buffers).unwrap();
        assert!(before.contains("let x = 1;"));
        assert!(before.contains("let y = 2;"));
        assert!(!before.contains("fn middle"));

        // Edit inside Excerpt 1: replace `1` with `100_000` (+6 bytes)
        let target_in_mb = before.find("1;").unwrap();
        let edits = mb
            .map_multibuffer_edit(&buffers, target_in_mb..target_in_mb + 1, "100_000")
            .unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].buffer_id, buf_id);

        // Apply the mapped edit to the underlying Rope and notify the MultiBuffer
        let edit = &edits[0];
        let old_end = edit.byte_range.end;
        let new_end = edit.byte_range.start + edit.inserted.len();
        buffers
            .get_mut(&buf_id)
            .unwrap()
            .replace(edit.byte_range.clone(), &edit.inserted);
        mb.notify_underlying_edit(buf_id, edit.byte_range.start, old_end, new_end);

        // Excerpt 2's anchors must have shifted by +6 bytes so it still renders `fn beta` intact
        let ex2_spec = mb.excerpt(ex2).unwrap();
        assert_eq!(ex2_spec.start_anchor.byte_offset, beta_start + 6);
        assert_eq!(ex2_spec.end_anchor.byte_offset, beta_end + 6);

        // Excerpt 1's end anchor also grew by +6 bytes
        let ex1_spec = mb.excerpt(ex1).unwrap();
        assert_eq!(ex1_spec.start_anchor.byte_offset, alpha_start);
        assert_eq!(ex1_spec.end_anchor.byte_offset, alpha_end + 6);

        let after = mb.render_text(&buffers).unwrap();
        assert!(after.contains("let x = 100_000;"));
        assert!(after.contains("fn beta() {\n    let y = 2;\n}"));
        assert!(
            buffers[&buf_id]
                .to_string_owned()
                .contains("let x = 100_000;")
        );
    }

    #[test]
    fn two_way_edits_write_back_to_distinct_underlying_buffers() {
        let mut buffers = HashMap::new();
        buffers.insert(BufferId(10), Rope::from_text("line0\nhello world\nline2\n"));
        buffers.insert(BufferId(20), Rope::from_text("top\nfoo bar\nbottom\n"));

        let mut mb = MultiBuffer::new();
        let ex_a = mb.add_excerpt(BufferId(10), "a.rs", 6..18, 0);
        let ex_b = mb.add_excerpt(BufferId(20), "b.rs", 4..12, 0);

        // Edit Excerpt B via convenience `apply_multibuffer_edit`
        let rendered = mb.render_text(&buffers).unwrap();
        let foo_pos = rendered.find("foo").unwrap();
        let edits_b = mb
            .apply_multibuffer_edit(&mut buffers, foo_pos..foo_pos + 3, "quux")
            .unwrap();
        assert_eq!(edits_b[0].buffer_id, BufferId(20));
        assert_eq!(
            buffers[&BufferId(20)].to_string_owned(),
            "top\nquux bar\nbottom\n"
        );
        assert_eq!(
            buffers[&BufferId(10)].to_string_owned(),
            "line0\nhello world\nline2\n"
        );

        // Edit Excerpt A
        let rendered2 = mb.render_text(&buffers).unwrap();
        let world_pos = rendered2.find("world").unwrap();
        let edits_a = mb
            .apply_multibuffer_edit(&mut buffers, world_pos..world_pos + 5, "ecclesia")
            .unwrap();
        assert_eq!(edits_a[0].buffer_id, BufferId(10));
        assert_eq!(
            buffers[&BufferId(10)].to_string_owned(),
            "line0\nhello ecclesia\nline2\n"
        );

        // Expanding context on Excerpt A reveals surrounding lines `line0` and `line2`
        assert_eq!(mb.expand_excerpt_context(ex_a, 1).unwrap(), 1);
        let rows = mb.rows(&buffers).unwrap();
        assert!(rows.iter().any(|row| matches!(
            row,
            MultiBufferRow::Line { excerpt_id, text, .. } if *excerpt_id == ex_a && text == "line0"
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            MultiBufferRow::Line { excerpt_id, text, .. } if *excerpt_id == ex_b && text == "quux bar"
        )));

        // Editing a header must be rejected
        let err = mb.map_multibuffer_edit(&buffers, 0..4, "bad").unwrap_err();
        assert_eq!(
            err,
            MultiBufferError::HeaderEditForbidden { excerpt_id: ex_a }
        );

        // Removing an excerpt removes it cleanly
        assert!(mb.remove_excerpt(ex_b).is_some());
        assert_eq!(mb.len(), 1);
    }

    #[test]
    fn anchor_bias_rules_cover_insert_delete_and_replace() {
        let left = Anchor::new(BufferId(1), 10, AnchorBias::Left);
        let right = Anchor::new(BufferId(1), 10, AnchorBias::Right);

        // Pure insertion at offset 10
        assert_eq!(left.adjusted_for_edit(10, 10, 15).byte_offset, 10);
        assert_eq!(right.adjusted_for_edit(10, 10, 15).byte_offset, 15);

        // Deletion spanning 5..15
        assert_eq!(left.adjusted_for_edit(5, 15, 5).byte_offset, 5);
        assert_eq!(right.adjusted_for_edit(5, 15, 5).byte_offset, 5);

        // Replacement strictly before anchor (0..4 -> 0..9, delta +5)
        assert_eq!(left.adjusted_for_edit(0, 4, 9).byte_offset, 15);
        assert_eq!(right.adjusted_for_edit(0, 4, 9).byte_offset, 15);

        // Replacement ending right at anchor (4..10 -> 4..12): suffix shifts to 12
        assert_eq!(left.adjusted_for_edit(4, 10, 12).byte_offset, 12);
        assert_eq!(right.adjusted_for_edit(4, 10, 12).byte_offset, 12);
    }

    #[test]
    fn map_multibuffer_edit_rejects_non_char_boundary_ranges() {
        let buf_id = BufferId(1);
        let mut buffers = BTreeMap::new();
        buffers.insert(buf_id, Rope::from_text("hello 🚀 world\n"));

        let mut mb = MultiBuffer::new();
        let ex = mb.add_excerpt(buf_id, "emoji.txt", 0..buffers[&buf_id].len_bytes(), 0);
        let body = mb.excerpt_body_range_in_multibuffer(&buffers, ex).unwrap();
        let rendered = mb.render_text(&buffers).unwrap();
        let emoji_start = body.start + "hello ".len();

        let err = mb
            .map_multibuffer_edit(&buffers, emoji_start + 1..emoji_start + 2, "x")
            .unwrap_err();
        assert_eq!(
            err,
            MultiBufferError::InvalidRange {
                range: (emoji_start + 1)..(emoji_start + 2),
                len: rendered.len(),
            }
        );

        let err_insert = mb
            .map_multibuffer_edit(&buffers, emoji_start + 1..emoji_start + 1, "x")
            .unwrap_err();
        assert_eq!(
            err_insert,
            MultiBufferError::InvalidRange {
                range: (emoji_start + 1)..(emoji_start + 1),
                len: rendered.len(),
            }
        );
    }
}
