//! Tier B Huge-File Lazy Piece-Tree (`ecclesia-text`, Phase 2 `M2.2`).
//!
//! Designed for editing 64 MiB to 10 GiB+ files in constant RAM without `mmap` (eliminating
//! `SIGBUS` crashes on truncated or network-backed files):
//! - Fixed-ceiling LRU [`PagedFileReader`] over standard `Seek` + `Read` (`64 KiB` pages,
//!   default 64 cached pages = `4 MiB` RAM ceiling).
//! - Lazy piece table ([`Piece`], [`PieceSource`]) with append-only add buffer and sequential
//!   typing coalescing.
//! - SIMD-accelerated (`memchr`) sparse `64 KiB` [`LineCheckpoint`] index for lazy and full
//!   `line_to_byte` / `byte_to_line` resolution.
//! - Crash-safe streaming atomic save (`save_atomic`) writing through a sibling `.tmp` file
//!   with `File::sync_all` and atomic rename.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default page size (`64 KiB`) for paged random-access reads.
pub const DEFAULT_PAGE_SIZE: usize = 64 * 1024;
/// Default maximum number of pages kept in the LRU cache (`64 * 64 KiB = 4 MiB`).
pub const DEFAULT_MAX_CACHED_PAGES: usize = 64;
/// Default byte stride (`64 KiB`) between sparse [`LineCheckpoint`] entries.
pub const DEFAULT_CHECKPOINT_STRIDE: usize = 64 * 1024;

/// Monotonic counter used to disambiguate sibling temporary files during [`HugeFileBuffer::save_atomic`].
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Error returned by [`PagedFileReader`] and [`HugeFileBuffer`] operations.
#[derive(Debug, Error)]
pub enum HugeFileError {
    /// Underlying filesystem I/O error.
    #[error("huge-file I/O error: {0}")]
    Io(#[from] io::Error),
    /// Invalid configuration parameter (for example, zero page size or cache capacity).
    #[error("invalid huge-file configuration: {0}")]
    InvalidConfig(&'static str),
    /// Byte offset or range lies outside the logical document bounds.
    #[error("range {start}..{end} out of bounds for buffer length {len}")]
    OutOfBounds {
        /// Requested start byte offset.
        start: u64,
        /// Requested exclusive end byte offset.
        end: u64,
        /// Current logical byte length of the buffer.
        len: u64,
    },
    /// Requested slice length cannot be represented in `usize` on the host architecture.
    #[error("requested slice length {len} exceeds addressable memory")]
    SliceTooLarge {
        /// Requested slice byte count.
        len: u64,
    },
    /// Backing file shrank externally while reading a previously recorded byte span.
    #[error("unexpected EOF at byte offset {offset} (expected {expected} bytes, read {actual})")]
    UnexpectedEof {
        /// File offset where the short read occurred.
        offset: u64,
        /// Number of bytes expected.
        expected: usize,
        /// Number of bytes actually read.
        actual: usize,
    },
}

/// Configuration controlling page size, LRU RAM ceiling, and sparse line checkpoint density.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HugeFileConfig {
    /// Size in bytes of each cached page (default `64 KiB`).
    pub page_size: usize,
    /// Maximum number of pages retained in the LRU cache (default `64`, yielding a `4 MiB` ceiling).
    pub max_cached_pages: usize,
    /// Logical byte interval between sparse [`LineCheckpoint`] entries (default `64 KiB`).
    pub checkpoint_stride: usize,
}

impl HugeFileConfig {
    /// Creates a [`HugeFileConfig`] with the default `64 KiB` pages, `64`-page (`4 MiB`) LRU cap,
    /// and `64 KiB` line checkpoint stride.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            page_size: DEFAULT_PAGE_SIZE,
            max_cached_pages: DEFAULT_MAX_CACHED_PAGES,
            checkpoint_stride: DEFAULT_CHECKPOINT_STRIDE,
        }
    }

    /// Validates that every configured size is strictly positive.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::InvalidConfig`] if `page_size`, `max_cached_pages`, or
    /// `checkpoint_stride` is zero.
    pub const fn validate(self) -> Result<(), HugeFileError> {
        if self.page_size == 0 {
            return Err(HugeFileError::InvalidConfig("page_size must be >= 1"));
        }
        if self.max_cached_pages == 0 {
            return Err(HugeFileError::InvalidConfig(
                "max_cached_pages must be >= 1",
            ));
        }
        if self.checkpoint_stride == 0 {
            return Err(HugeFileError::InvalidConfig(
                "checkpoint_stride must be >= 1",
            ));
        }
        Ok(())
    }

    /// Maximum cached page bytes held in RAM (`page_size * max_cached_pages`).
    #[must_use]
    pub const fn max_cache_bytes(self) -> usize {
        self.page_size.saturating_mul(self.max_cached_pages)
    }
}

impl Default for HugeFileConfig {
    fn default() -> Self {
        Self::new()
    }
}

/// Origin buffer referenced by a [`Piece`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PieceSource {
    /// Unmodified byte span residing in the original backing file (accessed via [`PagedFileReader`]).
    Original,
    /// Newly inserted byte span stored in the in-memory append-only add buffer.
    Added,
}

/// Contiguous byte span within either the original file or the append-only add buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// Backing store containing this span.
    pub source: PieceSource,
    /// Byte offset inside the backing store.
    pub offset: u64,
    /// Byte length of this span.
    pub len: u64,
    /// Cached newline (`\n`) count when already known (`None` for lazily opened original pieces).
    pub newlines: Option<u64>,
}

/// Sparse logical line-index anchor created every `checkpoint_stride` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineCheckpoint {
    /// Logical byte offset from the start of the buffer.
    pub byte_offset: u64,
    /// Exact 0-based line index (number of `\n` bytes strictly preceding `byte_offset`).
    pub line_index: u64,
}

/// Backing storage behind [`PagedFileReader`].
#[derive(Debug)]
enum PageBacking {
    /// Read-only OS file accessed strictly with `Seek` + `Read` (never memory-mapped).
    File { file: File, len: u64, path: PathBuf },
    /// In-memory byte buffer routed through the exact same LRU page cache (ideal for tests).
    Memory(Vec<u8>),
}

impl PageBacking {
    fn len(&self) -> u64 {
        match self {
            Self::File { len, .. } => *len,
            Self::Memory(bytes) => bytes.len() as u64,
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Self::File { path, .. } => Some(path.as_path()),
            Self::Memory(_) => None,
        }
    }

    fn read_page(&mut self, offset: u64, max_len: usize) -> Result<Vec<u8>, HugeFileError> {
        let total = self.len();
        if offset >= total || max_len == 0 {
            return Ok(Vec::new());
        }
        let expected = (total - offset).min(max_len as u64) as usize;
        match self {
            Self::Memory(bytes) => {
                let start = usize::try_from(offset)
                    .map_err(|_| HugeFileError::SliceTooLarge { len: offset })?;
                Ok(bytes[start..start + expected].to_vec())
            }
            Self::File { file, .. } => {
                file.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0_u8; expected];
                let mut filled = 0_usize;
                while filled < expected {
                    match file.read(&mut buf[filled..]) {
                        Ok(0) => {
                            return Err(HugeFileError::UnexpectedEof {
                                offset: offset + filled as u64,
                                expected,
                                actual: filled,
                            });
                        }
                        Ok(n) => filled += n,
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(err) => return Err(HugeFileError::Io(err)),
                    }
                }
                Ok(buf)
            }
        }
    }
}

/// Cached page payload with monotonic LRU recency stamp.
#[derive(Debug)]
struct CachedPage {
    data: Vec<u8>,
    last_used: u64,
}

/// Fixed-ceiling LRU paged random-access reader over `std::fs::File` (`Seek` + `Read`).
///
/// Guarantees zero `SIGBUS` risk (never calls `mmap`) and strictly caps resident page memory
/// at `page_size * max_cached_pages` bytes.
#[derive(Debug)]
pub struct PagedFileReader {
    backing: PageBacking,
    page_size: usize,
    max_cached_pages: usize,
    cache: HashMap<u64, CachedPage>,
    clock: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl PagedFileReader {
    /// Opens `path` for read-only paged access without reading any file data upfront.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::InvalidConfig`] if `page_size` or `max_cached_pages` is zero,
    /// or [`HugeFileError::Io`] if opening or inspecting `path` fails.
    pub fn open(
        path: impl AsRef<Path>,
        page_size: usize,
        max_cached_pages: usize,
    ) -> Result<Self, HugeFileError> {
        if page_size == 0 {
            return Err(HugeFileError::InvalidConfig("page_size must be >= 1"));
        }
        if max_cached_pages == 0 {
            return Err(HugeFileError::InvalidConfig(
                "max_cached_pages must be >= 1",
            ));
        }
        let path_buf = path.as_ref().to_path_buf();
        let file = File::open(&path_buf)?;
        let len = file.metadata()?.len();
        Ok(Self {
            backing: PageBacking::File {
                file,
                len,
                path: path_buf,
            },
            page_size,
            max_cached_pages,
            cache: HashMap::with_capacity(max_cached_pages),
            clock: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        })
    }

    /// Wraps an in-memory byte vector behind the same LRU page cache (useful for deterministic tests).
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::InvalidConfig`] if `page_size` or `max_cached_pages` is zero.
    pub fn from_bytes(
        bytes: Vec<u8>,
        page_size: usize,
        max_cached_pages: usize,
    ) -> Result<Self, HugeFileError> {
        if page_size == 0 {
            return Err(HugeFileError::InvalidConfig("page_size must be >= 1"));
        }
        if max_cached_pages == 0 {
            return Err(HugeFileError::InvalidConfig(
                "max_cached_pages must be >= 1",
            ));
        }
        Ok(Self {
            backing: PageBacking::Memory(bytes),
            page_size,
            max_cached_pages,
            cache: HashMap::with_capacity(max_cached_pages),
            clock: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        })
    }

    /// Total byte length of the underlying file or memory buffer.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.backing.len()
    }

    /// Returns `true` if the backing store contains zero bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Backing filesystem path, if opened from disk.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.backing.path()
    }

    /// Configured page size in bytes.
    #[must_use]
    pub const fn page_size(&self) -> usize {
        self.page_size
    }

    /// Maximum number of resident pages allowed in the LRU cache.
    #[must_use]
    pub const fn max_cached_pages(&self) -> usize {
        self.max_cached_pages
    }

    /// Number of pages currently resident in the LRU cache.
    #[must_use]
    pub fn cached_pages(&self) -> usize {
        self.cache.len()
    }

    /// Total page-cache hits since construction.
    #[must_use]
    pub const fn cache_hits(&self) -> u64 {
        self.hits
    }

    /// Total page-cache misses since construction.
    #[must_use]
    pub const fn cache_misses(&self) -> u64 {
        self.misses
    }

    /// Total LRU page evictions since construction.
    #[must_use]
    pub const fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Reads up to `dst.len()` bytes starting at `offset` into `dst`, returning bytes copied.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::Io`] or [`HugeFileError::UnexpectedEof`] if loading a page fails.
    pub fn read_into(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, HugeFileError> {
        let total = self.len();
        if dst.is_empty() || offset >= total {
            return Ok(0);
        }
        let target_len = (total - offset).min(dst.len() as u64) as usize;
        let page_size_u64 = self.page_size as u64;
        let mut copied = 0_usize;

        while copied < target_len {
            let abs_pos = offset + copied as u64;
            let page_idx = abs_pos / page_size_u64;
            let in_page = (abs_pos % page_size_u64) as usize;
            let page_data = self.load_page(page_idx)?;
            if in_page >= page_data.len() {
                return Err(HugeFileError::UnexpectedEof {
                    offset: abs_pos,
                    expected: target_len - copied,
                    actual: 0,
                });
            }
            let take = (page_data.len() - in_page).min(target_len - copied);
            dst[copied..copied + take].copy_from_slice(&page_data[in_page..in_page + take]);
            copied += take;
        }
        Ok(copied)
    }

    /// Reads `len` bytes starting at `offset` (clamped at EOF) into a freshly allocated `Vec<u8>`.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::Io`] or [`HugeFileError::UnexpectedEof`] if loading a page fails.
    pub fn read_range(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, HugeFileError> {
        let total = self.len();
        if len == 0 || offset >= total {
            return Ok(Vec::new());
        }
        let actual = (total - offset).min(len as u64) as usize;
        let mut out = vec![0_u8; actual];
        let n = self.read_into(offset, &mut out)?;
        out.truncate(n);
        Ok(out)
    }

    fn load_page(&mut self, page_idx: u64) -> Result<&[u8], HugeFileError> {
        self.clock = self.clock.saturating_add(1);
        let tick = self.clock;

        if self.cache.contains_key(&page_idx) {
            self.hits += 1;
            let entry = self
                .cache
                .get_mut(&page_idx)
                .expect("checked contains_key immediately above");
            entry.last_used = tick;
            return Ok(entry.data.as_slice());
        }

        self.misses += 1;
        let page_offset = page_idx.saturating_mul(self.page_size as u64);
        let data = self.backing.read_page(page_offset, self.page_size)?;

        if self.cache.len() >= self.max_cached_pages
            && let Some((&victim_idx, _)) =
                self.cache.iter().min_by_key(|(_, entry)| entry.last_used)
        {
            self.cache.remove(&victim_idx);
            self.evictions += 1;
        }

        self.cache.insert(
            page_idx,
            CachedPage {
                data,
                last_used: tick,
            },
        );
        let entry = self
            .cache
            .get(&page_idx)
            .expect("inserted page immediately above");
        Ok(entry.data.as_slice())
    }
}

/// Tier B huge-file lazy piece-tree buffer with bounded-RAM LRU paging, SIMD sparse line
/// checkpoints, and crash-safe streaming atomic saves.
#[derive(Debug)]
pub struct HugeFileBuffer {
    config: HugeFileConfig,
    original: PagedFileReader,
    added: Vec<u8>,
    pieces: Vec<Piece>,
    total_len: u64,
    checkpoints: Vec<LineCheckpoint>,
    indexed_up_to: u64,
}

impl HugeFileBuffer {
    /// Opens a file lazily in O(1) using [`HugeFileConfig::default`].
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::Io`] if opening or reading metadata for `path` fails.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, HugeFileError> {
        Self::open_with_config(path, HugeFileConfig::default())
    }

    /// Opens a file lazily in O(1) with a custom [`HugeFileConfig`].
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::InvalidConfig`] if `config` has zero dimensions, or
    /// [`HugeFileError::Io`] if opening `path` fails.
    pub fn open_with_config(
        path: impl AsRef<Path>,
        config: HugeFileConfig,
    ) -> Result<Self, HugeFileError> {
        config.validate()?;
        let original = PagedFileReader::open(path, config.page_size, config.max_cached_pages)?;
        Ok(Self::from_reader(original, config))
    }

    /// Constructs a [`HugeFileBuffer`] backed by an in-memory byte vector using default settings.
    #[must_use]
    pub fn from_bytes_in_memory(bytes: Vec<u8>) -> Self {
        let config = HugeFileConfig::default();
        let original =
            PagedFileReader::from_bytes(bytes, config.page_size, config.max_cached_pages)
                .expect("default HugeFileConfig dimensions are strictly positive");
        Self::from_reader(original, config)
    }

    /// Constructs a [`HugeFileBuffer`] backed by an in-memory byte vector with custom settings.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::InvalidConfig`] if `config` has zero dimensions.
    pub fn from_bytes_in_memory_with_config(
        bytes: Vec<u8>,
        config: HugeFileConfig,
    ) -> Result<Self, HugeFileError> {
        config.validate()?;
        let original =
            PagedFileReader::from_bytes(bytes, config.page_size, config.max_cached_pages)?;
        Ok(Self::from_reader(original, config))
    }

    fn from_reader(original: PagedFileReader, config: HugeFileConfig) -> Self {
        let total_len = original.len();
        let pieces = if total_len == 0 {
            Vec::new()
        } else {
            vec![Piece {
                source: PieceSource::Original,
                offset: 0,
                len: total_len,
                newlines: None,
            }]
        };
        Self {
            config,
            original,
            added: Vec::new(),
            pieces,
            total_len,
            checkpoints: vec![LineCheckpoint {
                byte_offset: 0,
                line_index: 0,
            }],
            indexed_up_to: 0,
        }
    }

    /// Returns the active [`HugeFileConfig`].
    #[must_use]
    pub const fn config(&self) -> HugeFileConfig {
        self.config
    }

    /// Returns the current logical byte length of the document.
    #[must_use]
    pub const fn len_bytes(&self) -> u64 {
        self.total_len
    }

    /// Returns `true` when the logical document has zero bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    /// Returns the current ordered slice of [`Piece`] spans forming the document.
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Returns the sparse [`LineCheckpoint`]s indexed so far.
    #[must_use]
    pub fn checkpoints(&self) -> &[LineCheckpoint] {
        &self.checkpoints
    }

    /// Returns a shared reference to the underlying [`PagedFileReader`] (for cache metrics).
    #[must_use]
    pub const fn reader(&self) -> &PagedFileReader {
        &self.original
    }

    /// Inserts `bytes` at logical byte `offset`.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::OutOfBounds`] if `offset > self.len_bytes()`.
    pub fn insert(&mut self, offset: u64, bytes: &[u8]) -> Result<(), HugeFileError> {
        self.replace(offset..offset, bytes)
    }

    /// Deletes the logical byte `range`.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::OutOfBounds`] if `range` is inverted or exceeds `self.len_bytes()`.
    pub fn delete(&mut self, range: Range<u64>) -> Result<(), HugeFileError> {
        self.replace(range, &[])
    }

    /// Replaces the logical byte `range` with `replacement`.
    ///
    /// Sequential insertions at the end of a previously added piece are coalesced to avoid
    /// unbounded piece fragmentation during typing.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::OutOfBounds`] if `range.start > range.end` or
    /// `range.end > self.len_bytes()`.
    pub fn replace(&mut self, range: Range<u64>, replacement: &[u8]) -> Result<(), HugeFileError> {
        if range.start > range.end || range.end > self.total_len {
            return Err(HugeFileError::OutOfBounds {
                start: range.start,
                end: range.end,
                len: self.total_len,
            });
        }
        if range.is_empty() && replacement.is_empty() {
            return Ok(());
        }

        let inserted_piece = if replacement.is_empty() {
            None
        } else {
            let add_offset = self.added.len() as u64;
            self.added.extend_from_slice(replacement);
            let nl = memchr::memchr_iter(b'\n', replacement).count() as u64;
            Some(Piece {
                source: PieceSource::Added,
                offset: add_offset,
                len: replacement.len() as u64,
                newlines: Some(nl),
            })
        };

        let mut new_pieces = Vec::with_capacity(self.pieces.len() + 2);
        let mut cursor = 0_u64;
        let mut inserted_emitted = false;

        for piece in &self.pieces {
            let piece_end = cursor + piece.len;

            // Prefix strictly before `range.start`.
            if piece_end <= range.start {
                push_coalesced(&mut new_pieces, *piece);
            } else if cursor < range.start {
                push_coalesced(
                    &mut new_pieces,
                    Piece {
                        source: piece.source,
                        offset: piece.offset,
                        len: range.start - cursor,
                        newlines: None,
                    },
                );
            }

            // Emit replacement as soon as we reach or cross `range.start`.
            if !inserted_emitted && piece_end >= range.start {
                if let Some(new_piece) = inserted_piece {
                    push_coalesced(&mut new_pieces, new_piece);
                }
                inserted_emitted = true;
            }

            // Suffix strictly after `range.end`.
            if cursor >= range.end {
                push_coalesced(&mut new_pieces, *piece);
            } else if piece_end > range.end {
                let skip = range.end - cursor;
                push_coalesced(
                    &mut new_pieces,
                    Piece {
                        source: piece.source,
                        offset: piece.offset + skip,
                        len: piece_end - range.end,
                        newlines: None,
                    },
                );
            }

            cursor = piece_end;
        }

        if !inserted_emitted && let Some(new_piece) = inserted_piece {
            push_coalesced(&mut new_pieces, new_piece);
        }

        self.pieces = new_pieces;
        self.total_len = self.total_len - (range.end - range.start) + replacement.len() as u64;
        self.invalidate_checkpoints_from(range.start);
        Ok(())
    }

    /// Reads the logical byte span `range` into a freshly allocated `Vec<u8>`.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::OutOfBounds`] if `range` exceeds `self.len_bytes()`,
    /// [`HugeFileError::SliceTooLarge`] if `range` exceeds `usize::MAX`, or an I/O error if
    /// reading backing pages fails.
    pub fn slice(&mut self, range: Range<u64>) -> Result<Vec<u8>, HugeFileError> {
        if range.start > range.end || range.end > self.total_len {
            return Err(HugeFileError::OutOfBounds {
                start: range.start,
                end: range.end,
                len: self.total_len,
            });
        }
        let byte_len = range.end - range.start;
        if byte_len == 0 {
            return Ok(Vec::new());
        }
        let alloc_len = usize::try_from(byte_len)
            .map_err(|_| HugeFileError::SliceTooLarge { len: byte_len })?;
        let mut out = vec![0_u8; alloc_len];
        let read = self.read_logical_into(range.start, &mut out)?;
        out.truncate(read);
        Ok(out)
    }

    /// Reads the logical byte span `range` as a lossy UTF-8 string.
    ///
    /// # Errors
    ///
    /// Propagates any error from [`Self::slice`].
    pub fn slice_utf8_lossy(&mut self, range: Range<u64>) -> Result<String, HugeFileError> {
        let bytes = self.slice(range)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Scans any remaining unindexed bytes with SIMD `memchr` to complete the sparse line
    /// checkpoint index across the entire buffer, returning the total line count (`>= 1`).
    ///
    /// # Errors
    ///
    /// Returns an I/O error if reading backing pages fails.
    pub fn build_line_index_all(&mut self) -> Result<u64, HugeFileError> {
        let mut scratch = vec![0_u8; self.config.page_size.min(self.config.checkpoint_stride)];
        while self.indexed_up_to < self.total_len {
            self.advance_one_checkpoint(&mut scratch)?;
        }
        let total_newlines = self.checkpoints.last().map_or(0, |cp| cp.line_index);
        Ok(total_newlines + 1)
    }

    /// Maps a 0-based `line` index to its starting logical byte offset, lazily extending the
    /// sparse checkpoint index only as far as required.
    ///
    /// Lines beyond the end of the document clamp to `self.len_bytes()`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if reading backing pages fails.
    pub fn line_to_byte(&mut self, line: u64) -> Result<u64, HugeFileError> {
        if line == 0 {
            return Ok(0);
        }

        let scratch_len = self.config.page_size.min(self.config.checkpoint_stride);
        let mut scratch: Option<Vec<u8>> = None;
        while self.checkpoints.last().map_or(0, |cp| cp.line_index) < line
            && self.indexed_up_to < self.total_len
        {
            let buf = scratch.get_or_insert_with(|| vec![0_u8; scratch_len]);
            self.advance_one_checkpoint(buf)?;
        }

        if self.indexed_up_to == self.total_len
            && self.checkpoints.last().map_or(0, |cp| cp.line_index) < line
        {
            return Ok(self.total_len);
        }

        // Last checkpoint whose line_index is strictly below `line` is guaranteed to precede
        // the `(line - 1)`-th newline, even across multi-checkpoint lines or empty lines.
        let idx = self
            .checkpoints
            .partition_point(|cp| cp.line_index < line)
            .saturating_sub(1);
        let cp = self.checkpoints[idx];
        let mut remaining_newlines = line - cp.line_index;
        let mut pos = cp.byte_offset;

        if pos < self.total_len {
            let buf = scratch.get_or_insert_with(|| vec![0_u8; scratch_len]);
            while pos < self.total_len {
                let chunk_len = ((self.total_len - pos).min(buf.len() as u64)) as usize;
                let read = self.read_logical_into(pos, &mut buf[..chunk_len])?;
                if read == 0 {
                    break;
                }
                for nl_pos in memchr::memchr_iter(b'\n', &buf[..read]) {
                    remaining_newlines -= 1;
                    if remaining_newlines == 0 {
                        return Ok(pos + nl_pos as u64 + 1);
                    }
                }
                pos += read as u64;
            }
        }

        Ok(self.total_len)
    }

    /// Maps a logical `byte_offset` to its 0-based line index, lazily extending the sparse
    /// checkpoint index up to `byte_offset`.
    ///
    /// Offsets beyond `self.len_bytes()` clamp to `self.len_bytes()`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if reading backing pages fails.
    pub fn byte_to_line(&mut self, byte_offset: u64) -> Result<u64, HugeFileError> {
        let target = byte_offset.min(self.total_len);
        let scratch_len = self.config.page_size.min(self.config.checkpoint_stride);
        let mut scratch: Option<Vec<u8>> = None;

        while self.indexed_up_to < target {
            let buf = scratch.get_or_insert_with(|| vec![0_u8; scratch_len]);
            self.advance_one_checkpoint(buf)?;
        }

        let idx = self
            .checkpoints
            .partition_point(|cp| cp.byte_offset <= target)
            .saturating_sub(1);
        let cp = self.checkpoints[idx];

        let mut line = cp.line_index;
        let mut pos = cp.byte_offset;
        if pos < target {
            let buf = scratch.get_or_insert_with(|| vec![0_u8; scratch_len]);
            while pos < target {
                let chunk_len = ((target - pos).min(buf.len() as u64)) as usize;
                let read = self.read_logical_into(pos, &mut buf[..chunk_len])?;
                if read == 0 {
                    break;
                }
                line += memchr::memchr_iter(b'\n', &buf[..read]).count() as u64;
                pos += read as u64;
            }
        }
        Ok(line)
    }

    /// Streams all original and added pieces into a sibling `.tmp` file, flushes and calls
    /// `File::sync_all`, and atomically renames the temporary file to `dest_path`.
    ///
    /// Uses a fixed streaming buffer (`config.page_size`) so saving multi-gigabyte files never
    /// materializes the document in memory. When saving in-place over the currently open backing
    /// file, the reader handle is released after `sync_all`, renamed, and cleanly reopened.
    ///
    /// Returns the exact number of bytes written.
    ///
    /// # Errors
    ///
    /// Returns [`HugeFileError::Io`] if creating, writing, syncing, or renaming the file fails.
    pub fn save_atomic(&mut self, dest_path: impl AsRef<Path>) -> Result<u64, HugeFileError> {
        let dest = dest_path.as_ref();
        let tmp_path = sibling_temp_path(dest);

        let write_result = self.stream_to_path(&tmp_path);
        let bytes_written = match write_result {
            Ok(n) => n,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        };

        let same_as_backing = self
            .original
            .path()
            .is_some_and(|backing_path| paths_refer_to_same_target(backing_path, dest));

        if same_as_backing {
            // Release the read handle on Windows before replacing the target file in place.
            let reopen_path = dest.to_path_buf();
            let placeholder = PagedFileReader::from_bytes(
                Vec::new(),
                self.config.page_size,
                self.config.max_cached_pages,
            )?;
            let previous_reader = std::mem::replace(&mut self.original, placeholder);
            drop(previous_reader);

            if let Err(err) = fs::rename(&tmp_path, dest) {
                let _ = fs::remove_file(&tmp_path);
                if let Ok(restored) = PagedFileReader::open(
                    &reopen_path,
                    self.config.page_size,
                    self.config.max_cached_pages,
                ) {
                    self.original = restored;
                }
                return Err(HugeFileError::Io(err));
            }

            let reopened = PagedFileReader::open(
                &reopen_path,
                self.config.page_size,
                self.config.max_cached_pages,
            )?;
            self.original = reopened;
            self.added.clear();
            self.pieces = if bytes_written == 0 {
                Vec::new()
            } else {
                vec![Piece {
                    source: PieceSource::Original,
                    offset: 0,
                    len: bytes_written,
                    newlines: None,
                }]
            };
            self.total_len = bytes_written;
            return Ok(bytes_written);
        }

        if let Err(err) = fs::rename(&tmp_path, dest) {
            let _ = fs::remove_file(&tmp_path);
            return Err(HugeFileError::Io(err));
        }

        Ok(bytes_written)
    }

    fn stream_to_path(&mut self, tmp_path: &Path) -> Result<u64, HugeFileError> {
        let tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tmp_path)?;
        let mut writer = BufWriter::with_capacity(self.config.page_size, tmp_file);
        let mut scratch = vec![0_u8; self.config.page_size];
        let mut written_total = 0_u64;

        let pieces_snapshot = self.pieces.clone();
        for piece in pieces_snapshot {
            match piece.source {
                PieceSource::Original => {
                    let mut remaining = piece.len;
                    let mut src_offset = piece.offset;
                    while remaining > 0 {
                        let chunk = remaining.min(scratch.len() as u64) as usize;
                        let n = self.original.read_into(src_offset, &mut scratch[..chunk])?;
                        if n != chunk {
                            return Err(HugeFileError::UnexpectedEof {
                                offset: src_offset,
                                expected: chunk,
                                actual: n,
                            });
                        }
                        writer.write_all(&scratch[..n])?;
                        src_offset += n as u64;
                        remaining -= n as u64;
                        written_total += n as u64;
                    }
                }
                PieceSource::Added => {
                    let start = usize::try_from(piece.offset)
                        .map_err(|_| HugeFileError::SliceTooLarge { len: piece.offset })?;
                    let len = usize::try_from(piece.len)
                        .map_err(|_| HugeFileError::SliceTooLarge { len: piece.len })?;
                    writer.write_all(&self.added[start..start + len])?;
                    written_total += piece.len;
                }
            }
        }

        writer.flush()?;
        let file = writer
            .into_inner()
            .map_err(|into_err| HugeFileError::Io(into_err.into_error()))?;
        file.sync_all()?;
        Ok(written_total)
    }

    fn read_logical_into(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, HugeFileError> {
        if dst.is_empty() || offset >= self.total_len {
            return Ok(0);
        }
        let target_len = (self.total_len - offset).min(dst.len() as u64) as usize;
        let mut cursor = 0_u64;
        let mut copied = 0_usize;

        for piece in &self.pieces {
            let piece_end = cursor + piece.len;
            if piece_end <= offset {
                cursor = piece_end;
                continue;
            }
            if copied >= target_len {
                break;
            }

            let target_pos = offset + copied as u64;
            let local_start = target_pos - cursor;
            let take = (piece.len - local_start).min((target_len - copied) as u64) as usize;

            match piece.source {
                PieceSource::Original => {
                    let n = self
                        .original
                        .read_into(piece.offset + local_start, &mut dst[copied..copied + take])?;
                    if n != take {
                        return Err(HugeFileError::UnexpectedEof {
                            offset: piece.offset + local_start,
                            expected: take,
                            actual: n,
                        });
                    }
                }
                PieceSource::Added => {
                    let start = usize::try_from(piece.offset + local_start).map_err(|_| {
                        HugeFileError::SliceTooLarge {
                            len: piece.offset + local_start,
                        }
                    })?;
                    dst[copied..copied + take].copy_from_slice(&self.added[start..start + take]);
                }
            }

            copied += take;
            cursor = piece_end;
        }

        Ok(copied)
    }

    fn advance_one_checkpoint(&mut self, scratch: &mut [u8]) -> Result<(), HugeFileError> {
        if self.indexed_up_to >= self.total_len {
            return Ok(());
        }
        let step = (self.total_len - self.indexed_up_to).min(self.config.checkpoint_stride as u64);
        let mut pos = self.indexed_up_to;
        let end = pos + step;
        let mut newlines = 0_u64;

        while pos < end {
            let chunk = ((end - pos).min(scratch.len() as u64)) as usize;
            let n = self.read_logical_into(pos, &mut scratch[..chunk])?;
            if n == 0 {
                break;
            }
            newlines += memchr::memchr_iter(b'\n', &scratch[..n]).count() as u64;
            pos += n as u64;
        }

        let prev_line = self.checkpoints.last().map_or(0, |cp| cp.line_index);
        self.checkpoints.push(LineCheckpoint {
            byte_offset: pos,
            line_index: prev_line + newlines,
        });
        self.indexed_up_to = pos;
        Ok(())
    }

    fn invalidate_checkpoints_from(&mut self, edit_start: u64) {
        let keep = self
            .checkpoints
            .partition_point(|cp| cp.byte_offset <= edit_start)
            .max(1);
        self.checkpoints.truncate(keep);
        self.indexed_up_to = self.checkpoints.last().map_or(0, |cp| cp.byte_offset);
    }
}

fn push_coalesced(pieces: &mut Vec<Piece>, next: Piece) {
    if next.len == 0 {
        return;
    }
    if let Some(last) = pieces.last_mut()
        && last.source == next.source
        && last.offset + last.len == next.offset
    {
        last.len += next.len;
        last.newlines = match (last.newlines, next.newlines) {
            (Some(a), Some(b)) => Some(a + b),
            _ => None,
        };
        return;
    }
    pieces.push(next);
}

fn sibling_temp_path(dest: &Path) -> PathBuf {
    let parent = match dest.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let stem = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ecclesia-save");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".{stem}.ecclesia.{pid}.{seq}.tmp"))
}

fn paths_refer_to_same_target(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<HugeFileConfig>();
    assert_send::<Piece>();
    assert_send::<LineCheckpoint>();
    assert_send::<PagedFileReader>();
    assert_send::<HugeFileBuffer>();
};

#[cfg(test)]
mod tests {
    use super::*;

    fn small_config() -> HugeFileConfig {
        HugeFileConfig {
            page_size: 256,
            max_cached_pages: 4,
            checkpoint_stride: 192,
        }
    }

    fn temp_test_path(label: &str) -> PathBuf {
        let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "ecclesia_piece_tree_{label}_{}_{seq}.dat",
            std::process::id()
        ))
    }

    #[test]
    fn multi_page_edits_and_slices_match_reference_vec() {
        let mut expected: Vec<u8> = (0_u32..400)
            .flat_map(|i| format!("line-{i:04}: ecclesia huge-file payload\n").into_bytes())
            .collect();
        let mut buf =
            HugeFileBuffer::from_bytes_in_memory_with_config(expected.clone(), small_config())
                .unwrap();

        assert_eq!(buf.len_bytes(), expected.len() as u64);

        // Insert across page boundary
        let insert_pos = 1024_usize;
        let inserted = b"INSERTED_HEADER\nSECOND_LINE\n";
        buf.insert(insert_pos as u64, inserted).unwrap();
        expected.splice(insert_pos..insert_pos, inserted.iter().copied());

        // Sequential typing coalesces adjacent Added pieces
        let seq_pos = insert_pos + inserted.len();
        buf.insert(seq_pos as u64, b"abc").unwrap();
        buf.insert((seq_pos + 3) as u64, b"def").unwrap();
        expected.splice(seq_pos..seq_pos, b"abcdef".iter().copied());

        // Delete spanning multiple original and added pieces
        let del_start = 900_usize;
        let del_end = 1500_usize;
        buf.delete(del_start as u64..del_end as u64).unwrap();
        expected.drain(del_start..del_end);

        // Replace near the end of the file
        let rep_start = expected.len() - 400;
        let rep_end = expected.len() - 50;
        let replacement = b"TAIL_REPLACEMENT_BLOCK\nDONE\n";
        buf.replace(rep_start as u64..rep_end as u64, replacement)
            .unwrap();
        expected.splice(rep_start..rep_end, replacement.iter().copied());

        // Verify full slice and random sub-slices match byte-for-byte
        assert_eq!(buf.len_bytes(), expected.len() as u64);
        let full = buf.slice(0..buf.len_bytes()).unwrap();
        assert_eq!(full, expected);

        for (start, end) in [
            (0, 512),
            (777, 2345),
            (expected.len() - 300, expected.len()),
        ] {
            let got = buf.slice(start as u64..end as u64).unwrap();
            assert_eq!(got, expected[start..end], "slice mismatch {start}..{end}");
        }

        // Verify LRU RAM ceiling was strictly respected
        assert!(
            buf.reader().cached_pages() <= small_config().max_cached_pages,
            "LRU ceiling exceeded: {}",
            buf.reader().cached_pages()
        );
        assert!(buf.reader().evictions() > 0);
    }

    #[test]
    fn sparse_line_index_matches_reference_before_and_after_edits() {
        let mut text = String::new();
        // Mix short lines, empty lines, and a line wider than multiple checkpoints
        text.push_str("alpha\n\nbeta\n");
        text.push_str(&"X".repeat(600));
        text.push('\n');
        for i in 0..80 {
            text.push_str(&format!("row-{i:03}-content\n"));
        }
        text.push_str("trailing-without-newline");

        let mut expected = text.into_bytes();
        let mut buf =
            HugeFileBuffer::from_bytes_in_memory_with_config(expected.clone(), small_config())
                .unwrap();

        let verify_line_map = |buf: &mut HugeFileBuffer, expected: &[u8]| {
            let mut line_starts = vec![0_u64];
            for pos in memchr::memchr_iter(b'\n', expected) {
                line_starts.push((pos + 1) as u64);
            }
            let total_lines = buf.build_line_index_all().unwrap();
            assert_eq!(total_lines, line_starts.len() as u64);

            for (line_idx, &want_byte) in line_starts.iter().enumerate() {
                let got_byte = buf.line_to_byte(line_idx as u64).unwrap();
                assert_eq!(got_byte, want_byte, "line_to_byte({line_idx})");
                let got_line = buf.byte_to_line(want_byte).unwrap();
                assert_eq!(got_line, line_idx as u64, "byte_to_line({want_byte})");
            }
            // Out-of-range line clamps to EOF
            assert_eq!(
                buf.line_to_byte(line_starts.len() as u64 + 10).unwrap(),
                expected.len() as u64
            );
        };

        verify_line_map(&mut buf, &expected);

        // Now mutate middle (invalidates checkpoints past edit_start) and re-verify
        let edit_at = 250_usize;
        let added = b"\nNEW_LINE_A\nNEW_LINE_B\n";
        buf.replace(edit_at as u64..(edit_at + 100) as u64, added)
            .unwrap();
        expected.splice(edit_at..(edit_at + 100), added.iter().copied());

        verify_line_map(&mut buf, &expected);
    }

    #[test]
    fn streaming_atomic_save_new_and_in_place_round_trip() {
        let src_path = temp_test_path("src");
        let dst_path = temp_test_path("dst");

        let mut original_bytes: Vec<u8> = (0_u32..120)
            .flat_map(|i| format!("record-{i:04}: original data payload\n").into_bytes())
            .collect();
        fs::write(&src_path, &original_bytes).unwrap();

        let mut buf = HugeFileBuffer::open_with_config(&src_path, small_config()).unwrap();
        buf.insert(0, b"HEADER\n").unwrap();
        original_bytes.splice(0..0, b"HEADER\n".iter().copied());

        buf.delete(500..900).unwrap();
        original_bytes.drain(500..900);

        buf.insert(buf.len_bytes(), b"FOOTER\n").unwrap();
        original_bytes.extend_from_slice(b"FOOTER\n");

        // Save to a separate destination atomically
        let written = buf.save_atomic(&dst_path).unwrap();
        assert_eq!(written, original_bytes.len() as u64);
        assert_eq!(fs::read(&dst_path).unwrap(), original_bytes);

        // Save in-place over the open backing file (tests Windows handle release + reopen)
        buf.insert(7, b"IN_PLACE_PATCH\n").unwrap();
        original_bytes.splice(7..7, b"IN_PLACE_PATCH\n".iter().copied());
        let written_in_place = buf.save_atomic(&src_path).unwrap();
        assert_eq!(written_in_place, original_bytes.len() as u64);
        assert_eq!(fs::read(&src_path).unwrap(), original_bytes);
        assert_eq!(buf.slice(0..buf.len_bytes()).unwrap(), original_bytes);
        assert_eq!(buf.pieces().len(), 1);
        assert_eq!(buf.pieces()[0].source, PieceSource::Original);

        let _ = fs::remove_file(&src_path);
        let _ = fs::remove_file(&dst_path);
    }
}
