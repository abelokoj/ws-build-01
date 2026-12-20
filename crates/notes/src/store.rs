//! Persistent SQLite + FTS5 + content-addressed Zstd blob store for Buffer Notes,
//! Dirty Disk Overlays, Trash recovery, named Snapshots, and Local History Timeline.
//!
//! # On-disk Layout (when opened with [`NotesStore::open_in_dir`])
//!
//! ```text
//! <root_dir>/
//!   notes.db                           SQLite 3 (WAL + NORMAL + foreign_keys=ON + FTS5)
//!   blobs/<2-hex-prefix>/<blake3>.zst  Content-addressed Zstd-compressed blobs
//!   journals/<uuidv7>.wal              Crash-safe append-only delta journals
//! ```
//!
//! # Security Invariant
//!
//! Every on-disk blob and journal filename is strictly constructed from a validated 64-character
//! lowercase BLAKE3 hex hash or canonical lowercase UUIDv7. User-supplied titles, tags, scopes,
//! and disk paths are never used in storage filesystem paths, eliminating path traversal.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::crypto::{CryptoError, NoteKey, decrypt_note, encrypt_note};
use crate::journal::{JournalError, JournalFrame, ReplayResult, append_frame, replay_journal};

/// Default Zstd compression level used for content-addressed blobs.
const ZSTD_LEVEL: i32 = 3;

/// Defensive upper bound on a single decompressed content-addressed blob (64 MiB).
const MAX_DECOMPRESSED_BLOB_BYTES: usize = 64 * 1024 * 1024;

/// Expected hex length of a canonical BLAKE3 digest.
const BLAKE3_HEX_LEN: usize = 64;

/// SQL schema initialization script for `NotesStore`.
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS buffers (
    id              TEXT PRIMARY KEY NOT NULL,
    kind            TEXT NOT NULL,
    scope_kind      TEXT NOT NULL,
    scope_workspace TEXT,
    title           TEXT NOT NULL,
    disk_path       TEXT,
    base_blake3     TEXT,
    language_id     TEXT NOT NULL DEFAULT 'plaintext',
    eol             TEXT NOT NULL DEFAULT 'lf',
    encoding        TEXT NOT NULL DEFAULT 'utf-8',
    pinned          INTEGER NOT NULL DEFAULT 0,
    starred         INTEGER NOT NULL DEFAULT 0,
    color_badge     TEXT,
    is_encrypted    INTEGER NOT NULL DEFAULT 0,
    head_blob_hash  TEXT NOT NULL,
    word_count      INTEGER NOT NULL DEFAULT 0,
    char_count      INTEGER NOT NULL DEFAULT 0,
    cursor_state    TEXT,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL,
    deleted_at_ms   INTEGER
);

CREATE INDEX IF NOT EXISTS idx_buffers_scope_active
    ON buffers (scope_kind, scope_workspace, deleted_at_ms, pinned DESC, updated_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_buffers_disk_path_active
    ON buffers (disk_path, kind, deleted_at_ms);

CREATE INDEX IF NOT EXISTS idx_buffers_trash
    ON buffers (deleted_at_ms);

CREATE TABLE IF NOT EXISTS tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS buffer_tags (
    buffer_id TEXT NOT NULL REFERENCES buffers(id) ON DELETE CASCADE,
    tag_id    INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (buffer_id, tag_id)
);

CREATE INDEX IF NOT EXISTS idx_buffer_tags_tag
    ON buffer_tags (tag_id, buffer_id);

CREATE TABLE IF NOT EXISTS buffer_snapshots (
    id            TEXT PRIMARY KEY NOT NULL,
    buffer_id     TEXT NOT NULL REFERENCES buffers(id) ON DELETE CASCADE,
    label         TEXT,
    blob_hash     TEXT NOT NULL,
    word_count    INTEGER NOT NULL DEFAULT 0,
    char_count    INTEGER NOT NULL DEFAULT 0,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_buffer_snapshots_buffer
    ON buffer_snapshots (buffer_id, created_at_ms DESC);

CREATE TABLE IF NOT EXISTS file_history (
    id            TEXT PRIMARY KEY NOT NULL,
    disk_path     TEXT NOT NULL,
    blob_hash     TEXT NOT NULL,
    byte_len      INTEGER NOT NULL,
    source        TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_file_history_path
    ON file_history (disk_path, created_at_ms DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS buffers_fts USING fts5(
    buffer_id UNINDEXED,
    title,
    body,
    tokenize = 'unicode61'
);
"#;

/// Errors returned by [`NotesStore`] operations.
#[derive(Debug, Error)]
pub enum NotesError {
    /// Underlying SQLite error.
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization error (e.g., cursor state).
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Encryption or decryption error.
    #[error("encryption error: {0}")]
    Crypto(#[from] CryptoError),
    /// Delta journal error.
    #[error("journal error: {0}")]
    Journal(#[from] JournalError),
    /// Zstd compression or decompression failure.
    #[error("Zstd compression error: {0}")]
    Compression(String),
    /// Requested buffer or snapshot ID does not exist.
    #[error("record not found: {0}")]
    NotFound(Uuid),
    /// Referenced content-addressed blob is missing.
    #[error("content-addressed blob not found: {0}")]
    BlobNotFound(String),
    /// Decompressed blob failed BLAKE3 integrity verification.
    #[error("blob integrity mismatch: expected {expected}, actual {actual}")]
    BlobIntegrityMismatch {
        /// Expected BLAKE3 hex hash.
        expected: String,
        /// Actual BLAKE3 hex hash computed after decompression.
        actual: String,
    },
    /// Supplied blob hash is not a canonical 64-character lowercase hex BLAKE3 digest.
    #[error("invalid canonical BLAKE3 blob hash: {0}")]
    InvalidBlobHash(String),
    /// Operation required a [`BufferKind::DiskOverlay`] record.
    #[error("buffer {0} is not a dirty disk overlay")]
    NotADiskOverlay(Uuid),
    /// Operation attempted to read or update an encrypted note without providing a [`NoteKey`].
    #[error("encryption key required for encrypted buffer {0}")]
    EncryptionKeyRequired(Uuid),
    /// Stored text blob was not valid UTF-8.
    #[error("stored note content is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
    /// Database contained an unexpected enum tag, UUID, or integer value.
    #[error("invalid stored value for column `{field}`: {value}")]
    InvalidSchemaValue {
        /// Column or field name.
        field: &'static str,
        /// Offending serialized representation.
        value: String,
    },
}

/// Discriminator between standalone persistent Buffer Notes and dirty overlays of disk files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BufferKind {
    /// Standalone persistent buffer note (not backed by a user file on disk).
    Note,
    /// Unsaved edits overlaid onto an existing on-disk file for zero-nag restart persistence.
    DiskOverlay,
}

impl BufferKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::DiskOverlay => "disk_overlay",
        }
    }

    fn parse(raw: &str) -> Result<Self, NotesError> {
        match raw {
            "note" => Ok(Self::Note),
            "disk_overlay" => Ok(Self::DiskOverlay),
            other => Err(NotesError::InvalidSchemaValue {
                field: "kind",
                value: other.to_owned(),
            }),
        }
    }
}

/// Organizational scope of a buffer note or overlay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", content = "workspace", rename_all = "snake_case")]
pub enum NoteScope {
    /// Visible across all workspaces.
    Global,
    /// Scoped to a specific workspace identifier or canonical root key.
    Workspace(String),
}

/// Line ending style associated with a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    /// Unix line feed (`\n`).
    #[default]
    Lf,
    /// Windows carriage return + line feed (`\r\n`).
    CrLf,
    /// Legacy carriage return (`\r`).
    Cr,
}

impl LineEnding {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::CrLf => "crlf",
            Self::Cr => "cr",
        }
    }

    fn parse(raw: &str) -> Result<Self, NotesError> {
        match raw {
            "lf" => Ok(Self::Lf),
            "crlf" => Ok(Self::CrLf),
            "cr" => Ok(Self::Cr),
            other => Err(NotesError::InvalidSchemaValue {
                field: "eol",
                value: other.to_owned(),
            }),
        }
    }
}

/// Serializable cursor and viewport state persisted alongside each buffer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CursorState {
    /// Zero-based caret line index.
    pub line: u32,
    /// Zero-based caret column index.
    pub column: u32,
    /// Top visible line index in the editor viewport.
    pub scroll_top: u32,
    /// Optional selection anchor `(line, column)` if text is selected.
    pub selection_anchor: Option<(u32, u32)>,
}

/// Metadata record for a persisted buffer note or dirty disk overlay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferRecord {
    /// Canonical UUIDv7 primary key.
    pub id: Uuid,
    /// Whether this record is a standalone note or a dirty disk overlay.
    pub kind: BufferKind,
    /// Global or workspace-scoped visibility.
    pub scope: NoteScope,
    /// Human-readable display title (never used for on-disk storage paths).
    pub title: String,
    /// Associated on-disk file path when [`BufferKind::DiskOverlay`].
    pub disk_path: Option<String>,
    /// BLAKE3 hex digest of the base disk file when the overlay was captured.
    pub base_blake3: Option<String>,
    /// Language identifier for syntax highlighting (e.g., `"markdown"`, `"rust"`).
    pub language_id: String,
    /// Line ending convention.
    pub eol: LineEnding,
    /// Character encoding label (e.g., `"utf-8"`).
    pub encoding: String,
    /// Whether the note is pinned to the top of its list.
    pub pinned: bool,
    /// Whether the note is starred/favorited.
    pub starred: bool,
    /// Optional UI color badge token.
    pub color_badge: Option<String>,
    /// Whether the head content blob is encrypted at rest (`ECLN` envelope).
    pub is_encrypted: bool,
    /// Canonical 64-character lowercase BLAKE3 hex digest of the current head blob.
    pub head_blob_hash: String,
    /// Word count of the plaintext content.
    pub word_count: usize,
    /// Unicode scalar (`char`) count of the plaintext content.
    pub char_count: usize,
    /// Optional persisted cursor and scroll state.
    pub cursor_state: Option<CursorState>,
    /// Creation timestamp in Unix milliseconds.
    pub created_at_ms: u64,
    /// Last modification timestamp in Unix milliseconds.
    pub updated_at_ms: u64,
    /// Soft-deletion timestamp in Unix milliseconds (`None` if active).
    pub deleted_at_ms: Option<u64>,
}

/// Parameters for creating a new persistent Buffer Note via [`NotesStore::create_note`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNoteParams {
    /// Target scope (`Global` or `Workspace`).
    pub scope: NoteScope,
    /// Display title.
    pub title: String,
    /// Initial UTF-8 note contents.
    pub content: String,
    /// Language identifier (defaults to `"plaintext"`).
    pub language_id: String,
    /// Line ending convention (defaults to [`LineEnding::Lf`]).
    pub eol: LineEnding,
    /// Encoding label (defaults to `"utf-8"`).
    pub encoding: String,
    /// Initial pinned state.
    pub pinned: bool,
    /// Initial starred state.
    pub starred: bool,
    /// Optional color badge label.
    pub color_badge: Option<String>,
    /// Optional initial cursor state.
    pub cursor_state: Option<CursorState>,
}

impl NewNoteParams {
    /// Creates parameters for a global plaintext note with sensible defaults.
    #[must_use]
    pub fn global(title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            scope: NoteScope::Global,
            title: title.into(),
            content: content.into(),
            language_id: "plaintext".to_owned(),
            eol: LineEnding::Lf,
            encoding: "utf-8".to_owned(),
            pinned: false,
            starred: false,
            color_badge: None,
            cursor_state: None,
        }
    }

    /// Creates parameters for a workspace-scoped note with sensible defaults.
    #[must_use]
    pub fn workspace(
        workspace: impl Into<String>,
        title: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            scope: NoteScope::Workspace(workspace.into()),
            title: title.into(),
            content: content.into(),
            language_id: "plaintext".to_owned(),
            eol: LineEnding::Lf,
            encoding: "utf-8".to_owned(),
            pinned: false,
            starred: false,
            color_badge: None,
            cursor_state: None,
        }
    }
}

/// A ranked full-text search hit returned by [`NotesStore::search_notes_fts`].
#[derive(Debug, Clone, PartialEq)]
pub struct NoteSearchHit {
    /// Matching buffer's UUIDv7 identifier.
    pub buffer_id: Uuid,
    /// Display title of the matching buffer.
    pub title: String,
    /// Highlighted FTS5 snippet extracted from the indexed body.
    pub snippet: String,
    /// SQLite FTS5 BM25 score (lower / more negative indicates a stronger match).
    pub rank: f64,
}

/// Conflict detection result when comparing a persisted dirty disk overlay against the current file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskOverlayConflict {
    /// On-disk bytes still match `base_blake3`; the dirty overlay can be restored silently.
    CleanRestore {
        /// BLAKE3 hash of the stored dirty overlay content blob.
        overlay_blob_hash: String,
    },
    /// The file on disk changed externally since the overlay was saved.
    ExternalModification {
        /// BLAKE3 hash of the disk file when the overlay was originally captured.
        base_blake3: String,
        /// BLAKE3 hash of the current bytes on disk.
        current_disk_blake3: String,
        /// BLAKE3 hash of the stored dirty overlay content blob.
        overlay_blob_hash: String,
    },
}

/// Point-in-time snapshot of a buffer note stored in `buffer_snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRecord {
    /// Canonical UUIDv7 identifier of this snapshot.
    pub id: Uuid,
    /// Parent buffer UUIDv7.
    pub buffer_id: Uuid,
    /// Optional human-readable snapshot label.
    pub label: Option<String>,
    /// BLAKE3 hex digest of the snapshotted blob.
    pub blob_hash: String,
    /// Word count at snapshot time.
    pub word_count: usize,
    /// Character count at snapshot time.
    pub char_count: usize,
    /// Snapshot creation timestamp in Unix milliseconds.
    pub created_at_ms: u64,
}

/// Entry in the Git-independent Local History Timeline (`file_history`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileHistoryEntry {
    /// Canonical UUIDv7 identifier of this timeline revision.
    pub id: Uuid,
    /// Canonical or workspace-relative disk path recorded for the file.
    pub disk_path: String,
    /// BLAKE3 hex digest of the stored content blob.
    pub blob_hash: String,
    /// Uncompressed byte length of the recorded file content.
    pub byte_len: usize,
    /// Event source label (e.g., `"save"`, `"autosave"`, `"manual"`).
    pub source: String,
    /// Revision timestamp in Unix milliseconds.
    pub created_at_ms: u64,
}

/// Backing blob and journal storage backend.
enum StorageBackend {
    Disk {
        root_dir: PathBuf,
    },
    Memory {
        blobs: HashMap<String, Vec<u8>>,
        journals: HashMap<Uuid, Vec<JournalFrame>>,
    },
}

/// Indestructible persistent store for Buffer Notes, Dirty Disk Overlays, Snapshots, and Local History.
pub struct NotesStore {
    conn: Connection,
    backend: StorageBackend,
    journal_seq: HashMap<Uuid, u64>,
}

impl NotesStore {
    /// Opens or initializes a persistent [`NotesStore`] rooted at `root_dir`.
    ///
    /// Creates `root_dir`, `blobs/`, `journals/`, and `notes.db` configured with
    /// `WAL`, `synchronous = NORMAL`, `foreign_keys = ON`, and SQLite FTS5.
    pub fn open_in_dir(root_dir: impl AsRef<Path>) -> Result<Self, NotesError> {
        let root_dir = root_dir.as_ref().to_path_buf();
        fs::create_dir_all(root_dir.join("blobs"))?;
        fs::create_dir_all(root_dir.join("journals"))?;

        let db_path = root_dir.join("notes.db");
        let conn = Connection::open(db_path)?;
        configure_connection(&conn)?;

        Ok(Self {
            conn,
            backend: StorageBackend::Disk { root_dir },
            journal_seq: HashMap::new(),
        })
    }

    /// Opens an ephemeral in-memory [`NotesStore`] backed by SQLite `:memory:` and in-memory Zstd blobs.
    pub fn open_in_memory() -> Result<Self, NotesError> {
        let conn = Connection::open_in_memory()?;
        configure_connection(&conn)?;

        Ok(Self {
            conn,
            backend: StorageBackend::Memory {
                blobs: HashMap::new(),
                journals: HashMap::new(),
            },
            journal_seq: HashMap::new(),
        })
    }

    /// Returns the root directory if this store is backed by disk, or `None` if in-memory.
    #[must_use]
    pub fn root_dir(&self) -> Option<&Path> {
        match &self.backend {
            StorageBackend::Disk { root_dir } => Some(root_dir.as_path()),
            StorageBackend::Memory { .. } => None,
        }
    }

    /// Returns the canonical on-disk WAL path (`journals/<uuidv7>.wal`) for `buffer_id`, if disk-backed.
    #[must_use]
    pub fn journal_path_for(&self, buffer_id: Uuid) -> Option<PathBuf> {
        match &self.backend {
            StorageBackend::Disk { root_dir } => Some(
                root_dir
                    .join("journals")
                    .join(format!("{}.wal", buffer_id.hyphenated())),
            ),
            StorageBackend::Memory { .. } => None,
        }
    }

    /// Replays and recovers the append-only delta journal for `buffer_id`.
    pub fn replay_note_journal(&self, buffer_id: Uuid) -> Result<ReplayResult, NotesError> {
        match &self.backend {
            StorageBackend::Disk { root_dir } => {
                let path = root_dir
                    .join("journals")
                    .join(format!("{}.wal", buffer_id.hyphenated()));
                Ok(replay_journal(&path)?)
            }
            StorageBackend::Memory { journals, .. } => {
                let frames = journals.get(&buffer_id).cloned().unwrap_or_default();
                Ok(ReplayResult {
                    frames,
                    valid_bytes: 0,
                    truncated_bytes: 0,
                })
            }
        }
    }

    /// Creates a new standalone persistent Buffer Note.
    ///
    /// When `encryption_key` is `Some`, the note body is encrypted into an authenticated `ECLN`
    /// envelope prior to Zstd blob storage, plaintext is omitted from `buffers_fts`, and no
    /// plaintext is written to the WAL journal.
    pub fn create_note(
        &mut self,
        params: NewNoteParams,
        encryption_key: Option<&NoteKey>,
    ) -> Result<BufferRecord, NotesError> {
        let id = Uuid::now_v7();
        let now = now_ms();
        let is_encrypted = encryption_key.is_some();
        let word_count = count_words(&params.content);
        let char_count = count_chars(&params.content);

        let payload_bytes = if let Some(key) = encryption_key {
            encrypt_note(id, params.content.as_bytes(), key)?
        } else {
            params.content.as_bytes().to_vec()
        };
        let head_blob_hash = self.store_blob(&payload_bytes)?;

        if !is_encrypted {
            self.append_journal_snapshot(id, now, &params.content)?;
        }

        let (scope_kind, scope_workspace) = scope_to_columns(&params.scope);
        let cursor_json = serialize_cursor_state(params.cursor_state.as_ref())?;
        let fts_body = if is_encrypted {
            ""
        } else {
            params.content.as_str()
        };
        let id_str = id.hyphenated().to_string();

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO buffers (
                id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                head_blob_hash, word_count, char_count, cursor_state,
                created_at_ms, updated_at_ms, deleted_at_ms
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, NULL, NULL,
                ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16,
                ?17, ?18, NULL
             )",
            params![
                &id_str,
                BufferKind::Note.as_str(),
                scope_kind,
                scope_workspace,
                &params.title,
                &params.language_id,
                params.eol.as_str(),
                &params.encoding,
                bool_to_sql(params.pinned),
                bool_to_sql(params.starred),
                &params.color_badge,
                bool_to_sql(is_encrypted),
                &head_blob_hash,
                usize_to_sql(word_count),
                usize_to_sql(char_count),
                &cursor_json,
                u64_to_sql(now),
                u64_to_sql(now),
            ],
        )?;
        tx.execute(
            "INSERT INTO buffers_fts (buffer_id, title, body) VALUES (?1, ?2, ?3)",
            params![&id_str, &params.title, fts_body],
        )?;
        tx.commit()?;

        self.get_note(id)
    }

    /// Atomically updates a buffer's content: writes a content-addressed Zstd blob, appends to
    /// the crash-safe WAL (for unencrypted notes), and updates SQLite metadata + FTS5 index.
    ///
    /// Encrypted notes strictly omit plaintext from `buffers_fts` and remove any legacy WAL file.
    pub fn update_note_content(
        &mut self,
        buffer_id: Uuid,
        new_content: &str,
        cursor_state: Option<&CursorState>,
        encryption_key: Option<&NoteKey>,
    ) -> Result<BufferRecord, NotesError> {
        let existing = self.get_note(buffer_id)?;
        if existing.is_encrypted && encryption_key.is_none() {
            return Err(NotesError::EncryptionKeyRequired(buffer_id));
        }

        let is_encrypted = existing.is_encrypted || encryption_key.is_some();
        let now = now_ms();
        let word_count = count_words(new_content);
        let char_count = count_chars(new_content);

        let payload_bytes = if let Some(key) = encryption_key {
            encrypt_note(buffer_id, new_content.as_bytes(), key)?
        } else {
            new_content.as_bytes().to_vec()
        };
        let head_blob_hash = self.store_blob(&payload_bytes)?;

        if is_encrypted {
            // Never keep plaintext journal history for an encrypted note.
            self.remove_journal(buffer_id)?;
        } else {
            self.append_journal_snapshot(buffer_id, now, new_content)?;
        }

        let effective_cursor = cursor_state.or(existing.cursor_state.as_ref());
        let cursor_json = serialize_cursor_state(effective_cursor)?;
        let fts_body = if is_encrypted { "" } else { new_content };
        let id_str = buffer_id.hyphenated().to_string();

        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE buffers
             SET is_encrypted = ?2,
                 head_blob_hash = ?3,
                 word_count = ?4,
                 char_count = ?5,
                 cursor_state = ?6,
                 updated_at_ms = ?7
             WHERE id = ?1",
            params![
                &id_str,
                bool_to_sql(is_encrypted),
                &head_blob_hash,
                usize_to_sql(word_count),
                usize_to_sql(char_count),
                &cursor_json,
                u64_to_sql(now),
            ],
        )?;
        tx.execute(
            "DELETE FROM buffers_fts WHERE buffer_id = ?1",
            params![&id_str],
        )?;
        tx.execute(
            "INSERT INTO buffers_fts (buffer_id, title, body) VALUES (?1, ?2, ?3)",
            params![&id_str, &existing.title, fts_body],
        )?;
        tx.commit()?;

        self.get_note(buffer_id)
    }

    /// Updates non-content metadata fields of a buffer and keeps `buffers_fts` synchronized.
    pub fn update_note_metadata(
        &mut self,
        buffer_id: Uuid,
        title: Option<&str>,
        pinned: Option<bool>,
        starred: Option<bool>,
        color_badge: Option<Option<&str>>,
        language_id: Option<&str>,
    ) -> Result<BufferRecord, NotesError> {
        let existing = self.get_note(buffer_id)?;
        let new_title = title.unwrap_or(&existing.title).to_owned();
        let new_pinned = pinned.unwrap_or(existing.pinned);
        let new_starred = starred.unwrap_or(existing.starred);
        let new_color_badge = match color_badge {
            Some(v) => v.map(str::to_owned),
            None => existing.color_badge.clone(),
        };
        let new_language_id = language_id.unwrap_or(&existing.language_id).to_owned();
        let now = now_ms();
        let id_str = buffer_id.hyphenated().to_string();

        let fts_body = if existing.is_encrypted {
            String::new()
        } else {
            let raw = self.load_blob(&existing.head_blob_hash)?;
            String::from_utf8(raw)?
        };

        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE buffers
             SET title = ?2,
                 pinned = ?3,
                 starred = ?4,
                 color_badge = ?5,
                 language_id = ?6,
                 updated_at_ms = ?7
             WHERE id = ?1",
            params![
                &id_str,
                &new_title,
                bool_to_sql(new_pinned),
                bool_to_sql(new_starred),
                &new_color_badge,
                &new_language_id,
                u64_to_sql(now),
            ],
        )?;
        tx.execute(
            "DELETE FROM buffers_fts WHERE buffer_id = ?1",
            params![&id_str],
        )?;
        tx.execute(
            "INSERT INTO buffers_fts (buffer_id, title, body) VALUES (?1, ?2, ?3)",
            params![&id_str, &new_title, &fts_body],
        )?;
        tx.commit()?;

        self.get_note(buffer_id)
    }

    /// Retrieves a [`BufferRecord`] by its UUIDv7 identifier (active or trashed).
    pub fn get_note(&self, buffer_id: Uuid) -> Result<BufferRecord, NotesError> {
        let id_str = buffer_id.hyphenated().to_string();
        let row = self
            .conn
            .query_row(
                "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                        language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                        head_blob_hash, word_count, char_count, cursor_state,
                        created_at_ms, updated_at_ms, deleted_at_ms
                 FROM buffers
                 WHERE id = ?1",
                params![id_str],
                decode_buffer_row,
            )
            .optional()?;

        match row {
            Some(parsed) => parsed,
            None => Err(NotesError::NotFound(buffer_id)),
        }
    }

    /// Loads and (when encrypted) decrypts the current UTF-8 content of `buffer_id`.
    pub fn load_note_content(
        &self,
        buffer_id: Uuid,
        encryption_key: Option<&NoteKey>,
    ) -> Result<String, NotesError> {
        let record = self.get_note(buffer_id)?;
        let raw = self.load_blob(&record.head_blob_hash)?;
        let plaintext = if record.is_encrypted {
            let key = encryption_key.ok_or(NotesError::EncryptionKeyRequired(buffer_id))?;
            decrypt_note(buffer_id, &raw, key)?
        } else {
            raw
        };
        Ok(String::from_utf8(plaintext)?)
    }

    /// Persists an unsaved dirty overlay for an on-disk file, recording `base_blake3` for
    /// restart conflict detection.
    ///
    /// If an active `DiskOverlay` already exists for `disk_path`, it is updated in place.
    pub fn save_dirty_disk_overlay(
        &mut self,
        scope: NoteScope,
        disk_path: &str,
        base_disk_bytes: &[u8],
        dirty_content: &str,
        language_id: &str,
        cursor_state: Option<&CursorState>,
    ) -> Result<BufferRecord, NotesError> {
        let base_blake3 = blake3::hash(base_disk_bytes).to_hex().to_string();
        let head_blob_hash = self.store_blob(dirty_content.as_bytes())?;
        let word_count = count_words(dirty_content);
        let char_count = count_chars(dirty_content);
        let now = now_ms();
        let cursor_json = serialize_cursor_state(cursor_state)?;
        let (scope_kind, scope_workspace) = scope_to_columns(&scope);
        let title = display_title_for_disk_path(disk_path);

        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM buffers
                 WHERE disk_path = ?1 AND kind = ?2 AND deleted_at_ms IS NULL
                 LIMIT 1",
                params![disk_path, BufferKind::DiskOverlay.as_str()],
                |row| row.get(0),
            )
            .optional()?;

        let (id, is_update) = if let Some(id_str) = existing_id {
            let parsed = Uuid::parse_str(&id_str).map_err(|_| NotesError::InvalidSchemaValue {
                field: "id",
                value: id_str,
            })?;
            (parsed, true)
        } else {
            (Uuid::now_v7(), false)
        };
        let id_str = id.hyphenated().to_string();

        self.append_journal_snapshot(id, now, dirty_content)?;

        let tx = self.conn.transaction()?;
        if is_update {
            tx.execute(
                "UPDATE buffers
                 SET scope_kind = ?2,
                     scope_workspace = ?3,
                     title = ?4,
                     base_blake3 = ?5,
                     language_id = ?6,
                     head_blob_hash = ?7,
                     word_count = ?8,
                     char_count = ?9,
                     cursor_state = ?10,
                     updated_at_ms = ?11
                 WHERE id = ?1",
                params![
                    &id_str,
                    scope_kind,
                    scope_workspace,
                    &title,
                    &base_blake3,
                    language_id,
                    &head_blob_hash,
                    usize_to_sql(word_count),
                    usize_to_sql(char_count),
                    &cursor_json,
                    u64_to_sql(now),
                ],
            )?;
            tx.execute(
                "DELETE FROM buffers_fts WHERE buffer_id = ?1",
                params![&id_str],
            )?;
        } else {
            tx.execute(
                "INSERT INTO buffers (
                    id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                    language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                    head_blob_hash, word_count, char_count, cursor_state,
                    created_at_ms, updated_at_ms, deleted_at_ms
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, 'utf-8', 0, 0, NULL, 0,
                    ?10, ?11, ?12, ?13,
                    ?14, ?15, NULL
                 )",
                params![
                    &id_str,
                    BufferKind::DiskOverlay.as_str(),
                    scope_kind,
                    scope_workspace,
                    &title,
                    disk_path,
                    &base_blake3,
                    language_id,
                    LineEnding::Lf.as_str(),
                    &head_blob_hash,
                    usize_to_sql(word_count),
                    usize_to_sql(char_count),
                    &cursor_json,
                    u64_to_sql(now),
                    u64_to_sql(now),
                ],
            )?;
        }

        tx.execute(
            "INSERT INTO buffers_fts (buffer_id, title, body) VALUES (?1, ?2, ?3)",
            params![&id_str, &title, dirty_content],
        )?;
        tx.commit()?;

        self.get_note(id)
    }

    /// Looks up an active dirty disk overlay associated with `disk_path`, if any.
    pub fn find_disk_overlay_by_path(
        &self,
        disk_path: &str,
    ) -> Result<Option<BufferRecord>, NotesError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                        language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                        head_blob_hash, word_count, char_count, cursor_state,
                        created_at_ms, updated_at_ms, deleted_at_ms
                 FROM buffers
                 WHERE disk_path = ?1 AND kind = ?2 AND deleted_at_ms IS NULL
                 LIMIT 1",
                params![disk_path, BufferKind::DiskOverlay.as_str()],
                decode_buffer_row,
            )
            .optional()?;

        match row {
            Some(parsed) => Ok(Some(parsed?)),
            None => Ok(None),
        }
    }

    /// Compares `current_disk_bytes` against the overlay's recorded `base_blake3` to determine
    /// whether the dirty overlay can be silently restored or if the file changed externally.
    pub fn check_disk_overlay_conflict(
        &self,
        buffer_id: Uuid,
        current_disk_bytes: &[u8],
    ) -> Result<DiskOverlayConflict, NotesError> {
        let record = self.get_note(buffer_id)?;
        if record.kind != BufferKind::DiskOverlay {
            return Err(NotesError::NotADiskOverlay(buffer_id));
        }
        let base_blake3 = record
            .base_blake3
            .ok_or_else(|| NotesError::InvalidSchemaValue {
                field: "base_blake3",
                value: "<null>".to_owned(),
            })?;
        let current_disk_blake3 = blake3::hash(current_disk_bytes).to_hex().to_string();

        if current_disk_blake3 == base_blake3 {
            Ok(DiskOverlayConflict::CleanRestore {
                overlay_blob_hash: record.head_blob_hash,
            })
        } else {
            Ok(DiskOverlayConflict::ExternalModification {
                base_blake3,
                current_disk_blake3,
                overlay_blob_hash: record.head_blob_hash,
            })
        }
    }

    /// Searches active (non-trashed) notes using SQLite FTS5 BM25 ranking.
    ///
    /// Encrypted note bodies are omitted from `buffers_fts` and therefore never match body queries.
    pub fn search_notes_fts(&self, query: &str) -> Result<Vec<NoteSearchHit>, NotesError> {
        let escaped_query = escape_fts5_query(query);
        if escaped_query.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = self.conn.prepare(
            "SELECT b.id, b.title, snippet(buffers_fts, 2, '[', ']', '...', 16), bm25(buffers_fts)
             FROM buffers_fts
             JOIN buffers b ON b.id = buffers_fts.buffer_id
             WHERE buffers_fts MATCH ?1 AND b.deleted_at_ms IS NULL
             ORDER BY bm25(buffers_fts) ASC",
        )?;

        let rows = stmt.query_map(params![&escaped_query], |row| {
            let id_str: String = row.get(0)?;
            let title: String = row.get(1)?;
            let snippet: String = row.get(2)?;
            let rank: f64 = row.get(3)?;
            Ok((id_str, title, snippet, rank))
        })?;

        let mut hits = Vec::new();
        for row in rows {
            let (id_str, title, snippet, rank) = row?;
            let buffer_id =
                Uuid::parse_str(&id_str).map_err(|_| NotesError::InvalidSchemaValue {
                    field: "id",
                    value: id_str,
                })?;
            hits.push(NoteSearchHit {
                buffer_id,
                title,
                snippet,
                rank,
            });
        }
        Ok(hits)
    }

    /// Attaches a normalized tag to `buffer_id`, creating the tag if it does not yet exist.
    pub fn add_tag(&mut self, buffer_id: Uuid, tag: &str) -> Result<(), NotesError> {
        let _ = self.get_note(buffer_id)?;
        let normalized = tag.trim();
        if normalized.is_empty() {
            return Ok(());
        }

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO tags (name) VALUES (?1)",
            params![normalized],
        )?;
        let tag_id: i64 = tx.query_row(
            "SELECT id FROM tags WHERE name = ?1",
            params![normalized],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO buffer_tags (buffer_id, tag_id) VALUES (?1, ?2)",
            params![buffer_id.hyphenated().to_string(), tag_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Detaches a tag from `buffer_id` if present.
    pub fn remove_tag(&mut self, buffer_id: Uuid, tag: &str) -> Result<(), NotesError> {
        let normalized = tag.trim();
        self.conn.execute(
            "DELETE FROM buffer_tags
             WHERE buffer_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
            params![buffer_id.hyphenated().to_string(), normalized],
        )?;
        Ok(())
    }

    /// Lists all tags attached to `buffer_id` in alphabetical order.
    pub fn list_tags_for_buffer(&self, buffer_id: Uuid) -> Result<Vec<String>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name
             FROM tags t
             JOIN buffer_tags bt ON bt.tag_id = t.id
             WHERE bt.buffer_id = ?1
             ORDER BY t.name ASC",
        )?;
        let rows = stmt.query_map(params![buffer_id.hyphenated().to_string()], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Lists active (non-trashed) buffers within `scope`, ordered with pinned first, then newest.
    pub fn list_by_scope(&self, scope: &NoteScope) -> Result<Vec<BufferRecord>, NotesError> {
        let (scope_kind, scope_workspace) = scope_to_columns(scope);
        let mut stmt = match scope_workspace {
            Some(_) => self.conn.prepare(
                "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                        language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                        head_blob_hash, word_count, char_count, cursor_state,
                        created_at_ms, updated_at_ms, deleted_at_ms
                 FROM buffers
                 WHERE scope_kind = ?1 AND scope_workspace = ?2 AND deleted_at_ms IS NULL
                 ORDER BY pinned DESC, updated_at_ms DESC, id DESC",
            )?,
            None => self.conn.prepare(
                "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                        language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                        head_blob_hash, word_count, char_count, cursor_state,
                        created_at_ms, updated_at_ms, deleted_at_ms
                 FROM buffers
                 WHERE scope_kind = ?1 AND scope_workspace IS NULL AND deleted_at_ms IS NULL
                 ORDER BY pinned DESC, updated_at_ms DESC, id DESC",
            )?,
        };

        let mut results = Vec::new();
        match scope_workspace {
            Some(ws) => {
                let rows = stmt.query_map(params![scope_kind, ws], decode_buffer_row)?;
                for row in rows {
                    results.push(row??);
                }
            }
            None => {
                let rows = stmt.query_map(params![scope_kind], decode_buffer_row)?;
                for row in rows {
                    results.push(row??);
                }
            }
        }
        Ok(results)
    }

    /// Lists all active (non-trashed) buffers carrying `tag`.
    pub fn list_by_tag(&self, tag: &str) -> Result<Vec<BufferRecord>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT b.id, b.kind, b.scope_kind, b.scope_workspace, b.title, b.disk_path, b.base_blake3,
                    b.language_id, b.eol, b.encoding, b.pinned, b.starred, b.color_badge, b.is_encrypted,
                    b.head_blob_hash, b.word_count, b.char_count, b.cursor_state,
                    b.created_at_ms, b.updated_at_ms, b.deleted_at_ms
             FROM buffers b
             JOIN buffer_tags bt ON bt.buffer_id = b.id
             JOIN tags t ON t.id = bt.tag_id
             WHERE t.name = ?1 AND b.deleted_at_ms IS NULL
             ORDER BY b.pinned DESC, b.updated_at_ms DESC, b.id DESC",
        )?;
        let rows = stmt.query_map(params![tag.trim()], decode_buffer_row)?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row??);
        }
        Ok(results)
    }

    /// Lists all active (non-trashed) buffers across every scope for zero-nag restart restoration.
    pub fn list_active_buffers(&self) -> Result<Vec<BufferRecord>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                    language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                    head_blob_hash, word_count, char_count, cursor_state,
                    created_at_ms, updated_at_ms, deleted_at_ms
             FROM buffers
             WHERE deleted_at_ms IS NULL
             ORDER BY pinned DESC, updated_at_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map([], decode_buffer_row)?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row??);
        }
        Ok(results)
    }

    /// Moves `buffer_id` to Trash by setting `deleted_at_ms` without destroying content or history.
    pub fn soft_delete_to_trash(&mut self, buffer_id: Uuid) -> Result<(), NotesError> {
        let now = now_ms();
        let affected = self.conn.execute(
            "UPDATE buffers SET deleted_at_ms = ?2, updated_at_ms = ?2 WHERE id = ?1",
            params![buffer_id.hyphenated().to_string(), u64_to_sql(now)],
        )?;
        if affected == 0 {
            return Err(NotesError::NotFound(buffer_id));
        }
        Ok(())
    }

    /// Restores a previously soft-deleted buffer from Trash back to active status.
    pub fn restore_from_trash(&mut self, buffer_id: Uuid) -> Result<BufferRecord, NotesError> {
        let now = now_ms();
        let affected = self.conn.execute(
            "UPDATE buffers SET deleted_at_ms = NULL, updated_at_ms = ?2 WHERE id = ?1",
            params![buffer_id.hyphenated().to_string(), u64_to_sql(now)],
        )?;
        if affected == 0 {
            return Err(NotesError::NotFound(buffer_id));
        }
        self.get_note(buffer_id)
    }

    /// Lists all soft-deleted buffers currently in Trash, most recently deleted first.
    pub fn list_trash(&self) -> Result<Vec<BufferRecord>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, scope_kind, scope_workspace, title, disk_path, base_blake3,
                    language_id, eol, encoding, pinned, starred, color_badge, is_encrypted,
                    head_blob_hash, word_count, char_count, cursor_state,
                    created_at_ms, updated_at_ms, deleted_at_ms
             FROM buffers
             WHERE deleted_at_ms IS NOT NULL
             ORDER BY deleted_at_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map([], decode_buffer_row)?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row??);
        }
        Ok(results)
    }

    /// Permanently deletes trashed buffers (all if `older_than_ms` is `None`, or those with
    /// `deleted_at_ms <= cutoff` when `Some(cutoff)`).
    ///
    /// Returns the number of buffers permanently purged.
    pub fn purge_trash(&mut self, older_than_ms: Option<u64>) -> Result<usize, NotesError> {
        let target_ids: Vec<String> = {
            let mut ids = Vec::new();
            match older_than_ms {
                Some(cutoff) => {
                    let mut stmt = self.conn.prepare(
                        "SELECT id FROM buffers
                         WHERE deleted_at_ms IS NOT NULL AND deleted_at_ms <= ?1",
                    )?;
                    let rows =
                        stmt.query_map(params![u64_to_sql(cutoff)], |row| row.get::<_, String>(0))?;
                    for row in rows {
                        ids.push(row?);
                    }
                }
                None => {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id FROM buffers WHERE deleted_at_ms IS NOT NULL")?;
                    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                    for row in rows {
                        ids.push(row?);
                    }
                }
            }
            ids
        };

        if target_ids.is_empty() {
            return Ok(0);
        }

        let tx = self.conn.transaction()?;
        for id_str in &target_ids {
            tx.execute(
                "DELETE FROM buffers_fts WHERE buffer_id = ?1",
                params![id_str],
            )?;
            tx.execute("DELETE FROM buffers WHERE id = ?1", params![id_str])?;
        }
        tx.commit()?;

        for id_str in &target_ids {
            if let Ok(uuid) = Uuid::parse_str(id_str) {
                let _ = self.remove_journal(uuid);
            }
        }

        self.gc_orphaned_blobs()?;

        Ok(target_ids.len())
    }

    /// Creates a named or automatic point-in-time snapshot of `buffer_id`'s current head blob.
    pub fn create_snapshot(
        &mut self,
        buffer_id: Uuid,
        label: Option<&str>,
    ) -> Result<SnapshotRecord, NotesError> {
        let record = self.get_note(buffer_id)?;
        let snapshot_id = Uuid::now_v7();
        let now = now_ms();

        self.conn.execute(
            "INSERT INTO buffer_snapshots (
                id, buffer_id, label, blob_hash, word_count, char_count, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                snapshot_id.hyphenated().to_string(),
                buffer_id.hyphenated().to_string(),
                label,
                &record.head_blob_hash,
                usize_to_sql(record.word_count),
                usize_to_sql(record.char_count),
                u64_to_sql(now),
            ],
        )?;

        Ok(SnapshotRecord {
            id: snapshot_id,
            buffer_id,
            label: label.map(str::to_owned),
            blob_hash: record.head_blob_hash,
            word_count: record.word_count,
            char_count: record.char_count,
            created_at_ms: now,
        })
    }

    /// Lists all snapshots recorded for `buffer_id`, newest first.
    pub fn list_snapshots(&self, buffer_id: Uuid) -> Result<Vec<SnapshotRecord>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, buffer_id, label, blob_hash, word_count, char_count, created_at_ms
             FROM buffer_snapshots
             WHERE buffer_id = ?1
             ORDER BY created_at_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map(
            params![buffer_id.hyphenated().to_string()],
            decode_snapshot_row,
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row??);
        }
        Ok(out)
    }

    /// Restores `buffer_id` to a previously captured snapshot (`snapshot_id`), updating the head
    /// blob reference, counts, WAL (if unencrypted), and FTS5 index atomically.
    pub fn restore_snapshot(
        &mut self,
        buffer_id: Uuid,
        snapshot_id: Uuid,
        encryption_key: Option<&NoteKey>,
    ) -> Result<BufferRecord, NotesError> {
        let existing = self.get_note(buffer_id)?;
        let snapshot = self
            .conn
            .query_row(
                "SELECT id, buffer_id, label, blob_hash, word_count, char_count, created_at_ms
                 FROM buffer_snapshots
                 WHERE id = ?1 AND buffer_id = ?2",
                params![
                    snapshot_id.hyphenated().to_string(),
                    buffer_id.hyphenated().to_string(),
                ],
                decode_snapshot_row,
            )
            .optional()?;

        let snapshot = match snapshot {
            Some(parsed) => parsed?,
            None => return Err(NotesError::NotFound(snapshot_id)),
        };

        let blob = self.load_blob(&snapshot.blob_hash)?;
        let fts_body = if existing.is_encrypted {
            let key = encryption_key.ok_or(NotesError::EncryptionKeyRequired(buffer_id))?;
            let _verified_plaintext = Zeroizing::new(decrypt_note(buffer_id, &blob, key)?);
            String::new()
        } else {
            String::from_utf8(blob)?
        };

        let now = now_ms();
        if !existing.is_encrypted {
            self.append_journal_snapshot(buffer_id, now, &fts_body)?;
        }

        let id_str = buffer_id.hyphenated().to_string();
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE buffers
             SET head_blob_hash = ?2,
                 word_count = ?3,
                 char_count = ?4,
                 updated_at_ms = ?5
             WHERE id = ?1",
            params![
                &id_str,
                &snapshot.blob_hash,
                usize_to_sql(snapshot.word_count),
                usize_to_sql(snapshot.char_count),
                u64_to_sql(now),
            ],
        )?;
        tx.execute(
            "DELETE FROM buffers_fts WHERE buffer_id = ?1",
            params![&id_str],
        )?;
        tx.execute(
            "INSERT INTO buffers_fts (buffer_id, title, body) VALUES (?1, ?2, ?3)",
            params![&id_str, &existing.title, &fts_body],
        )?;
        tx.commit()?;

        self.get_note(buffer_id)
    }

    /// Records a Git-independent Local History Timeline revision for an on-disk file.
    pub fn record_local_file_history(
        &mut self,
        disk_path: &str,
        content: &[u8],
        source: &str,
    ) -> Result<FileHistoryEntry, NotesError> {
        let id = Uuid::now_v7();
        let now = now_ms();
        let blob_hash = self.store_blob(content)?;
        let byte_len = content.len();

        self.conn.execute(
            "INSERT INTO file_history (
                id, disk_path, blob_hash, byte_len, source, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id.hyphenated().to_string(),
                disk_path,
                &blob_hash,
                usize_to_sql(byte_len),
                source,
                u64_to_sql(now),
            ],
        )?;

        Ok(FileHistoryEntry {
            id,
            disk_path: disk_path.to_owned(),
            blob_hash,
            byte_len,
            source: source.to_owned(),
            created_at_ms: now,
        })
    }

    /// Lists Local History Timeline entries for `disk_path`, newest first.
    pub fn list_local_file_history(
        &self,
        disk_path: &str,
    ) -> Result<Vec<FileHistoryEntry>, NotesError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, disk_path, blob_hash, byte_len, source, created_at_ms
             FROM file_history
             WHERE disk_path = ?1
             ORDER BY created_at_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![disk_path], decode_file_history_row)?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row??);
        }
        Ok(entries)
    }

    /// Loads, decompresses, and BLAKE3-verifies a content-addressed Zstd blob.
    ///
    /// Rejects any non-canonical hash before touching the filesystem so path traversal is impossible.
    pub fn load_blob(&self, blob_hash: &str) -> Result<Vec<u8>, NotesError> {
        validate_blake3_hex(blob_hash)?;

        let compressed = match &self.backend {
            StorageBackend::Disk { root_dir } => {
                let path = blob_disk_path(root_dir, blob_hash)?;
                if !path.exists() {
                    return Err(NotesError::BlobNotFound(blob_hash.to_owned()));
                }
                fs::read(path)?
            }
            StorageBackend::Memory { blobs, .. } => blobs
                .get(blob_hash)
                .cloned()
                .ok_or_else(|| NotesError::BlobNotFound(blob_hash.to_owned()))?,
        };

        let decoder = zstd::stream::read::Decoder::new(compressed.as_slice())
            .map_err(|err| NotesError::Compression(err.to_string()))?;
        let mut limited = decoder.take((MAX_DECOMPRESSED_BLOB_BYTES as u64) + 1);
        let mut decompressed = Vec::new();
        limited
            .read_to_end(&mut decompressed)
            .map_err(|err| NotesError::Compression(err.to_string()))?;
        if decompressed.len() > MAX_DECOMPRESSED_BLOB_BYTES {
            return Err(NotesError::Compression(format!(
                "decompressed blob exceeds maximum allowed size of {MAX_DECOMPRESSED_BLOB_BYTES} bytes"
            )));
        }

        let actual = blake3::hash(&decompressed).to_hex().to_string();
        if actual != blob_hash {
            return Err(NotesError::BlobIntegrityMismatch {
                expected: blob_hash.to_owned(),
                actual,
            });
        }
        Ok(decompressed)
    }

    fn store_blob(&mut self, raw_bytes: &[u8]) -> Result<String, NotesError> {
        let hash = blake3::hash(raw_bytes).to_hex().to_string();
        validate_blake3_hex(&hash)?;

        let compressed = zstd::stream::encode_all(raw_bytes, ZSTD_LEVEL)
            .map_err(|err| NotesError::Compression(err.to_string()))?;

        match &mut self.backend {
            StorageBackend::Disk { root_dir } => {
                let final_path = blob_disk_path(root_dir, &hash)?;
                if final_path.exists() {
                    return Ok(hash);
                }
                if let Some(parent) = final_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let tmp_name = format!("{}.tmp.{}", hash, Uuid::now_v7().hyphenated());
                let tmp_path = final_path.with_file_name(tmp_name);
                {
                    let mut file = OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&tmp_path)?;
                    file.write_all(&compressed)?;
                    file.sync_all()?;
                }
                if let Err(err) = fs::rename(&tmp_path, &final_path) {
                    if final_path.exists() {
                        let _ = fs::remove_file(&tmp_path);
                    } else {
                        let _ = fs::remove_file(&tmp_path);
                        return Err(NotesError::Io(err));
                    }
                }
            }
            StorageBackend::Memory { blobs, .. } => {
                blobs.entry(hash.clone()).or_insert(compressed);
            }
        }

        Ok(hash)
    }

    fn gc_orphaned_blobs(&mut self) -> Result<(), NotesError> {
        let mut referenced = HashSet::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT head_blob_hash FROM buffers
                 UNION
                 SELECT blob_hash FROM buffer_snapshots
                 UNION
                 SELECT blob_hash FROM file_history",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                referenced.insert(row?);
            }
        }

        match &mut self.backend {
            StorageBackend::Disk { root_dir } => {
                let blobs_dir = root_dir.join("blobs");
                let Ok(prefix_dirs) = fs::read_dir(&blobs_dir) else {
                    return Ok(());
                };
                for prefix_entry in prefix_dirs.flatten() {
                    let prefix_path = prefix_entry.path();
                    if !prefix_path.is_dir() {
                        continue;
                    }
                    let Ok(files) = fs::read_dir(&prefix_path) else {
                        continue;
                    };
                    for file_entry in files.flatten() {
                        let file_path = file_entry.path();
                        let Some(name) = file_entry.file_name().to_str().map(str::to_owned) else {
                            continue;
                        };
                        let Some(hash) = name.strip_suffix(".zst") else {
                            continue;
                        };
                        if validate_blake3_hex(hash).is_ok() && !referenced.contains(hash) {
                            let _ = fs::remove_file(&file_path);
                        }
                    }
                }
            }
            StorageBackend::Memory { blobs, .. } => {
                blobs.retain(|hash, _| referenced.contains(hash));
            }
        }

        Ok(())
    }

    fn next_journal_seq(&mut self, buffer_id: Uuid) -> Result<u64, NotesError> {
        if let Some(seq) = self.journal_seq.get_mut(&buffer_id) {
            *seq = seq.saturating_add(1);
            return Ok(*seq);
        }

        let last_seq = match &self.backend {
            StorageBackend::Disk { root_dir } => {
                let path = root_dir
                    .join("journals")
                    .join(format!("{}.wal", buffer_id.hyphenated()));
                if path.exists() {
                    let replay = replay_journal(&path)?;
                    replay.frames.last().map_or(0, |f| f.seq)
                } else {
                    0
                }
            }
            StorageBackend::Memory { journals, .. } => journals
                .get(&buffer_id)
                .and_then(|frames| frames.last())
                .map_or(0, |f| f.seq),
        };

        let next = last_seq.saturating_add(1);
        self.journal_seq.insert(buffer_id, next);
        Ok(next)
    }

    fn append_journal_snapshot(
        &mut self,
        buffer_id: Uuid,
        ts_ms: u64,
        content: &str,
    ) -> Result<(), NotesError> {
        let seq = self.next_journal_seq(buffer_id)?;
        let frame = JournalFrame::full_snapshot(seq, ts_ms, content);
        match &mut self.backend {
            StorageBackend::Disk { root_dir } => {
                let path = root_dir
                    .join("journals")
                    .join(format!("{}.wal", buffer_id.hyphenated()));
                append_frame(&path, &frame)?;
            }
            StorageBackend::Memory { journals, .. } => {
                journals.entry(buffer_id).or_default().push(frame);
            }
        }
        Ok(())
    }

    fn remove_journal(&mut self, buffer_id: Uuid) -> Result<(), NotesError> {
        self.journal_seq.remove(&buffer_id);
        match &mut self.backend {
            StorageBackend::Disk { root_dir } => {
                let path = root_dir
                    .join("journals")
                    .join(format!("{}.wal", buffer_id.hyphenated()));
                if path.exists() {
                    fs::remove_file(path)?;
                }
            }
            StorageBackend::Memory { journals, .. } => {
                journals.remove(&buffer_id);
            }
        }
        Ok(())
    }
}

fn configure_connection(conn: &Connection) -> Result<(), NotesError> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA cache_size = -256;
         PRAGMA mmap_size = 0;
         PRAGMA journal_size_limit = 524288;",
    )?;
    conn.execute_batch(SCHEMA_SQL)?;
    Ok(())
}

/// Escapes an arbitrary user search query into a safe SQLite FTS5 `MATCH` expression.
///
/// Quotes literal terms (escaping embedded `"` as `""`) so punctuation like `air-gapped`,
/// `src/main.rs`, or stray quotes never trigger FTS5 syntax errors, while preserving valid
/// binary `AND`/`OR`/`NOT` operators between terms and trailing `*` prefix matching.
fn escape_fts5_query(raw: &str) -> String {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    let mut prev_is_term = false;

    for (idx, &tok) in tokens.iter().enumerate() {
        let is_binary_op = matches!(tok, "AND" | "OR" | "NOT");
        let next_is_term = tokens
            .get(idx + 1)
            .is_some_and(|next| !matches!(*next, "AND" | "OR" | "NOT"));

        if is_binary_op && prev_is_term && next_is_term {
            parts.push(tok.to_owned());
            prev_is_term = false;
            continue;
        }

        let (stem, is_prefix) = if let Some(prefix) = tok.strip_suffix('*') {
            let trimmed = prefix.trim_end_matches('*');
            if trimmed.chars().any(char::is_alphanumeric) {
                (trimmed, true)
            } else {
                (tok, false)
            }
        } else {
            (tok, false)
        };

        let escaped = stem.replace('"', "\"\"");
        if is_prefix {
            parts.push(format!("\"{escaped}\"*"));
        } else {
            parts.push(format!("\"{escaped}\""));
        }
        prev_is_term = true;
    }

    parts.join(" ")
}

/// Validates that `hash` is strictly a canonical 64-character lowercase hexadecimal BLAKE3 digest.
fn validate_blake3_hex(hash: &str) -> Result<(), NotesError> {
    if hash.len() != BLAKE3_HEX_LEN || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(NotesError::InvalidBlobHash(hash.to_owned()));
    }
    Ok(())
}

fn blob_disk_path(root_dir: &Path, blob_hash: &str) -> Result<PathBuf, NotesError> {
    validate_blake3_hex(blob_hash)?;
    let prefix = &blob_hash[..2];
    Ok(root_dir
        .join("blobs")
        .join(prefix)
        .join(format!("{blob_hash}.zst")))
}

fn scope_to_columns(scope: &NoteScope) -> (&'static str, Option<&str>) {
    match scope {
        NoteScope::Global => ("global", None),
        NoteScope::Workspace(ws) => ("workspace", Some(ws.as_str())),
    }
}

fn columns_to_scope(
    scope_kind: &str,
    scope_workspace: Option<String>,
) -> Result<NoteScope, NotesError> {
    match scope_kind {
        "global" => Ok(NoteScope::Global),
        "workspace" => match scope_workspace {
            Some(ws) => Ok(NoteScope::Workspace(ws)),
            None => Err(NotesError::InvalidSchemaValue {
                field: "scope_workspace",
                value: "<null>".to_owned(),
            }),
        },
        other => Err(NotesError::InvalidSchemaValue {
            field: "scope_kind",
            value: other.to_owned(),
        }),
    }
}

fn display_title_for_disk_path(disk_path: &str) -> String {
    Path::new(disk_path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map_or_else(|| disk_path.to_owned(), str::to_owned)
}

fn serialize_cursor_state(cursor: Option<&CursorState>) -> Result<Option<String>, NotesError> {
    match cursor {
        Some(state) => Ok(Some(serde_json::to_string(state)?)),
        None => Ok(None),
    }
}

#[must_use]
fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

#[must_use]
fn count_chars(text: &str) -> usize {
    text.chars().count()
}

#[must_use]
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|dur| u64::try_from(dur.as_millis()).ok())
        .unwrap_or(0)
}

#[must_use]
const fn bool_to_sql(value: bool) -> i64 {
    if value { 1 } else { 0 }
}

#[must_use]
fn u64_to_sql(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[must_use]
fn usize_to_sql(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn sql_to_u64(field: &'static str, value: i64) -> Result<u64, NotesError> {
    u64::try_from(value).map_err(|_| NotesError::InvalidSchemaValue {
        field,
        value: value.to_string(),
    })
}

fn sql_to_usize(field: &'static str, value: i64) -> Result<usize, NotesError> {
    usize::try_from(value).map_err(|_| NotesError::InvalidSchemaValue {
        field,
        value: value.to_string(),
    })
}

fn decode_buffer_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<BufferRecord, NotesError>> {
    let id_str: String = row.get(0)?;
    let kind_str: String = row.get(1)?;
    let scope_kind: String = row.get(2)?;
    let scope_workspace: Option<String> = row.get(3)?;
    let title: String = row.get(4)?;
    let disk_path: Option<String> = row.get(5)?;
    let base_blake3: Option<String> = row.get(6)?;
    let language_id: String = row.get(7)?;
    let eol_str: String = row.get(8)?;
    let encoding: String = row.get(9)?;
    let pinned_i: i64 = row.get(10)?;
    let starred_i: i64 = row.get(11)?;
    let color_badge: Option<String> = row.get(12)?;
    let encrypted_i: i64 = row.get(13)?;
    let head_blob_hash: String = row.get(14)?;
    let word_count_i: i64 = row.get(15)?;
    let char_count_i: i64 = row.get(16)?;
    let cursor_json: Option<String> = row.get(17)?;
    let created_i: i64 = row.get(18)?;
    let updated_i: i64 = row.get(19)?;
    let deleted_i: Option<i64> = row.get(20)?;

    let parsed = (|| -> Result<BufferRecord, NotesError> {
        let id = Uuid::parse_str(&id_str).map_err(|_| NotesError::InvalidSchemaValue {
            field: "id",
            value: id_str,
        })?;
        let kind = BufferKind::parse(&kind_str)?;
        let scope = columns_to_scope(&scope_kind, scope_workspace)?;
        let eol = LineEnding::parse(&eol_str)?;
        let cursor_state = match cursor_json {
            Some(raw) => Some(serde_json::from_str::<CursorState>(&raw)?),
            None => None,
        };
        let deleted_at_ms = match deleted_i {
            Some(v) => Some(sql_to_u64("deleted_at_ms", v)?),
            None => None,
        };

        Ok(BufferRecord {
            id,
            kind,
            scope,
            title,
            disk_path,
            base_blake3,
            language_id,
            eol,
            encoding,
            pinned: pinned_i != 0,
            starred: starred_i != 0,
            color_badge,
            is_encrypted: encrypted_i != 0,
            head_blob_hash,
            word_count: sql_to_usize("word_count", word_count_i)?,
            char_count: sql_to_usize("char_count", char_count_i)?,
            cursor_state,
            created_at_ms: sql_to_u64("created_at_ms", created_i)?,
            updated_at_ms: sql_to_u64("updated_at_ms", updated_i)?,
            deleted_at_ms,
        })
    })();

    Ok(parsed)
}

fn decode_snapshot_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<SnapshotRecord, NotesError>> {
    let id_str: String = row.get(0)?;
    let buffer_id_str: String = row.get(1)?;
    let label: Option<String> = row.get(2)?;
    let blob_hash: String = row.get(3)?;
    let word_count_i: i64 = row.get(4)?;
    let char_count_i: i64 = row.get(5)?;
    let created_i: i64 = row.get(6)?;

    let parsed = (|| -> Result<SnapshotRecord, NotesError> {
        let id = Uuid::parse_str(&id_str).map_err(|_| NotesError::InvalidSchemaValue {
            field: "id",
            value: id_str,
        })?;
        let buffer_id =
            Uuid::parse_str(&buffer_id_str).map_err(|_| NotesError::InvalidSchemaValue {
                field: "buffer_id",
                value: buffer_id_str,
            })?;
        Ok(SnapshotRecord {
            id,
            buffer_id,
            label,
            blob_hash,
            word_count: sql_to_usize("word_count", word_count_i)?,
            char_count: sql_to_usize("char_count", char_count_i)?,
            created_at_ms: sql_to_u64("created_at_ms", created_i)?,
        })
    })();

    Ok(parsed)
}

fn decode_file_history_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<FileHistoryEntry, NotesError>> {
    let id_str: String = row.get(0)?;
    let disk_path: String = row.get(1)?;
    let blob_hash: String = row.get(2)?;
    let byte_len_i: i64 = row.get(3)?;
    let source: String = row.get(4)?;
    let created_i: i64 = row.get(5)?;

    let parsed = (|| -> Result<FileHistoryEntry, NotesError> {
        let id = Uuid::parse_str(&id_str).map_err(|_| NotesError::InvalidSchemaValue {
            field: "id",
            value: id_str,
        })?;
        Ok(FileHistoryEntry {
            id,
            disk_path,
            blob_hash,
            byte_len: sql_to_usize("byte_len", byte_len_i)?,
            source,
            created_at_ms: sql_to_u64("created_at_ms", created_i)?,
        })
    })();

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_hash_rejects_path_traversal_and_non_canonical_inputs() {
        let store = NotesStore::open_in_memory().unwrap();
        let upper = "A".repeat(64);
        let slash = format!("{}/{}", "a".repeat(32), "b".repeat(31));
        for bad in [
            "../etc/passwd",
            "..\\windows\\system32",
            "0123456789abcdef",
            upper.as_str(),
            slash.as_str(),
        ] {
            let err = store.load_blob(bad).unwrap_err();
            assert!(
                matches!(err, NotesError::InvalidBlobHash(_)),
                "expected InvalidBlobHash for {bad:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn tags_and_scopes_filter_cleanly() {
        let mut store = NotesStore::open_in_memory().unwrap();
        let n1 = store
            .create_note(NewNoteParams::global("Scratchpad", "global ideas"), None)
            .unwrap();
        let n2 = store
            .create_note(
                NewNoteParams::workspace("repo-alpha", "Design", "architecture notes"),
                None,
            )
            .unwrap();

        store.add_tag(n1.id, "ideas").unwrap();
        store.add_tag(n1.id, "urgent").unwrap();
        store.add_tag(n2.id, "ideas").unwrap();

        assert_eq!(
            store.list_tags_for_buffer(n1.id).unwrap(),
            vec!["ideas", "urgent"]
        );
        assert_eq!(store.list_by_scope(&NoteScope::Global).unwrap().len(), 1);
        assert_eq!(
            store
                .list_by_scope(&NoteScope::Workspace("repo-alpha".to_owned()))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.list_by_tag("ideas").unwrap().len(), 2);

        store.remove_tag(n1.id, "urgent").unwrap();
        assert_eq!(store.list_tags_for_buffer(n1.id).unwrap(), vec!["ideas"]);
    }

    #[test]
    fn snapshots_create_list_and_restore() {
        let mut store = NotesStore::open_in_memory().unwrap();
        let note = store
            .create_note(NewNoteParams::global("Draft", "Version one content"), None)
            .unwrap();
        let snap1 = store.create_snapshot(note.id, Some("v1")).unwrap();

        store
            .update_note_content(note.id, "Version two rewritten completely", None, None)
            .unwrap();
        assert_eq!(
            store.load_note_content(note.id, None).unwrap(),
            "Version two rewritten completely"
        );

        let snapshots = store.list_snapshots(note.id).unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].id, snap1.id);
        assert_eq!(snapshots[0].label.as_deref(), Some("v1"));

        let restored = store.restore_snapshot(note.id, snap1.id, None).unwrap();
        assert_eq!(restored.head_blob_hash, snap1.blob_hash);
        assert_eq!(
            store.load_note_content(note.id, None).unwrap(),
            "Version one content"
        );
    }

    #[test]
    fn fts5_escapes_punctuation_and_special_queries_without_syntax_error() {
        let mut store = NotesStore::open_in_memory().unwrap();
        let note = store
            .create_note(
                NewNoteParams::global(
                    "Air-gapped Notes",
                    "Edited src/main.rs in air-gapped mode with \"quotes\".",
                ),
                None,
            )
            .unwrap();

        let hits_hyphen = store.search_notes_fts("air-gapped").unwrap();
        assert_eq!(hits_hyphen.len(), 1);
        assert_eq!(hits_hyphen[0].buffer_id, note.id);

        let hits_path = store.search_notes_fts("src/main.rs").unwrap();
        assert_eq!(hits_path.len(), 1);
        assert_eq!(hits_path[0].buffer_id, note.id);

        // Unmatched quotes, column syntax, and bare operators must not error.
        assert!(store.search_notes_fts("\"unterminated").is_ok());
        assert!(store.search_notes_fts("nonexistent_col:foo").is_ok());
        assert!(store.search_notes_fts("AND OR NOT *").is_ok());
    }

    #[test]
    fn purge_trash_garbage_collects_orphaned_blobs_while_keeping_shared_blobs() {
        let root = std::env::temp_dir().join(format!("ecclesia_notes_gc_{}", Uuid::now_v7()));
        let mut store = NotesStore::open_in_dir(&root).unwrap();

        let orphan_note = store
            .create_note(
                NewNoteParams::global("Orphan", "unique content to gc"),
                None,
            )
            .unwrap();
        let shared_note = store
            .create_note(NewNoteParams::global("Shared", "shared content kept"), None)
            .unwrap();
        let keeper_note = store
            .create_note(NewNoteParams::global("Keeper", "shared content kept"), None)
            .unwrap();

        let orphan_blob = blob_disk_path(&root, &orphan_note.head_blob_hash).unwrap();
        let shared_blob = blob_disk_path(&root, &shared_note.head_blob_hash).unwrap();
        assert!(orphan_blob.exists());
        assert!(shared_blob.exists());
        assert_eq!(shared_note.head_blob_hash, keeper_note.head_blob_hash);

        store.soft_delete_to_trash(orphan_note.id).unwrap();
        store.soft_delete_to_trash(shared_note.id).unwrap();
        assert_eq!(store.purge_trash(None).unwrap(), 2);

        assert!(
            !orphan_blob.exists(),
            "orphaned blob must be deleted on purge"
        );
        assert!(
            shared_blob.exists(),
            "shared blob referenced by active note must remain"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
