//! **Ecclesia Notes** — Indestructible Persistent Buffer Notes, Crash-Safe Delta Journals,
//! Authenticated At-Rest Encryption, Dirty Disk Overlays, and Local History Timeline.
//!
//! # Architecture
//!
//! - [`crypto`]: Versioned `ECLN` AES-256-GCM authenticated encryption envelopes with Argon2id KDF,
//!   AAD binding (`Magic || FormatVer || NoteId`), and automatic [`zeroize`] key hygiene.
//! - [`journal`]: Crash-safe append-only binary delta WAL (`journals/<uuidv7>.wal`) with CRC32C
//!   frame checksums and automatic torn-tail truncation on replay.
//! - [`store`]: SQLite 3 (`WAL`, `NORMAL`, `foreign_keys = ON`) + FTS5 full-text search +
//!   content-addressed Zstd blobs (`blobs/<prefix>/<blake3>.zst`), soft-delete Trash, named
//!   snapshots, dirty disk overlay conflict detection, and Git-independent Local History Timeline.

pub mod crypto;
pub mod journal;
pub mod store;

pub use crate::crypto::{
    CryptoError, ENVELOPE_FORMAT_VERSION, ENVELOPE_HEADER_LEN, ENVELOPE_MAGIC, EnvelopeHeader,
    GCM_TAG_LEN, KEY_LEN, KdfMode, MIN_ENVELOPE_LEN, NONCE_LEN, NoteKey, SALT_LEN, decrypt_note,
    decrypt_note_with_passphrase, derive_kek_argon2id, derive_kek_argon2id_with_params,
    encrypt_note, encrypt_note_with_passphrase, inspect_envelope_header, is_encrypted_envelope,
};
pub use crate::journal::{
    JOURNAL_HEADER_LEN, JOURNAL_MAGIC, JOURNAL_TRAILER_LEN, JournalError, JournalFrame,
    JournalPayload, MAX_JOURNAL_PAYLOAD_LEN, MIN_JOURNAL_FRAME_LEN, ReplayResult, append_frame,
    apply_frames, encode_frame, replay_journal,
};
pub use crate::store::{
    BufferKind, BufferRecord, CursorState, DiskOverlayConflict, FileHistoryEntry, LineEnding,
    NewNoteParams, NoteScope, NoteSearchHit, NotesError, NotesStore, SnapshotRecord,
};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use uuid::Uuid;

    use super::*;

    fn temp_store_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_notes_integration_{}_{}",
            label,
            Uuid::now_v7()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn zero_nag_restart_persistence_and_safe_canonical_filenames() {
        let root = temp_store_dir("restart_persistence");

        let note_id;
        let overlay_id;
        let expected_cursor = CursorState {
            line: 14,
            column: 7,
            scroll_top: 5,
            selection_anchor: Some((14, 2)),
        };

        {
            let mut store = NotesStore::open_in_dir(&root).unwrap();
            let mut params = NewNoteParams::global(
                "../../evil/../../title:with*weird?chars",
                "Unsaved scratchpad that must survive restart without nagging.",
            );
            params.pinned = true;
            params.starred = true;
            params.color_badge = Some("amber".to_owned());
            params.language_id = "markdown".to_owned();
            params.cursor_state = Some(expected_cursor.clone());

            let note = store.create_note(params, None).unwrap();
            note_id = note.id;
            store.add_tag(note_id, "restart").unwrap();
            store
                .update_note_content(
                    note_id,
                    "Updated scratchpad right before instant exit.",
                    Some(&expected_cursor),
                    None,
                )
                .unwrap();

            let overlay = store
                .save_dirty_disk_overlay(
                    NoteScope::Workspace("ecclesia-main".to_owned()),
                    "/repo/src/main.rs",
                    b"fn main() {}\n",
                    "fn main() { println!(\"unsaved\"); }\n",
                    "rust",
                    Some(&expected_cursor),
                )
                .unwrap();
            overlay_id = overlay.id;
        }

        // Reopen from disk — simulates fresh launch after closing without save prompts.
        let store = NotesStore::open_in_dir(&root).unwrap();
        let active = store.list_active_buffers().unwrap();
        assert_eq!(active.len(), 2);

        let restored_note = store.get_note(note_id).unwrap();
        assert!(restored_note.pinned);
        assert!(restored_note.starred);
        assert_eq!(restored_note.color_badge.as_deref(), Some("amber"));
        assert_eq!(restored_note.cursor_state.as_ref(), Some(&expected_cursor));
        assert_eq!(
            store.load_note_content(note_id, None).unwrap(),
            "Updated scratchpad right before instant exit."
        );
        assert_eq!(
            store.list_tags_for_buffer(note_id).unwrap(),
            vec!["restart"]
        );

        // WAL frames must replay cleanly across restart.
        let wal = store.replay_note_journal(note_id).unwrap();
        assert_eq!(wal.frames.len(), 2);
        assert_eq!(wal.truncated_bytes, 0);
        assert_eq!(
            apply_frames("", &wal.frames).unwrap(),
            "Updated scratchpad right before instant exit."
        );

        let restored_overlay = store.get_note(overlay_id).unwrap();
        assert_eq!(restored_overlay.kind, BufferKind::DiskOverlay);
        assert_eq!(
            store.load_note_content(overlay_id, None).unwrap(),
            "fn main() { println!(\"unsaved\"); }\n"
        );

        // Verify security invariant: journals/ only contains canonical `<uuidv7>.wal`.
        let journal_entries: Vec<String> = fs::read_dir(root.join("journals"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(journal_entries.len(), 2);
        for name in journal_entries {
            let stem = name.strip_suffix(".wal").expect("journal must end in .wal");
            assert!(
                Uuid::parse_str(stem).is_ok(),
                "non-UUID journal file: {name}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fts5_search_ranking_updates_and_trash_filtering() {
        let mut store = NotesStore::open_in_memory().unwrap();
        let n1 = store
            .create_note(
                NewNoteParams::global(
                    "SQLite Architecture",
                    "SQLite FTS5 powers instant full-text search across notes.",
                ),
                None,
            )
            .unwrap();
        let n2 = store
            .create_note(
                NewNoteParams::global("Grocery List", "Apples, coffee beans, and sourdough bread."),
                None,
            )
            .unwrap();

        let hits = store.search_notes_fts("SQLite AND search").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].buffer_id, n1.id);
        assert!(hits[0].snippet.contains("[SQLite]") || hits[0].snippet.contains("[search]"));

        // Prefix query works out of the box.
        let prefix_hits = store.search_notes_fts("sourdou*").unwrap();
        assert_eq!(prefix_hits.len(), 1);
        assert_eq!(prefix_hits[0].buffer_id, n2.id);

        // Updating content refreshes FTS5 index immediately.
        store
            .update_note_content(n2.id, "Espresso beans and oat milk.", None, None)
            .unwrap();
        assert!(store.search_notes_fts("sourdough").unwrap().is_empty());
        assert_eq!(store.search_notes_fts("Espresso").unwrap().len(), 1);

        // Empty query safely returns no hits.
        assert!(store.search_notes_fts("   ").unwrap().is_empty());
    }

    #[test]
    fn trash_soft_delete_restore_and_purge() {
        let root = temp_store_dir("trash_lifecycle");
        let mut store = NotesStore::open_in_dir(&root).unwrap();

        let note = store
            .create_note(
                NewNoteParams::global("Meeting Notes", "Quarterly roadmap discussion"),
                None,
            )
            .unwrap();
        let wal_path = store.journal_path_for(note.id).unwrap();
        assert!(wal_path.exists());

        store.soft_delete_to_trash(note.id).unwrap();
        assert!(store.list_active_buffers().unwrap().is_empty());
        assert!(store.search_notes_fts("roadmap").unwrap().is_empty());
        assert_eq!(store.list_trash().unwrap().len(), 1);

        // Restoring from Trash brings back both active listing and FTS5 discoverability.
        let restored = store.restore_from_trash(note.id).unwrap();
        assert!(restored.deleted_at_ms.is_none());
        assert_eq!(store.list_active_buffers().unwrap().len(), 1);
        assert_eq!(store.search_notes_fts("roadmap").unwrap().len(), 1);

        // Soft-delete again and permanently purge.
        store.soft_delete_to_trash(note.id).unwrap();
        let purged = store.purge_trash(None).unwrap();
        assert_eq!(purged, 1);
        assert!(store.list_trash().unwrap().is_empty());
        assert!(matches!(
            store.get_note(note.id),
            Err(NotesError::NotFound(_))
        ));
        assert!(!wal_path.exists(), "purging trash should remove WAL file");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dirty_disk_overlay_clean_restore_vs_external_modification() {
        let mut store = NotesStore::open_in_memory().unwrap();
        let original_disk = b"const VERSION: u32 = 1;\n";
        let dirty_edit = "const VERSION: u32 = 2; // unsaved local edit\n";

        let overlay = store
            .save_dirty_disk_overlay(
                NoteScope::Workspace("ws-1".to_owned()),
                "src/version.rs",
                original_disk,
                dirty_edit,
                "rust",
                None,
            )
            .unwrap();

        // Lookup by path finds the active overlay.
        assert_eq!(
            store
                .find_disk_overlay_by_path("src/version.rs")
                .unwrap()
                .map(|r| r.id),
            Some(overlay.id)
        );

        // Case 1: File on disk is unchanged -> CleanRestore.
        let clean = store
            .check_disk_overlay_conflict(overlay.id, original_disk)
            .unwrap();
        assert_eq!(
            clean,
            DiskOverlayConflict::CleanRestore {
                overlay_blob_hash: overlay.head_blob_hash.clone(),
            }
        );

        // Case 2: Another tool (e.g. git pull) modified the file on disk -> ExternalModification.
        let external_disk = b"const VERSION: u32 = 99; // external change\n";
        let conflict = store
            .check_disk_overlay_conflict(overlay.id, external_disk)
            .unwrap();
        match conflict {
            DiskOverlayConflict::ExternalModification {
                base_blake3,
                current_disk_blake3,
                overlay_blob_hash,
            } => {
                assert_eq!(
                    base_blake3,
                    blake3::hash(original_disk).to_hex().to_string()
                );
                assert_eq!(
                    current_disk_blake3,
                    blake3::hash(external_disk).to_hex().to_string()
                );
                assert_eq!(overlay_blob_hash, overlay.head_blob_hash);
                assert_eq!(
                    String::from_utf8(store.load_blob(&overlay_blob_hash).unwrap()).unwrap(),
                    dirty_edit
                );
            }
            other => panic!("expected ExternalModification, got {other:?}"),
        }
    }

    #[test]
    fn local_history_timeline_independent_of_git() {
        let root = temp_store_dir("local_history");
        let mut store = NotesStore::open_in_dir(&root).unwrap();
        let path = "/workspace/notes/chapter1.md";

        let r1 = store
            .record_local_file_history(path, b"Chapter 1: First draft", "autosave")
            .unwrap();
        let r2 = store
            .record_local_file_history(path, b"Chapter 1: Second draft with edits", "save")
            .unwrap();
        let r3 = store
            .record_local_file_history(path, b"Chapter 1: First draft", "manual")
            .unwrap();

        // Identical content deduplicates to the exact same BLAKE3 blob hash!
        assert_eq!(r1.blob_hash, r3.blob_hash);
        assert_ne!(r1.blob_hash, r2.blob_hash);

        let timeline = store.list_local_file_history(path).unwrap();
        assert_eq!(timeline.len(), 3);
        assert_eq!(timeline[0].id, r3.id);
        assert_eq!(timeline[1].id, r2.id);
        assert_eq!(timeline[2].id, r1.id);

        assert_eq!(
            store.load_blob(&r2.blob_hash).unwrap(),
            b"Chapter 1: Second draft with edits"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn encrypted_note_isolation_from_fts5_wal_and_raw_blobs() {
        let root = temp_store_dir("encrypted_isolation");
        let mut store = NotesStore::open_in_dir(&root).unwrap();

        let dek = NoteKey::generate().unwrap();
        let wrong_dek = NoteKey::generate().unwrap();
        let secret_phrase = "zephyr_classified_recovery_seed_7749";

        let note = store
            .create_note(
                NewNoteParams::global("Private Vault", format!("Secret: {secret_phrase}")),
                Some(&dek),
            )
            .unwrap();
        assert!(note.is_encrypted);

        // 1. Plaintext must NOT be searchable in FTS5!
        assert!(
            store.search_notes_fts(secret_phrase).unwrap().is_empty(),
            "encrypted note plaintext leaked into FTS5!"
        );

        // 2. No plaintext WAL file may be written for an encrypted note.
        let wal_path = store.journal_path_for(note.id).unwrap();
        assert!(
            !wal_path.exists(),
            "encrypted note must not write plaintext to WAL"
        );

        // 3. Raw blob on disk must be an authenticated `ECLN` envelope with no plaintext leakage.
        let raw_blob = store.load_blob(&note.head_blob_hash).unwrap();
        assert!(is_encrypted_envelope(&raw_blob));
        assert!(
            !raw_blob
                .windows(secret_phrase.len())
                .any(|w| w == secret_phrase.as_bytes()),
            "raw blob contained plaintext bytes!"
        );

        // 4. Correct key decrypts cleanly; missing or wrong key fails loudly.
        assert_eq!(
            store.load_note_content(note.id, Some(&dek)).unwrap(),
            format!("Secret: {secret_phrase}")
        );
        assert!(matches!(
            store.load_note_content(note.id, None),
            Err(NotesError::EncryptionKeyRequired(_))
        ));
        assert!(matches!(
            store.load_note_content(note.id, Some(&wrong_dek)),
            Err(NotesError::Crypto(CryptoError::AuthenticationFailed))
        ));

        // 5. Updating & snapshot-restoring an encrypted note preserves encryption and FTS5 isolation.
        let snap = store.create_snapshot(note.id, Some("initial")).unwrap();
        let updated_secret = "obsidian_second_secret_8831";
        store
            .update_note_content(note.id, updated_secret, None, Some(&dek))
            .unwrap();
        assert!(store.search_notes_fts(updated_secret).unwrap().is_empty());
        assert!(!wal_path.exists());
        assert_eq!(
            store.load_note_content(note.id, Some(&dek)).unwrap(),
            updated_secret
        );

        store
            .restore_snapshot(note.id, snap.id, Some(&dek))
            .unwrap();
        assert!(store.search_notes_fts(secret_phrase).unwrap().is_empty());
        assert_eq!(
            store.load_note_content(note.id, Some(&dek)).unwrap(),
            format!("Secret: {secret_phrase}")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
