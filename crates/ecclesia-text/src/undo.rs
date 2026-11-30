//! Persistent non-linear branching Undo DAG (`ecclesia-text`, `T5`).
//!
//! Editing after undoing never destroys redo history: it creates a sibling branch in the arena
//! tree, enabling Vim-style `u`, `<C-r>`, chronological `g-`/`g+`, and Zstd + BLAKE3 `.eundo`
//! disk persistence verified against file content hashes.

use std::io::Read as _;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Computes the canonical 32-byte BLAKE3 content hash bound into `.eundo` headers.
#[must_use]
pub fn content_hash(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// Magic header identifying an Ecclesia persistent undo file.
const EUNDO_MAGIC: &[u8; 4] = b"EUND";
/// Current `.eundo` binary format version.
const EUNDO_VERSION: u16 = 1;
/// Maximum decompressed `.eundo` payload size (`64 MiB`) to guard against decompression bombs.
const MAX_EUNDO_BYTES: u64 = 64 * 1024 * 1024;

/// Index into the [`UndoTree`] node arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct UndoNodeId(pub usize);

/// One atomic text replacement inside a transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    /// Byte range before the edit.
    pub range: Range<usize>,
    /// Inserted UTF-8 text.
    pub inserted: String,
    /// Deleted UTF-8 text (used to reconstruct the exact inverse edit).
    pub deleted: String,
}

/// Coalescing category for sequential typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditKind {
    /// Character insertion (eligible for 400ms coalescing).
    TypingInsert,
    /// Character deletion (eligible for 400ms coalescing).
    TypingDelete,
    /// Discrete command (paste, format, multi-cursor replace, etc. — never coalesced).
    Discrete,
}

/// A single node in the branching undo tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoNode {
    /// Node identifier.
    pub id: UndoNodeId,
    /// Parent node (`None` only for the root snapshot).
    pub parent: Option<UndoNodeId>,
    /// Child branches created from this state.
    pub children: Vec<UndoNodeId>,
    /// Index into `children` remembered for standard `<C-r>` redo.
    pub last_visited_child: usize,
    /// Monotonic chronological sequence number (`g-` / `g+`).
    pub seq: u64,
    /// Milliseconds since Unix epoch when recorded.
    pub timestamp_ms: u64,
    /// Optional human-readable label (e.g., `"Typing"`, `"Format Document"`).
    pub label: String,
    /// Coalescing category.
    pub kind: EditKind,
    /// Forward edits transitioning `parent -> self`.
    pub edits: Vec<TextEdit>,
}

/// Errors encountered while loading or verifying a `.eundo` persistent undo file.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum UndoPersistenceError {
    /// Header magic or format version does not match.
    #[error("invalid .eundo file header or unsupported version")]
    InvalidHeader,
    /// Stored BLAKE3 content hash does not match the current buffer on disk.
    #[error("undo history hash mismatch: file was modified externally")]
    ContentHashMismatch,
    /// Zstd compression failed.
    #[error("failed to compress undo history: {0}")]
    Compress(String),
    /// Zstd decompression failed.
    #[error("failed to decompress undo history: {0}")]
    Decompress(String),
    /// Deserialization failed.
    #[error("corrupt undo tree payload: {0}")]
    CorruptPayload(String),
}

/// Arena-allocated branching undo tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoTree {
    nodes: Vec<UndoNode>,
    current: UndoNodeId,
    next_seq: u64,
}

impl Default for UndoTree {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoTree {
    /// Creates a fresh [`UndoTree`] positioned at root node `0`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: vec![UndoNode {
                id: UndoNodeId(0),
                parent: None,
                children: Vec::new(),
                last_visited_child: 0,
                seq: 0,
                timestamp_ms: 0,
                label: "Initial".to_owned(),
                kind: EditKind::Discrete,
                edits: Vec::new(),
            }],
            current: UndoNodeId(0),
            next_seq: 1,
        }
    }

    /// Returns the currently active node ID.
    #[must_use]
    pub const fn current(&self) -> UndoNodeId {
        self.current
    }

    /// Total number of nodes (including the initial root).
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns all nodes in the arena for rendering a Visual UndoTree Explorer.
    #[must_use]
    pub fn nodes(&self) -> &[UndoNode] {
        &self.nodes
    }

    /// Records a new transaction from the current state (spawning a sibling branch if undone).
    pub fn record(
        &mut self,
        edits: Vec<TextEdit>,
        kind: EditKind,
        label: impl Into<String>,
        timestamp_ms: u64,
    ) -> UndoNodeId {
        // Coalesce contiguous single-edit typing bursts within 400ms on leaf nodes without children.
        if kind == EditKind::TypingInsert
            && edits.len() == 1
            && self.current.0 != 0
            && self.nodes[self.current.0].children.is_empty()
            && self.nodes[self.current.0].kind == EditKind::TypingInsert
            && {
                let prev_ts = self.nodes[self.current.0].timestamp_ms;
                timestamp_ms >= prev_ts && timestamp_ms - prev_ts <= 400
            }
            && let Some(prev) = self.nodes[self.current.0].edits.last_mut()
            && prev.deleted.is_empty()
            && edits[0].deleted.is_empty()
            && edits[0].range.start == prev.range.start + prev.inserted.len()
            && !edits[0].inserted.contains(char::is_whitespace)
        {
            prev.inserted.push_str(&edits[0].inserted);
            self.nodes[self.current.0].timestamp_ms = timestamp_ms;
            return self.current;
        }

        let id = UndoNodeId(self.nodes.len());
        let parent = self.current;
        let seq = self.next_seq;
        self.next_seq += 1;

        self.nodes.push(UndoNode {
            id,
            parent: Some(parent),
            children: Vec::new(),
            last_visited_child: 0,
            seq,
            timestamp_ms,
            label: label.into(),
            kind,
            edits,
        });

        let parent_node = &mut self.nodes[parent.0];
        parent_node.last_visited_child = parent_node.children.len();
        parent_node.children.push(id);
        self.current = id;
        id
    }

    /// Steps one node toward the root (`u`), returning the inverse edits to apply to the buffer.
    pub fn undo(&mut self) -> Option<Vec<TextEdit>> {
        let cur = &self.nodes[self.current.0];
        let parent = cur.parent?;
        let inverse = cur.edits.iter().rev().map(invert_edit).collect::<Vec<_>>();
        self.current = parent;
        Some(inverse)
    }

    /// Steps one node forward along the most recently visited child branch (`<C-r>`).
    pub fn redo(&mut self) -> Option<Vec<TextEdit>> {
        let cur = &self.nodes[self.current.0];
        let child_id = *cur.children.get(cur.last_visited_child)?;
        let forward = self.nodes[child_id.0].edits.clone();
        self.current = child_id;
        Some(forward)
    }

    /// Computes the exact edit sequence required to jump from `current` to any `target` node
    /// across branches (powering `g-`, `g+`, and Visual UndoTree click-to-restore).
    pub fn goto(&mut self, target: UndoNodeId) -> Option<Vec<TextEdit>> {
        if target.0 >= self.nodes.len() {
            return None;
        }
        if target == self.current {
            return Some(Vec::new());
        }
        let path_cur = self.path_from_root(self.current);
        let path_tgt = self.path_from_root(target);

        let common = path_cur
            .iter()
            .zip(path_tgt.iter())
            .take_while(|(a, b)| a == b)
            .count();

        let mut ops = Vec::new();
        // Walk up from current to LCA (applying inverse edits).
        for &node_id in path_cur[common..].iter().rev() {
            for edit in self.nodes[node_id.0].edits.iter().rev() {
                ops.push(invert_edit(edit));
            }
        }
        // Walk down from LCA to target (applying forward edits and updating last_visited_child).
        for window in path_tgt[common.saturating_sub(1)..].windows(2) {
            let parent_id = window[0];
            let child_id = window[1];
            if let Some(idx) = self.nodes[parent_id.0]
                .children
                .iter()
                .position(|&c| c == child_id)
            {
                self.nodes[parent_id.0].last_visited_child = idx;
            }
            ops.extend(self.nodes[child_id.0].edits.iter().cloned());
        }

        self.current = target;
        Some(ops)
    }

    /// Steps chronologically backward across all branches (`g-`).
    pub fn earlier_chronological(&mut self) -> Option<Vec<TextEdit>> {
        let cur_seq = self.nodes[self.current.0].seq;
        let target = self
            .nodes
            .iter()
            .filter(|n| n.seq < cur_seq)
            .max_by_key(|n| n.seq)?
            .id;
        self.goto(target)
    }

    /// Steps chronologically forward across all branches (`g+`).
    pub fn later_chronological(&mut self) -> Option<Vec<TextEdit>> {
        let cur_seq = self.nodes[self.current.0].seq;
        let target = self
            .nodes
            .iter()
            .filter(|n| n.seq > cur_seq)
            .min_by_key(|n| n.seq)?
            .id;
        self.goto(target)
    }

    /// Serializes this undo tree into a Zstd-compressed `.eundo` payload bound to `content_hash`.
    pub fn to_eundo_bytes(&self, content_hash: [u8; 32]) -> Result<Vec<u8>, UndoPersistenceError> {
        let json = serde_json::to_vec(self)
            .map_err(|e| UndoPersistenceError::CorruptPayload(e.to_string()))?;
        let compressed = zstd::bulk::compress(&json, 3)
            .map_err(|e| UndoPersistenceError::Compress(e.to_string()))?;
        let mut out = Vec::with_capacity(4 + 2 + 32 + compressed.len());
        out.extend_from_slice(EUNDO_MAGIC);
        out.extend_from_slice(&EUNDO_VERSION.to_le_bytes());
        out.extend_from_slice(&content_hash);
        out.extend_from_slice(&compressed);
        Ok(out)
    }

    /// Loads and verifies a `.eundo` payload against `expected_content_hash`.
    pub fn from_eundo_bytes(
        bytes: &[u8],
        expected_content_hash: [u8; 32],
    ) -> Result<Self, UndoPersistenceError> {
        if bytes.len() < 38 || &bytes[0..4] != EUNDO_MAGIC {
            return Err(UndoPersistenceError::InvalidHeader);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != EUNDO_VERSION {
            return Err(UndoPersistenceError::InvalidHeader);
        }
        if bytes[6..38] != expected_content_hash {
            return Err(UndoPersistenceError::ContentHashMismatch);
        }
        let decoder = zstd::stream::read::Decoder::new(&bytes[38..])
            .map_err(|e| UndoPersistenceError::Decompress(e.to_string()))?;
        let mut decompressed = Vec::new();
        decoder
            .take(MAX_EUNDO_BYTES + 1)
            .read_to_end(&mut decompressed)
            .map_err(|e| UndoPersistenceError::Decompress(e.to_string()))?;
        if decompressed.len() as u64 > MAX_EUNDO_BYTES {
            return Err(UndoPersistenceError::Decompress(format!(
                "decompressed undo history exceeds {MAX_EUNDO_BYTES} byte limit"
            )));
        }
        let tree: Self = serde_json::from_slice(&decompressed)
            .map_err(|e| UndoPersistenceError::CorruptPayload(e.to_string()))?;
        tree.validate()?;
        Ok(tree)
    }

    fn validate(&self) -> Result<(), UndoPersistenceError> {
        let len = self.nodes.len();
        if len == 0 {
            return Err(UndoPersistenceError::CorruptPayload(
                "undo tree has no nodes".to_owned(),
            ));
        }
        if self.current.0 >= len {
            return Err(UndoPersistenceError::CorruptPayload(format!(
                "current node {} out of bounds (len {len})",
                self.current.0
            )));
        }
        if self.nodes[0].parent.is_some() {
            return Err(UndoPersistenceError::CorruptPayload(
                "root node must not have a parent".to_owned(),
            ));
        }
        for (idx, node) in self.nodes.iter().enumerate() {
            if node.id.0 != idx {
                return Err(UndoPersistenceError::CorruptPayload(format!(
                    "node at index {idx} has mismatched id {}",
                    node.id.0
                )));
            }
            if idx > 0 && node.parent.is_none() {
                return Err(UndoPersistenceError::CorruptPayload(format!(
                    "non-root node {idx} is missing a parent"
                )));
            }
            if let Some(parent) = node.parent
                && parent.0 >= len
            {
                return Err(UndoPersistenceError::CorruptPayload(format!(
                    "node {idx} parent {} out of bounds (len {len})",
                    parent.0
                )));
            }
            for &child in &node.children {
                if child.0 >= len {
                    return Err(UndoPersistenceError::CorruptPayload(format!(
                        "node {idx} child {} out of bounds (len {len})",
                        child.0
                    )));
                }
            }
        }
        // Verify every node reaches root 0 along parent pointers without cycles.
        let mut state = vec![0_u8; len]; // 0 = unvisited, 1 = active walk, 2 = verified
        state[0] = 2;
        let mut trail = Vec::new();
        for start in 1..len {
            if state[start] == 2 {
                continue;
            }
            trail.clear();
            let mut cur = start;
            while state[cur] == 0 {
                state[cur] = 1;
                trail.push(cur);
                let Some(parent) = self.nodes[cur].parent else {
                    return Err(UndoPersistenceError::CorruptPayload(format!(
                        "non-root node {cur} disconnected from root"
                    )));
                };
                cur = parent.0;
            }
            if state[cur] == 1 {
                return Err(UndoPersistenceError::CorruptPayload(format!(
                    "cycle detected in undo tree involving node {cur}"
                )));
            }
            for &visited in &trail {
                state[visited] = 2;
            }
        }
        Ok(())
    }

    fn path_from_root(&self, mut id: UndoNodeId) -> Vec<UndoNodeId> {
        let mut path = vec![id];
        while let Some(parent) = self.nodes[id.0].parent {
            path.push(parent);
            id = parent;
        }
        path.reverse();
        path
    }
}

fn invert_edit(edit: &TextEdit) -> TextEdit {
    TextEdit {
        range: edit.range.start..(edit.range.start + edit.inserted.len()),
        inserted: edit.deleted.clone(),
        deleted: edit.inserted.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rope::Rope;

    fn apply_edits(rope: &mut Rope, edits: &[TextEdit]) {
        for edit in edits {
            rope.replace(edit.range.clone(), &edit.inserted);
        }
    }

    #[test]
    fn branching_undo_preserves_all_branches_and_round_trips_eundo() {
        let mut rope = Rope::from_text("hello");
        let mut tree = UndoTree::new();

        // Branch A: "hello" -> "hello world"
        let edit_a = TextEdit {
            range: 5..5,
            inserted: " world".into(),
            deleted: String::new(),
        };
        apply_edits(&mut rope, std::slice::from_ref(&edit_a));
        let branch_a = tree.record(vec![edit_a], EditKind::Discrete, "Insert world", 1000);
        assert_eq!(rope.to_string_owned(), "hello world");

        // Undo back to "hello"
        let inv = tree.undo().expect("undo A");
        apply_edits(&mut rope, &inv);
        assert_eq!(rope.to_string_owned(), "hello");

        // Branch B: "hello" -> "hello ecclesia"
        let edit_b = TextEdit {
            range: 5..5,
            inserted: " ecclesia".into(),
            deleted: String::new(),
        };
        apply_edits(&mut rope, std::slice::from_ref(&edit_b));
        let _branch_b = tree.record(vec![edit_b], EditKind::Discrete, "Insert ecclesia", 2000);
        assert_eq!(rope.to_string_owned(), "hello ecclesia");

        // Jump straight across branches back to Branch A!
        let jump_ops = tree.goto(branch_a).expect("jump to branch A");
        apply_edits(&mut rope, &jump_ops);
        assert_eq!(rope.to_string_owned(), "hello world");

        // Verify .eundo persistence + BLAKE3 hash guard
        let hash = *blake3::hash(rope.to_string_owned().as_bytes()).as_bytes();
        let saved = tree.to_eundo_bytes(hash).expect("serialize eundo");
        let restored = UndoTree::from_eundo_bytes(&saved, hash).expect("load eundo");
        assert_eq!(restored, tree);

        let wrong_hash = *blake3::hash(b"tampered").as_bytes();
        assert_eq!(
            UndoTree::from_eundo_bytes(&saved, wrong_hash),
            Err(UndoPersistenceError::ContentHashMismatch)
        );
    }

    #[test]
    fn goto_out_of_bounds_returns_none_and_backward_timestamp_does_not_coalesce() {
        let mut tree = UndoTree::new();
        assert_eq!(tree.goto(UndoNodeId(99)), None);
        assert_eq!(tree.goto(UndoNodeId(0)), Some(Vec::new()));

        let n1 = tree.record(
            vec![TextEdit {
                range: 0..0,
                inserted: "a".into(),
                deleted: String::new(),
            }],
            EditKind::TypingInsert,
            "Typing",
            1000,
        );
        // Timestamp moving backwards must NOT coalesce with previous edit.
        let n2 = tree.record(
            vec![TextEdit {
                range: 1..1,
                inserted: "b".into(),
                deleted: String::new(),
            }],
            EditKind::TypingInsert,
            "Typing",
            500,
        );
        assert_ne!(n1, n2);
        assert_eq!(tree.node_count(), 3);
    }

    #[test]
    fn from_eundo_bytes_rejects_corrupt_and_cyclic_trees() {
        let hash = content_hash(b"doc");
        let pack = |json: &[u8]| -> Vec<u8> {
            let compressed = zstd::bulk::compress(json, 3).expect("compress");
            let mut out = Vec::new();
            out.extend_from_slice(EUNDO_MAGIC);
            out.extend_from_slice(&EUNDO_VERSION.to_le_bytes());
            out.extend_from_slice(&hash);
            out.extend_from_slice(&compressed);
            out
        };

        // Empty nodes array
        let empty = pack(br#"{"nodes":[],"current":0,"next_seq":1}"#);
        assert!(matches!(
            UndoTree::from_eundo_bytes(&empty, hash),
            Err(UndoPersistenceError::CorruptPayload(_))
        ));

        // Cycle between node 1 and node 2
        let cyclic = pack(
            br#"{"nodes":[
                {"id":0,"parent":null,"children":[1],"last_visited_child":0,"seq":0,"timestamp_ms":0,"label":"Root","kind":"Discrete","edits":[]},
                {"id":1,"parent":2,"children":[2],"last_visited_child":0,"seq":1,"timestamp_ms":1,"label":"A","kind":"Discrete","edits":[]},
                {"id":2,"parent":1,"children":[1],"last_visited_child":0,"seq":2,"timestamp_ms":2,"label":"B","kind":"Discrete","edits":[]}
            ],"current":1,"next_seq":3}"#,
        );
        assert!(matches!(
            UndoTree::from_eundo_bytes(&cyclic, hash),
            Err(UndoPersistenceError::CorruptPayload(_))
        ));
    }
}
