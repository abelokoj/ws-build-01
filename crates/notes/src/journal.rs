//! Crash-safe append-only binary delta journal (`journals/<uuidv7>.wal`).
//!
//! Each edit or snapshot is encoded as a self-framing record protected by a CRC32C checksum:
//!
//! ```text
//! [Magic "EJRN" (4B) | seq u64 LE (8B) | ts_ms u64 LE (8B) | payload_len u32 LE (4B) | payload_json (payload_len B) | crc32c u32 LE (4B)]
//! ```
//!
//! The CRC32C covers the entire frame header and JSON payload (`Magic..payload_json`).
//! On recovery, [`replay_journal`] reads every valid prefix frame and safely truncates any
//! torn or corrupted trailing frame so earlier committed edits are never lost.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Four-byte magic prefix identifying an Ecclesia journal frame.
pub const JOURNAL_MAGIC: [u8; 4] = *b"EJRN";

/// Byte length of the fixed frame header (`4 + 8 + 8 + 4 = 24`).
pub const JOURNAL_HEADER_LEN: usize = 24;

/// Byte length of the CRC32C trailer appended to each frame.
pub const JOURNAL_TRAILER_LEN: usize = 4;

/// Minimum byte length of any complete frame (header + trailer).
pub const MIN_JOURNAL_FRAME_LEN: usize = JOURNAL_HEADER_LEN + JOURNAL_TRAILER_LEN;

/// Defensive upper bound on a single journal frame's JSON payload (64 MiB).
pub const MAX_JOURNAL_PAYLOAD_LEN: usize = 64 * 1024 * 1024;

/// Errors produced when encoding, appending, replaying, or applying journal frames.
#[derive(Debug, Error)]
pub enum JournalError {
    /// Filesystem I/O failed while reading, appending, syncing, or truncating a journal file.
    #[error("journal I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization failed while encoding a journal frame payload.
    #[error("journal payload serialization error: {0}")]
    Serialize(#[from] serde_json::Error),
    /// Frame payload exceeded [`MAX_JOURNAL_PAYLOAD_LEN`].
    #[error("journal payload length {len} exceeds maximum allowed {max} bytes")]
    PayloadTooLarge {
        /// Actual serialized payload length in bytes.
        len: usize,
        /// Configured maximum length in bytes.
        max: usize,
    },
    /// A [`JournalPayload::DeltaEdit`] referenced an out-of-bounds or non-UTF-8-boundary byte range.
    #[error(
        "invalid delta edit byte range {start_byte}..{end_byte} for buffer of length {content_len}"
    )]
    InvalidDeltaRange {
        /// Requested start byte offset.
        start_byte: usize,
        /// Requested end byte offset.
        end_byte: usize,
        /// Current buffer length in bytes.
        content_len: usize,
    },
}

/// Logical edit operation stored inside a [`JournalFrame`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JournalPayload {
    /// Complete replacement of the buffer contents.
    FullSnapshot {
        /// Full UTF-8 buffer text.
        content: String,
    },
    /// Incremental byte-range replacement on the current buffer contents.
    DeltaEdit {
        /// Inclusive start byte offset in the current UTF-8 buffer.
        start_byte: usize,
        /// Exclusive end byte offset in the current UTF-8 buffer.
        end_byte: usize,
        /// Replacement UTF-8 text inserted at `start_byte..end_byte`.
        inserted: String,
    },
}

/// A single sequenced, timestamped record in a note's append-only delta journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalFrame {
    /// Monotonically increasing sequence number for the note's journal.
    pub seq: u64,
    /// Unix timestamp in milliseconds when the frame was recorded.
    pub ts_ms: u64,
    /// Full snapshot or incremental delta payload.
    pub payload: JournalPayload,
}

impl JournalFrame {
    /// Constructs a [`JournalFrame`] carrying a [`JournalPayload::FullSnapshot`].
    #[must_use]
    pub fn full_snapshot(seq: u64, ts_ms: u64, content: impl Into<String>) -> Self {
        Self {
            seq,
            ts_ms,
            payload: JournalPayload::FullSnapshot {
                content: content.into(),
            },
        }
    }

    /// Constructs a [`JournalFrame`] carrying a [`JournalPayload::DeltaEdit`].
    #[must_use]
    pub fn delta_edit(
        seq: u64,
        ts_ms: u64,
        start_byte: usize,
        end_byte: usize,
        inserted: impl Into<String>,
    ) -> Self {
        Self {
            seq,
            ts_ms,
            payload: JournalPayload::DeltaEdit {
                start_byte,
                end_byte,
                inserted: inserted.into(),
            },
        }
    }
}

/// Outcome of replaying a journal file via [`replay_journal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayResult {
    /// All valid frames recovered in write order.
    pub frames: Vec<JournalFrame>,
    /// Number of valid committed bytes retained in the WAL file.
    pub valid_bytes: u64,
    /// Number of torn or corrupted trailing bytes truncated during recovery (`0` if clean).
    pub truncated_bytes: u64,
}

/// Encodes a [`JournalFrame`] into its wire binary representation with a trailing CRC32C.
pub fn encode_frame(frame: &JournalFrame) -> Result<Vec<u8>, JournalError> {
    let payload_json = serde_json::to_vec(&frame.payload)?;
    if payload_json.len() > MAX_JOURNAL_PAYLOAD_LEN {
        return Err(JournalError::PayloadTooLarge {
            len: payload_json.len(),
            max: MAX_JOURNAL_PAYLOAD_LEN,
        });
    }
    let payload_len =
        u32::try_from(payload_json.len()).map_err(|_| JournalError::PayloadTooLarge {
            len: payload_json.len(),
            max: MAX_JOURNAL_PAYLOAD_LEN,
        })?;

    let total_len = JOURNAL_HEADER_LEN + payload_json.len() + JOURNAL_TRAILER_LEN;
    let mut buf = Vec::with_capacity(total_len);
    buf.extend_from_slice(&JOURNAL_MAGIC);
    buf.extend_from_slice(&frame.seq.to_le_bytes());
    buf.extend_from_slice(&frame.ts_ms.to_le_bytes());
    buf.extend_from_slice(&payload_len.to_le_bytes());
    buf.extend_from_slice(&payload_json);

    let checksum = crc32c::crc32c(&buf);
    buf.extend_from_slice(&checksum.to_le_bytes());
    Ok(buf)
}

/// Appends a single [`JournalFrame`] to `path` and flushes file data and metadata with `sync_all`.
///
/// Creates parent directories and the WAL file if they do not yet exist.
/// Returns the number of bytes appended.
pub fn append_frame(path: &Path, frame: &JournalFrame) -> Result<usize, JournalError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let encoded = encode_frame(frame)?;
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&encoded)?;
    file.sync_all()?;
    Ok(encoded.len())
}

/// Replays every valid frame from the WAL at `path` and safely truncates any torn or corrupt tail.
///
/// If the file does not exist, returns an empty [`ReplayResult`] without creating a file.
pub fn replay_journal(path: &Path) -> Result<ReplayResult, JournalError> {
    if !path.exists() {
        return Ok(ReplayResult {
            frames: Vec::new(),
            valid_bytes: 0,
            truncated_bytes: 0,
        });
    }

    let bytes = fs::read(path)?;
    let (frames, valid_offset) = parse_valid_prefix(&bytes);
    let truncated_bytes = (bytes.len() - valid_offset) as u64;

    if truncated_bytes > 0 {
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(valid_offset as u64)?;
        file.sync_all()?;
    }

    Ok(ReplayResult {
        frames,
        valid_bytes: valid_offset as u64,
        truncated_bytes,
    })
}

/// Reconstructs buffer text by applying `frames` sequentially onto `initial`.
pub fn apply_frames(initial: &str, frames: &[JournalFrame]) -> Result<String, JournalError> {
    let mut content = initial.to_owned();
    for frame in frames {
        match &frame.payload {
            JournalPayload::FullSnapshot { content: full } => {
                content.clear();
                content.push_str(full);
            }
            JournalPayload::DeltaEdit {
                start_byte,
                end_byte,
                inserted,
            } => {
                if *start_byte > *end_byte
                    || *end_byte > content.len()
                    || !content.is_char_boundary(*start_byte)
                    || !content.is_char_boundary(*end_byte)
                {
                    return Err(JournalError::InvalidDeltaRange {
                        start_byte: *start_byte,
                        end_byte: *end_byte,
                        content_len: content.len(),
                    });
                }
                content.replace_range(*start_byte..*end_byte, inserted);
            }
        }
    }
    Ok(content)
}

fn parse_valid_prefix(bytes: &[u8]) -> (Vec<JournalFrame>, usize) {
    let mut frames = Vec::new();
    let mut offset = 0usize;

    while offset < bytes.len() {
        let remaining = bytes.len() - offset;
        if remaining < MIN_JOURNAL_FRAME_LEN {
            break;
        }

        if bytes[offset..offset + 4] != JOURNAL_MAGIC {
            break;
        }

        let seq = u64::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
            bytes[offset + 8],
            bytes[offset + 9],
            bytes[offset + 10],
            bytes[offset + 11],
        ]);
        let ts_ms = u64::from_le_bytes([
            bytes[offset + 12],
            bytes[offset + 13],
            bytes[offset + 14],
            bytes[offset + 15],
            bytes[offset + 16],
            bytes[offset + 17],
            bytes[offset + 18],
            bytes[offset + 19],
        ]);
        let payload_len = u32::from_le_bytes([
            bytes[offset + 20],
            bytes[offset + 21],
            bytes[offset + 22],
            bytes[offset + 23],
        ]) as usize;

        if payload_len > MAX_JOURNAL_PAYLOAD_LEN {
            break;
        }

        let Some(frame_len) = JOURNAL_HEADER_LEN
            .checked_add(payload_len)
            .and_then(|n| n.checked_add(JOURNAL_TRAILER_LEN))
        else {
            break;
        };

        if frame_len > remaining {
            break;
        }

        let payload_start = offset + JOURNAL_HEADER_LEN;
        let payload_end = payload_start + payload_len;
        let crc_start = payload_end;
        let stored_crc = u32::from_le_bytes([
            bytes[crc_start],
            bytes[crc_start + 1],
            bytes[crc_start + 2],
            bytes[crc_start + 3],
        ]);
        let computed_crc = crc32c::crc32c(&bytes[offset..payload_end]);
        if stored_crc != computed_crc {
            break;
        }

        let Ok(payload) =
            serde_json::from_slice::<JournalPayload>(&bytes[payload_start..payload_end])
        else {
            break;
        };

        frames.push(JournalFrame {
            seq,
            ts_ms,
            payload,
        });
        offset += frame_len;
    }

    (frames, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_wal_path(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_notes_journal_test_{}_{}",
            label,
            Uuid::now_v7()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}.wal", Uuid::now_v7()))
    }

    #[test]
    fn fault_injection_truncate_last_frame_at_every_byte_offset() {
        let base_path = temp_wal_path("fault_every_byte");
        let frames = vec![
            JournalFrame::full_snapshot(1, 1_700_000_001_000, "Hello world"),
            JournalFrame::delta_edit(2, 1_700_000_002_000, 5, 5, ", Ecclesia"),
            JournalFrame::delta_edit(3, 1_700_000_003_000, 15, 21, " Editor!"),
            JournalFrame::delta_edit(4, 1_700_000_004_000, 23, 23, " [unsaved tail frame]"),
        ];

        let mut offsets = Vec::new();
        let mut cursor = 0usize;
        for frame in &frames {
            offsets.push(cursor);
            cursor += append_frame(&base_path, frame).unwrap();
        }
        let full_bytes = fs::read(&base_path).unwrap();
        assert_eq!(full_bytes.len(), cursor);

        let last_frame_start = offsets[3];
        let expected_prior = &frames[..3];
        let expected_text = apply_frames("", expected_prior).unwrap();
        assert_eq!(expected_text, "Hello, Ecclesia Editor!");

        // Truncate at EVERY byte offset within the final frame (exclusive of full valid frame).
        for cut in last_frame_start..full_bytes.len() {
            let cut_path = base_path.parent().unwrap().join(format!("cut_{cut}.wal"));
            fs::write(&cut_path, &full_bytes[..cut]).unwrap();

            let result = replay_journal(&cut_path).unwrap();
            assert_eq!(
                result.frames, expected_prior,
                "failed to preserve all prior frames when truncated at byte {cut}"
            );
            assert_eq!(result.valid_bytes, last_frame_start as u64);
            assert_eq!(result.truncated_bytes, (cut - last_frame_start) as u64);

            // On-disk file must now be cleanly truncated to `last_frame_start`.
            let after_len = fs::metadata(&cut_path).unwrap().len();
            assert_eq!(after_len, last_frame_start as u64);

            // Second replay must report zero truncated bytes and identical text.
            let second = replay_journal(&cut_path).unwrap();
            assert_eq!(second.truncated_bytes, 0);
            assert_eq!(apply_frames("", &second.frames).unwrap(), expected_text);

            // Appending a new frame after recovery must succeed cleanly.
            let recovery_frame = JournalFrame::delta_edit(4, 1_700_000_005_000, 23, 23, " OK");
            append_frame(&cut_path, &recovery_frame).unwrap();
            let third = replay_journal(&cut_path).unwrap();
            assert_eq!(third.frames.len(), 4);
            assert_eq!(
                apply_frames("", &third.frames).unwrap(),
                "Hello, Ecclesia Editor! OK"
            );

            let _ = fs::remove_file(&cut_path);
        }

        let _ = fs::remove_dir_all(base_path.parent().unwrap());
    }

    #[test]
    fn corrupt_crc_or_payload_in_last_frame_is_truncated_safely() {
        let wal_path = temp_wal_path("corrupt_crc");
        let f1 = JournalFrame::full_snapshot(1, 100, "Alpha");
        let f2 = JournalFrame::delta_edit(2, 200, 5, 5, " Beta");
        let f3 = JournalFrame::delta_edit(3, 300, 10, 10, " Gamma");

        let len1 = append_frame(&wal_path, &f1).unwrap();
        let len2 = append_frame(&wal_path, &f2).unwrap();
        let _len3 = append_frame(&wal_path, &f3).unwrap();

        let mut raw = fs::read(&wal_path).unwrap();
        // Corrupt a byte inside the third frame's payload.
        let corrupt_idx = len1 + len2 + JOURNAL_HEADER_LEN + 2;
        raw[corrupt_idx] ^= 0xFF;
        fs::write(&wal_path, &raw).unwrap();

        let replay = replay_journal(&wal_path).unwrap();
        assert_eq!(replay.frames, vec![f1, f2]);
        assert_eq!(replay.valid_bytes, (len1 + len2) as u64);
        assert!(replay.truncated_bytes > 0);
        assert_eq!(apply_frames("", &replay.frames).unwrap(), "Alpha Beta");

        let _ = fs::remove_dir_all(wal_path.parent().unwrap());
    }

    #[test]
    fn replay_missing_file_returns_empty_result() {
        let missing = std::env::temp_dir().join(format!("does_not_exist_{}.wal", Uuid::now_v7()));
        let replay = replay_journal(&missing).unwrap();
        assert!(replay.frames.is_empty());
        assert_eq!(replay.valid_bytes, 0);
        assert_eq!(replay.truncated_bytes, 0);
        assert!(!missing.exists());
    }
}
