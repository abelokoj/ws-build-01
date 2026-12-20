//! Pure-Rust text storage engine for Ecclesia Editor.
//!
//! Zero UI or OS windowing dependencies. Provides:
//! - Tier A: Copy-on-write B+ `SumTree` [`rope::Rope`] with O(log N) word, character, grapheme,
//!   line, paragraph, and UTF-16 summary monoids (`T4`).
//! - Tier B: Lazy Piece-Tree [`piece_tree::HugeFileBuffer`] for 64MB–10GB files with bounded LRU
//!   paged I/O, SIMD `memchr` sparse line checkpoints, and crash-safe atomic save.
//! - Two-way editable [`multibuffer::MultiBuffer`] projecting live editable excerpts with stable anchors.
//! - Persistent non-linear branching [`undo::UndoTree`] DAG & [`encoding`] engine (`T5`).

pub mod encoding;
pub mod multibuffer;
pub mod piece_tree;
pub mod rope;
pub mod undo;

pub use encoding::{DecodedText, LineEnding, TextEncoding, decode_bytes, encode_text};
pub use multibuffer::{
    Anchor, AnchorBias, BufferId, BufferStore, BufferStoreMut, ExcerptId, ExcerptSpec, MappedEdit,
    MultiBuffer, MultiBufferError, MultiBufferRow,
};
pub use piece_tree::{
    DEFAULT_CHECKPOINT_STRIDE, DEFAULT_MAX_CACHED_PAGES, DEFAULT_PAGE_SIZE, HugeFileBuffer,
    HugeFileConfig, HugeFileError, LineCheckpoint, PagedFileReader, Piece, PieceSource,
};
pub use rope::{EdgeClass, Rope, TextSummary, Utf16Pos, WordSummary};
pub use undo::{EditKind, TextEdit, UndoNode, UndoNodeId, UndoPersistenceError, UndoTree};
