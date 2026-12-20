//! Native leader preset data engines for Ecclesia Editor.
//!
//! Provides pure-Rust, UI-independent engines backing modal workflows:
//! - [`WhichKeyTree`]: Complete `<leader>` prefix hierarchy for the key-hint HUD.
//! - [`FlashEngine`]: Home-row-first, prefix-free, next-character conflict-free jump labels across splits.
//! - [`DirBufferDiffEngine`]: Editable directory buffer diffing into atomic [`FsOp`]s.
//! - [`PinnedFileSlots`]: Per-project pinned file slots `1..=9`.
//! - [`TodoScanner`]: Structured comment annotation extractor.
//! - [`ToggleRegistry`]: Complete `<leader>u*` UI toggle state registry.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use ecclesia_text::Rope;
use serde::{Deserialize, Serialize};
use thiserror::Error;

// ============================================================================
// 1. WhichKeyTree (Leader Key Hierarchy)
// ============================================================================

/// Kind of node registered inside a [`WhichKeyTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WhichKeyKind {
    /// Prefix group containing child keybindings (rendered with `+` prefix).
    Group,
    /// Leaf command binding.
    Action,
}

/// Summary entry returned by [`WhichKeyTree::lookup`] for rendering a prefix HUD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhichKeyEntry {
    /// Key token at this level (e.g. `"f"`, `"gh"`, `"<tab>"`).
    pub key: String,
    /// Human-readable description (e.g. `"+file/find"`, `"Find Files"`).
    pub label: String,
    /// Whether selecting this entry descends into a child group or executes an action.
    pub kind: WhichKeyKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
struct WhichKeyNode {
    label: String,
    kind: Option<WhichKeyKind>,
    children: BTreeMap<String, WhichKeyNode>,
}

/// Prefix tree storing `<leader>` groups and bindings for live key-hint HUD lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhichKeyTree {
    root: WhichKeyNode,
}

impl Default for WhichKeyTree {
    fn default() -> Self {
        Self::default_tree()
    }
}

impl WhichKeyTree {
    /// Creates an empty [`WhichKeyTree`] with no bindings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            root: WhichKeyNode {
                label: "<leader>".to_owned(),
                kind: Some(WhichKeyKind::Group),
                children: BTreeMap::new(),
            },
        }
    }

    /// Creates a [`WhichKeyTree`] pre-populated with all default root leader groups
    /// (`b`, `c`, `d`, `f`, `g`, `gh`, `q`, `s`, `t`, `u`, `w`, `x`, `<tab>`) and core bindings.
    #[must_use]
    pub fn default_tree() -> Self {
        let mut tree = Self::new();

        // Top-level direct shortcuts
        tree.register(&["<space>"], "Find Files (Root Dir)", WhichKeyKind::Action);
        tree.register(&[","], "Switch Buffer", WhichKeyKind::Action);
        tree.register(&["/"], "Grep (Root Dir)", WhichKeyKind::Action);
        tree.register(&["e"], "Explorer (Root Dir)", WhichKeyKind::Action);

        // <leader>b (+buffer)
        tree.register(&["b"], "+buffer", WhichKeyKind::Group);
        tree.register(&["b", "b"], "Switch to Other Buffer", WhichKeyKind::Action);
        tree.register(&["b", "d"], "Delete Buffer", WhichKeyKind::Action);
        tree.register(&["b", "o"], "Delete Other Buffers", WhichKeyKind::Action);
        tree.register(&["b", "p"], "Toggle Pin", WhichKeyKind::Action);

        // <leader>c (+code)
        tree.register(&["c"], "+code", WhichKeyKind::Group);
        tree.register(&["c", "a"], "Code Action", WhichKeyKind::Action);
        tree.register(&["c", "f"], "Format", WhichKeyKind::Action);
        tree.register(&["c", "r"], "Rename", WhichKeyKind::Action);
        tree.register(&["c", "s"], "Document Symbols", WhichKeyKind::Action);

        // <leader>d (+debug)
        tree.register(&["d"], "+debug", WhichKeyKind::Group);
        tree.register(&["d", "b"], "Toggle Breakpoint", WhichKeyKind::Action);
        tree.register(&["d", "c"], "Continue", WhichKeyKind::Action);
        tree.register(&["d", "i"], "Step Into", WhichKeyKind::Action);
        tree.register(&["d", "o"], "Step Out", WhichKeyKind::Action);

        // <leader>f (+file/find)
        tree.register(&["f"], "+file/find", WhichKeyKind::Group);
        tree.register(&["f", "b"], "Buffers", WhichKeyKind::Action);
        tree.register(&["f", "e"], "Explorer (Root Dir)", WhichKeyKind::Action);
        tree.register(&["f", "f"], "Find Files (Root Dir)", WhichKeyKind::Action);
        tree.register(&["f", "n"], "New File", WhichKeyKind::Action);
        tree.register(&["f", "r"], "Recent Files", WhichKeyKind::Action);

        // <leader>g (+git) & <leader>gh (+hunks)
        tree.register(&["g"], "+git", WhichKeyKind::Group);
        tree.register(&["g", "b"], "Git Blame Line", WhichKeyKind::Action);
        tree.register(&["g", "g"], "Git Console (Root Dir)", WhichKeyKind::Action);
        tree.register(&["g", "s"], "Git Status", WhichKeyKind::Action);
        tree.register(&["g", "h"], "+hunks", WhichKeyKind::Group);
        tree.register(&["g", "h", "p"], "Preview Hunk", WhichKeyKind::Action);
        tree.register(&["g", "h", "r"], "Reset Hunk", WhichKeyKind::Action);
        tree.register(&["g", "h", "s"], "Stage Hunk", WhichKeyKind::Action);

        // <leader>q (+quit/session)
        tree.register(&["q"], "+quit/session", WhichKeyKind::Group);
        tree.register(
            &["q", "d"],
            "Don't Save Current Session",
            WhichKeyKind::Action,
        );
        tree.register(&["q", "l"], "Restore Last Session", WhichKeyKind::Action);
        tree.register(&["q", "q"], "Quit All", WhichKeyKind::Action);
        tree.register(&["q", "s"], "Restore Session", WhichKeyKind::Action);

        // <leader>s (+search)
        tree.register(&["s"], "+search", WhichKeyKind::Group);
        tree.register(&["s", "g"], "Grep (Root Dir)", WhichKeyKind::Action);
        tree.register(&["s", "h"], "Help Pages", WhichKeyKind::Action);
        tree.register(&["s", "k"], "Key Maps", WhichKeyKind::Action);
        tree.register(&["s", "s"], "Goto Symbol", WhichKeyKind::Action);
        tree.register(&["s", "t"], "Todo Comments", WhichKeyKind::Action);
        tree.register(&["s", "w"], "Word (Root Dir)", WhichKeyKind::Action);

        // <leader>t (+test)
        tree.register(&["t"], "+test", WhichKeyKind::Group);
        tree.register(&["t", "r"], "Run Nearest", WhichKeyKind::Action);
        tree.register(&["t", "s"], "Toggle Summary", WhichKeyKind::Action);
        tree.register(&["t", "t"], "Run File", WhichKeyKind::Action);

        // <leader>u (+ui)
        tree.register(&["u"], "+ui", WhichKeyKind::Group);
        for toggle in UiToggle::ALL {
            let key_str = toggle.leader_key().to_string();
            tree.register(&["u", &key_str], toggle.label(), WhichKeyKind::Action);
        }

        // <leader>w (+windows)
        tree.register(&["w"], "+windows", WhichKeyKind::Group);
        tree.register(&["w", "d"], "Delete Window", WhichKeyKind::Action);
        tree.register(&["w", "s"], "Split Window Below", WhichKeyKind::Action);
        tree.register(&["w", "v"], "Split Window Right", WhichKeyKind::Action);
        tree.register(&["w", "w"], "Switch Window", WhichKeyKind::Action);

        // <leader>x (+diagnostics/quickfix)
        tree.register(&["x"], "+diagnostics/quickfix", WhichKeyKind::Group);
        tree.register(&["x", "q"], "Quickfix List", WhichKeyKind::Action);
        tree.register(&["x", "t"], "Todo Annotations", WhichKeyKind::Action);
        tree.register(&["x", "x"], "Workspace Diagnostics", WhichKeyKind::Action);
        tree.register(&["x", "X"], "Buffer Diagnostics", WhichKeyKind::Action);

        // <leader><tab> (+tabs)
        tree.register(&["<tab>"], "+tabs", WhichKeyKind::Group);
        tree.register(&["<tab>", "<tab>"], "New Tab", WhichKeyKind::Action);
        tree.register(&["<tab>", "d"], "Close Tab", WhichKeyKind::Action);
        tree.register(&["<tab>", "f"], "First Tab", WhichKeyKind::Action);
        tree.register(&["<tab>", "l"], "Last Tab", WhichKeyKind::Action);
        tree.register(&["<tab>", "["], "Previous Tab", WhichKeyKind::Action);
        tree.register(&["<tab>", "]"], "Next Tab", WhichKeyKind::Action);

        tree
    }

    /// Registers a key sequence (`prefix_keys`) with `label` and [`WhichKeyKind`].
    pub fn register(&mut self, prefix_keys: &[&str], label: impl Into<String>, kind: WhichKeyKind) {
        let mut node = &mut self.root;
        for &segment in prefix_keys {
            node = node.children.entry(segment.to_owned()).or_default();
        }
        node.label = label.into();
        node.kind = Some(kind);
    }

    /// Looks up all direct child entries under `prefix` for rendering the leader key-hint popup HUD.
    ///
    /// Pass `&[]` to inspect the root `<leader>` groups.
    #[must_use]
    pub fn lookup(&self, prefix: &[&str]) -> Option<Vec<WhichKeyEntry>> {
        let mut node = &self.root;
        for &segment in prefix {
            node = node.children.get(segment)?;
        }
        if node.children.is_empty() {
            return None;
        }
        Some(
            node.children
                .iter()
                .map(|(k, child)| WhichKeyEntry {
                    key: k.clone(),
                    label: child.label.clone(),
                    kind: child.kind.unwrap_or(if child.children.is_empty() {
                        WhichKeyKind::Action
                    } else {
                        WhichKeyKind::Group
                    }),
                })
                .collect(),
        )
    }

    /// Looks up child entries from a compact prefix string (e.g. `"g"`, `"gh"`, `"<tab>"`).
    #[must_use]
    pub fn lookup_str(&self, prefix: &str) -> Option<Vec<WhichKeyEntry>> {
        let tokens = tokenize_key_prefix(prefix);
        let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
        self.lookup(&refs)
    }

    /// Returns the registered label for an exact key sequence, if present.
    #[must_use]
    pub fn label_for(&self, prefix: &[&str]) -> Option<&str> {
        let mut node = &self.root;
        for &segment in prefix {
            node = node.children.get(segment)?;
        }
        (!node.label.is_empty()).then_some(node.label.as_str())
    }

    /// Returns `true` if `prefix` is a non-leaf group with further keys pending.
    #[must_use]
    pub fn is_prefix_group(&self, prefix: &str) -> bool {
        self.lookup_str(prefix).is_some()
    }
}

fn tokenize_key_prefix(prefix: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut rest = prefix;
    while !rest.is_empty() {
        if rest.starts_with('<')
            && let Some(close) = rest.find('>')
        {
            tokens.push(rest[..=close].to_owned());
            rest = &rest[close + 1..];
            continue;
        }
        if let Some(ch) = rest.chars().next() {
            tokens.push(ch.to_string());
            rest = &rest[ch.len_utf8()..];
        }
    }
    tokens
}

// ============================================================================
// 2. FlashEngine (Conflict-Free Jump Labels)
// ============================================================================

/// Home-row-first label alphabet for conflict-free viewport jumps.
const DEFAULT_FLASH_ALPHABET: &str = "asdfghjklqwertyuiopzxcvbnm";

/// Case matching mode for [`FlashEngine::compute_flash_targets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FlashCaseMode {
    /// Case-insensitive unless the query contains an uppercase letter.
    #[default]
    SmartCase,
    /// Exact case match.
    CaseSensitive,
    /// Always ignore case.
    IgnoreCase,
}

/// Visible text slice from a single editor split passed to [`FlashEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashSplit {
    /// Identifier of the visible split pane.
    pub split_id: usize,
    /// Visible UTF-8 text inside this split.
    pub text: String,
}

/// A labeled jump target computed by [`FlashEngine::compute_flash_targets`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashTarget {
    /// Split pane containing the match.
    pub split_id: usize,
    /// Starting UTF-8 byte offset of the match within `split.text`.
    pub byte_offset: usize,
    /// Byte length of the matched substring within `split.text`.
    pub match_len: usize,
    /// Conflict-free 1- or 2-character jump label.
    pub label: String,
}

/// Native jump-label generator across visible splits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashEngine {
    alphabet: Vec<char>,
}

impl Default for FlashEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FlashEngine {
    /// Creates a [`FlashEngine`] using the home-row-first lowercase alphabet.
    #[must_use]
    pub fn new() -> Self {
        Self::with_alphabet(DEFAULT_FLASH_ALPHABET)
    }

    /// Creates a [`FlashEngine`] using a custom deduplicated label alphabet.
    ///
    /// Falls back to the default alphabet if `alphabet` contains fewer than 2 distinct characters.
    #[must_use]
    pub fn with_alphabet(alphabet: &str) -> Self {
        let mut unique = Vec::new();
        for ch in alphabet.chars() {
            if !unique.contains(&ch) {
                unique.push(ch);
            }
        }
        if unique.len() < 2 {
            unique = DEFAULT_FLASH_ALPHABET.chars().collect();
        }
        Self { alphabet: unique }
    }

    /// Computes conflict-free 1–2 character jump labels for every occurrence of `query` across `splits`.
    ///
    /// Guarantees:
    /// - Labels prefer home-row characters first.
    /// - When possible, no label starts with any character immediately following a match (so the
    ///   user can keep typing to narrow the search without accidentally triggering a jump).
    /// - Labels are strictly unique and prefix-free (no 1-char label is the prefix of a 2-char label).
    #[must_use]
    pub fn compute_flash_targets(
        &self,
        splits: &[FlashSplit],
        query: &str,
        case_mode: FlashCaseMode,
    ) -> Vec<FlashTarget> {
        if query.is_empty() {
            return Vec::new();
        }

        let ignore_case = match case_mode {
            FlashCaseMode::CaseSensitive => false,
            FlashCaseMode::IgnoreCase => true,
            FlashCaseMode::SmartCase => !query.chars().any(char::is_uppercase),
        };

        let mut matches: Vec<(usize, usize, usize)> = Vec::new();
        let mut forbidden_first: BTreeSet<char> = BTreeSet::new();

        for split in splits {
            let found = find_literal_matches(&split.text, query, ignore_case);
            for (byte_offset, match_len) in found {
                let after = byte_offset + match_len;
                if let Some(next_ch) = split.text[after..].chars().next() {
                    for lower in next_ch.to_lowercase() {
                        forbidden_first.insert(lower);
                    }
                    forbidden_first.insert(next_ch);
                }
                matches.push((split.split_id, byte_offset, match_len));
            }
        }

        if matches.is_empty() {
            return Vec::new();
        }

        let mut available: Vec<char> = self
            .alphabet
            .iter()
            .copied()
            .filter(|ch| !forbidden_first.contains(ch))
            .collect();
        if available.is_empty() {
            available = self.alphabet.clone();
        } else if available.len().saturating_mul(self.alphabet.len()) < matches.len() {
            for &ch in &self.alphabet {
                if !available.contains(&ch) {
                    available.push(ch);
                    if available.len().saturating_mul(self.alphabet.len()) >= matches.len() {
                        break;
                    }
                }
            }
        }

        let labels = allocate_prefix_free_labels(&available, &self.alphabet, matches.len());
        matches
            .into_iter()
            .zip(labels)
            .map(|((split_id, byte_offset, match_len), label)| FlashTarget {
                split_id,
                byte_offset,
                match_len,
                label,
            })
            .collect()
    }
}

fn chars_eq_ignore_case(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(&b);
    }
    a.to_lowercase().eq(b.to_lowercase())
}

fn find_literal_matches(haystack: &str, needle: &str, ignore_case: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !ignore_case {
        let mut start = 0;
        while let Some(pos) = haystack[start..].find(needle) {
            let abs = start + pos;
            out.push((abs, needle.len()));
            start = abs + needle.len();
        }
        return out;
    }

    // Unicode-safe case-insensitive search preserving exact UTF-8 byte offsets without per-char
    // heap allocations.
    let mut needle_chars = needle.chars();
    let Some(first_needle) = needle_chars.next() else {
        return out;
    };
    let rest_needle = needle_chars.as_str();

    let mut start = 0;
    while start < haystack.len() {
        let mut hay_iter = haystack[start..].char_indices();
        let Some((_, first_hay)) = hay_iter.next() else {
            break;
        };
        if chars_eq_ignore_case(first_hay, first_needle) {
            let mut end_rel = first_hay.len_utf8();
            let mut matched = true;
            for nc in rest_needle.chars() {
                if let Some((idx, hc)) = hay_iter.next()
                    && chars_eq_ignore_case(hc, nc)
                {
                    end_rel = idx + hc.len_utf8();
                } else {
                    matched = false;
                    break;
                }
            }
            if matched {
                out.push((start, end_rel));
                start += end_rel;
                continue;
            }
        }
        start += first_hay.len_utf8();
    }
    out
}

fn allocate_prefix_free_labels(
    first_pool: &[char],
    second_pool: &[char],
    needed: usize,
) -> Vec<String> {
    if needed == 0 || first_pool.is_empty() || second_pool.is_empty() {
        return Vec::new();
    }

    let a = first_pool.len();
    let b = second_pool.len();

    if needed <= a {
        return first_pool[..needed].iter().map(|c| c.to_string()).collect();
    }

    if needed <= a.saturating_mul(b) {
        // Reserve `k` characters from the tail of `first_pool` as 2-char prefixes so the home-row
        // front stays 1-char and no 1-char label is ever a prefix of a 2-char label.
        let overflow = needed - a;
        let denom = b.saturating_sub(1).max(1);
        let reserved_prefixes = overflow.div_ceil(denom).min(a);
        let single_count = a - reserved_prefixes;

        let mut labels = Vec::with_capacity(needed);
        for &ch in &first_pool[..single_count] {
            labels.push(ch.to_string());
        }

        'outer: for &first in &first_pool[single_count..] {
            for &second in second_pool {
                if labels.len() >= needed {
                    break 'outer;
                }
                let mut s = String::with_capacity(first.len_utf8() + second.len_utf8());
                s.push(first);
                s.push(second);
                labels.push(s);
            }
        }

        return labels;
    }

    // Beyond 2-char capacity (`a * b`), expand tail prefixes iteratively into 3+ char labels
    // while keeping the resulting label set strictly unique and prefix-free.
    let mut cur_tier = Vec::with_capacity(a.saturating_mul(b));
    for &first in first_pool {
        for &second in second_pool {
            let mut s = String::with_capacity(first.len_utf8() + second.len_utf8());
            s.push(first);
            s.push(second);
            cur_tier.push(s);
        }
    }

    if b < 2 {
        cur_tier.truncate(needed);
        return cur_tier;
    }

    let mut next_tier: Vec<String> = Vec::new();
    while cur_tier.len() + next_tier.len() < needed {
        let Some(prefix) = cur_tier.pop() else {
            cur_tier = std::mem::take(&mut next_tier);
            if cur_tier.is_empty() {
                break;
            }
            continue;
        };
        for &ch in second_pool {
            let mut extended = String::with_capacity(prefix.len() + ch.len_utf8());
            extended.push_str(&prefix);
            extended.push(ch);
            next_tier.push(extended);
        }
    }

    cur_tier.extend(next_tier);
    cur_tier.truncate(needed);
    cur_tier
}

// ============================================================================
// 3. DirBufferDiffEngine (Editable Directory Buffers)
// ============================================================================

/// Filesystem entry type represented in an editable directory buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DirBufferEntryKind {
    /// Regular file.
    File,
    /// Directory (rendered with a trailing `/`).
    Directory,
}

/// An original directory entry rendered into an editable directory buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirBufferEntry {
    /// Stable entry identifier rendered as `/NNN ` prefix.
    pub id: u64,
    /// Entry name without trailing `/`.
    pub name: String,
    /// Whether this entry is a file or directory.
    pub kind: DirBufferEntryKind,
}

impl DirBufferEntry {
    /// Constructs a regular file entry.
    #[must_use]
    pub fn file(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: DirBufferEntryKind::File,
        }
    }

    /// Constructs a directory entry.
    #[must_use]
    pub fn dir(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: DirBufferEntryKind::Directory,
        }
    }
}

/// Atomic filesystem mutation planned by [`DirBufferDiffEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsOp {
    /// Create a new empty file.
    CreateFile {
        /// File name to create.
        name: String,
    },
    /// Create a new directory.
    CreateDir {
        /// Directory name to create (without trailing `/`).
        name: String,
    },
    /// Rename or move an existing entry.
    Rename {
        /// Original entry name.
        from: String,
        /// Target entry name.
        to: String,
    },
    /// Delete an existing entry.
    Delete {
        /// Original entry name.
        name: String,
        /// Kind of the deleted entry.
        kind: DirBufferEntryKind,
    },
}

/// Errors produced when validating an edited directory buffer.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DirBufferDiffError {
    /// Two lines resolve to the same destination name.
    #[error("duplicate entry name in edited directory buffer: {0}")]
    DuplicateEntry(String),
    /// An entry name is empty, `.`, `..`, absolute, or contains disallowed path characters.
    #[error("invalid entry name: {0}")]
    InvalidEntryName(String),
    /// A `/NNN` prefix references an unknown entry ID.
    #[error("unknown directory buffer entry id: {0}")]
    UnknownEntryId(u64),
    /// The same entry ID appears more than once in the edited buffer.
    #[error("duplicate directory buffer entry id: {0}")]
    DuplicateEntryId(u64),
    /// A `/NNN` entry changed kind between file and directory (e.g. toggling a trailing `/`).
    #[error("directory buffer entry id {id} cannot change kind from {expected:?} to {actual:?}")]
    KindMismatch {
        /// Entry identifier whose kind was changed.
        id: u64,
        /// Original entry kind.
        expected: DirBufferEntryKind,
        /// Edited entry kind.
        actual: DirBufferEntryKind,
    },
}

/// Stateless diff planner turning edited directory text buffers into atomic [`FsOp`] lists.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirBufferDiffEngine;

impl DirBufferDiffEngine {
    /// Renders `entries` into an editable directory text buffer using `/NNN ` ID prefixes.
    #[must_use]
    pub fn render(entries: &[DirBufferEntry]) -> String {
        let mut out = String::new();
        for entry in entries {
            let suffix = match entry.kind {
                DirBufferEntryKind::File => "",
                DirBufferEntryKind::Directory => "/",
            };
            out.push_str(&format!("/{:03} {}{}\n", entry.id, entry.name, suffix));
        }
        out
    }

    /// Computes an exact ordered `Vec<FsOp>` comparing `original` entries against `edited_buffer`.
    ///
    /// Ordering guarantees safety: `Delete` -> `CreateDir` -> `Rename` -> `CreateFile`, allowing
    /// deleted names to be reclaimed, newly created directories to exist before files are moved
    /// into them, and cyclic or chained renames to execute without clobbering.
    ///
    /// # Errors
    /// Returns [`DirBufferDiffError`] if the edited buffer contains duplicate names, invalid names,
    /// duplicate entry IDs, unknown entry IDs, or a kind mismatch on an existing entry ID.
    pub fn diff(
        original: &[DirBufferEntry],
        edited_buffer: &str,
    ) -> Result<Vec<FsOp>, DirBufferDiffError> {
        let orig_by_id: BTreeMap<u64, &DirBufferEntry> =
            original.iter().map(|e| (e.id, e)).collect();
        let orig_by_name: BTreeMap<&str, &DirBufferEntry> =
            original.iter().map(|e| (e.name.as_str(), e)).collect();

        let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
        let mut seen_target_names: BTreeSet<String> = BTreeSet::new();
        let mut raw_renames: Vec<(String, String)> = Vec::new();
        let mut create_dirs: Vec<FsOp> = Vec::new();
        let mut create_files: Vec<FsOp> = Vec::new();

        for raw_line in edited_buffer.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some((id, raw_name)) = parse_dir_entry_id_line(line) {
                let orig = orig_by_id
                    .get(&id)
                    .ok_or(DirBufferDiffError::UnknownEntryId(id))?;
                if !seen_ids.insert(id) {
                    return Err(DirBufferDiffError::DuplicateEntryId(id));
                }
                let (clean_name, kind) = parse_entry_name(raw_name)?;
                if kind != orig.kind {
                    return Err(DirBufferDiffError::KindMismatch {
                        id,
                        expected: orig.kind,
                        actual: kind,
                    });
                }
                if !seen_target_names.insert(clean_name.clone()) {
                    return Err(DirBufferDiffError::DuplicateEntry(clean_name));
                }
                if clean_name != orig.name {
                    raw_renames.push((orig.name.clone(), clean_name));
                }
            } else {
                let (clean_name, kind) = parse_entry_name(line)?;
                if !seen_target_names.insert(clean_name.clone()) {
                    return Err(DirBufferDiffError::DuplicateEntry(clean_name));
                }
                if let Some(orig) = orig_by_name.get(clean_name.as_str())
                    && orig.kind == kind
                    && !seen_ids.contains(&orig.id)
                {
                    seen_ids.insert(orig.id);
                    continue;
                }
                match kind {
                    DirBufferEntryKind::Directory => {
                        create_dirs.push(FsOp::CreateDir { name: clean_name })
                    }
                    DirBufferEntryKind::File => {
                        create_files.push(FsOp::CreateFile { name: clean_name })
                    }
                }
            }
        }

        let mut used_names: BTreeSet<String> = original.iter().map(|e| e.name.clone()).collect();
        used_names.extend(seen_target_names);

        create_dirs.sort_by_key(|op| match op {
            FsOp::CreateDir { name } => name.bytes().filter(|&b| b == b'/').count(),
            _ => 0,
        });

        let renames = plan_ordered_renames(raw_renames, &mut used_names);

        let mut ops = Vec::new();
        for orig in original {
            if !seen_ids.contains(&orig.id) {
                ops.push(FsOp::Delete {
                    name: orig.name.clone(),
                    kind: orig.kind,
                });
            }
        }
        ops.extend(create_dirs);
        ops.extend(renames);
        ops.extend(create_files);
        Ok(ops)
    }

    /// Convenience wrapper diffing two raw directory listing buffers (`original_buffer` vs `edited_buffer`).
    ///
    /// # Errors
    /// Returns [`DirBufferDiffError`] if either buffer contains invalid or duplicate entries.
    pub fn diff_buffers(
        original_buffer: &str,
        edited_buffer: &str,
    ) -> Result<Vec<FsOp>, DirBufferDiffError> {
        let mut entries = Vec::new();
        let mut next_id = 1_u64;
        for raw_line in original_buffer.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((id, raw_name)) = parse_dir_entry_id_line(line) {
                let (name, kind) = parse_entry_name(raw_name)?;
                entries.push(DirBufferEntry { id, name, kind });
                next_id = next_id.max(id.saturating_add(1));
            } else {
                let (name, kind) = parse_entry_name(line)?;
                entries.push(DirBufferEntry {
                    id: next_id,
                    name,
                    kind,
                });
                next_id += 1;
            }
        }
        Self::diff(&entries, edited_buffer)
    }
}

fn decrement_active_name(active_from: &mut BTreeMap<String, usize>, name: &str) {
    let remove = if let Some(count) = active_from.get_mut(name) {
        *count = count.saturating_sub(1);
        *count == 0
    } else {
        false
    };
    if remove {
        active_from.remove(name);
    }
}

fn alloc_dir_temp_name(used_names: &mut BTreeSet<String>, counter: &mut usize) -> String {
    loop {
        let candidate = format!(".ecclesia-dirbuf-tmp-{}", *counter);
        *counter += 1;
        if used_names.insert(candidate.clone()) {
            return candidate;
        }
    }
}

fn plan_ordered_renames(
    raw_renames: Vec<(String, String)>,
    used_names: &mut BTreeSet<String>,
) -> Vec<FsOp> {
    if raw_renames.is_empty() {
        return Vec::new();
    }

    let mut pending = raw_renames;
    let mut active_from: BTreeMap<String, usize> = BTreeMap::new();
    for (from, _) in &pending {
        *active_from.entry(from.clone()).or_insert(0) += 1;
    }

    let mut ops = Vec::with_capacity(pending.len());
    let mut tmp_counter = 0_usize;

    while !pending.is_empty() {
        let mut progressed = false;
        let mut idx = 0;
        while idx < pending.len() {
            if !active_from.contains_key(&pending[idx].1) {
                let (from, to) = pending.remove(idx);
                decrement_active_name(&mut active_from, &from);
                ops.push(FsOp::Rename { from, to });
                progressed = true;
            } else {
                idx += 1;
            }
        }

        if !progressed {
            let Some(first) = pending.first_mut() else {
                break;
            };
            let tmp = alloc_dir_temp_name(used_names, &mut tmp_counter);
            let orig_from = std::mem::replace(&mut first.0, tmp.clone());
            decrement_active_name(&mut active_from, &orig_from);
            *active_from.entry(tmp.clone()).or_insert(0) += 1;
            ops.push(FsOp::Rename {
                from: orig_from,
                to: tmp,
            });
        }
    }

    ops
}

fn parse_dir_entry_id_line(line: &str) -> Option<(u64, &str)> {
    let rest = line.strip_prefix('/')?;
    let space_idx = rest.find(char::is_whitespace)?;
    let id_part = &rest[..space_idx];
    if id_part.is_empty() || !id_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = id_part.parse::<u64>().ok()?;
    let name = rest[space_idx..].trim();
    Some((id, name))
}

fn parse_entry_name(raw: &str) -> Result<(String, DirBufferEntryKind), DirBufferDiffError> {
    let trimmed = raw.trim();
    let (name, kind) = match trimmed.strip_suffix('/') {
        Some(dir) => (dir, DirBufferEntryKind::Directory),
        None => (trimmed, DirBufferEntryKind::File),
    };
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\0')
        || name.contains('\\')
        || name.contains(':')
        || name
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(DirBufferDiffError::InvalidEntryName(raw.to_owned()));
    }
    Ok((name.to_owned(), kind))
}

// ============================================================================
// 4. PinnedFileSlots (Per-Project Pinned Slots 1..=9)
// ============================================================================

/// Maximum number of pinned slots in [`PinnedFileSlots`].
pub const MAX_PINNED_SLOTS: usize = 9;

/// Per-project pinned file list supporting O(1) slot jumps `1..=9`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PinnedFileSlots {
    slots: Vec<PathBuf>,
}

impl PinnedFileSlots {
    /// Creates an empty [`PinnedFileSlots`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pins `path` and returns its 1-based slot index (`1..=9`).
    ///
    /// If `path` is already pinned, returns its existing slot. Returns `None` if all 9 slots are full.
    pub fn add(&mut self, path: impl Into<PathBuf>) -> Option<usize> {
        let path = path.into();
        if let Some(pos) = self.slots.iter().position(|p| p == &path) {
            return Some(pos + 1);
        }
        if self.slots.len() >= MAX_PINNED_SLOTS {
            return None;
        }
        self.slots.push(path);
        Some(self.slots.len())
    }

    /// Removes `path` from the list. Returns `true` if it was present.
    pub fn remove(&mut self, path: &Path) -> bool {
        if let Some(pos) = self.slots.iter().position(|p| p == path) {
            self.slots.remove(pos);
            true
        } else {
            false
        }
    }

    /// Removes and returns the path at 1-based `slot` (`1..=9`).
    pub fn remove_slot(&mut self, slot: usize) -> Option<PathBuf> {
        let idx = slot.checked_sub(1)?;
        if idx < self.slots.len() {
            Some(self.slots.remove(idx))
        } else {
            None
        }
    }

    /// Returns the path pinned at 1-based `slot` (`1..=9`).
    #[must_use]
    pub fn jump(&self, slot: usize) -> Option<&Path> {
        let idx = slot.checked_sub(1)?;
        self.slots.get(idx).map(PathBuf::as_path)
    }

    /// Moves the item at 1-based `from_slot` to 1-based `to_slot`.
    ///
    /// Returns `false` if either slot index is out of range.
    pub fn reorder(&mut self, from_slot: usize, to_slot: usize) -> bool {
        let (Some(from_idx), Some(to_idx)) = (from_slot.checked_sub(1), to_slot.checked_sub(1))
        else {
            return false;
        };
        if from_idx >= self.slots.len() || to_idx >= self.slots.len() {
            return false;
        }
        if from_idx == to_idx {
            return true;
        }
        let item = self.slots.remove(from_idx);
        self.slots.insert(to_idx, item);
        true
    }

    /// Returns all currently pinned file paths in slot order.
    #[must_use]
    pub fn entries(&self) -> &[PathBuf] {
        &self.slots
    }

    /// Returns the number of pinned files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Returns `true` when no files are pinned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

// ============================================================================
// 5. TodoScanner (Structured Comment Annotation Extractor)
// ============================================================================

/// Category of source code annotation recognized by [`TodoScanner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TodoKind {
    /// `TODO`
    Todo,
    /// `FIXME`
    Fixme,
    /// `BUG`
    Bug,
    /// `HACK`
    Hack,
    /// `WARN`
    Warn,
    /// `PERF`
    Perf,
    /// `NOTE`
    Note,
}

impl TodoKind {
    /// Canonical uppercase keyword string.
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Todo => "TODO",
            Self::Fixme => "FIXME",
            Self::Bug => "BUG",
            Self::Hack => "HACK",
            Self::Warn => "WARN",
            Self::Perf => "PERF",
            Self::Note => "NOTE",
        }
    }

    fn from_keyword(token: &str) -> Option<Self> {
        match token {
            "TODO" => Some(Self::Todo),
            "FIXME" => Some(Self::Fixme),
            "BUG" => Some(Self::Bug),
            "HACK" => Some(Self::Hack),
            "WARN" => Some(Self::Warn),
            "PERF" => Some(Self::Perf),
            "NOTE" => Some(Self::Note),
            _ => None,
        }
    }
}

/// A single structured annotation discovered by [`TodoScanner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    /// Annotation category.
    pub kind: TodoKind,
    /// 0-based line index.
    pub line: usize,
    /// 0-based UTF-8 byte column within the line where the keyword begins.
    pub col: usize,
    /// Absolute UTF-8 byte offset of the keyword within the buffer.
    pub byte_offset: usize,
    /// Trimmed annotation message following the colon delimiter.
    pub message: String,
}

/// Stateless scanner extracting `TODO`, `FIXME`, `BUG`, `HACK`, `WARN`, `PERF`, and `NOTE` items.
#[derive(Debug, Clone, Copy, Default)]
pub struct TodoScanner;

impl TodoScanner {
    /// Scans `text` for structured `TODO`/`FIXME`/`BUG`/`HACK`/`WARN`/`PERF`/`NOTE` annotations.
    ///
    /// Recognizes `<KIND>: <message>` and `<KIND>(scope): <message>` on word boundaries.
    #[must_use]
    pub fn scan(text: &str) -> Vec<TodoItem> {
        let mut items = Vec::new();
        let mut line_start_byte = 0_usize;

        for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
            let content = raw_line
                .strip_suffix('\n')
                .map_or(raw_line, |s| s.strip_suffix('\r').unwrap_or(s));

            if let Some(item) = scan_line_for_todo(content, line_idx, line_start_byte) {
                items.push(item);
            }
            line_start_byte += raw_line.len();
        }

        items
    }

    /// Scans an [`ecclesia_text::Rope`] for structured todo annotations.
    #[must_use]
    pub fn scan_rope(rope: &Rope) -> Vec<TodoItem> {
        let text = rope.to_string_owned();
        Self::scan(&text)
    }
}

fn scan_line_for_todo(line: &str, line_idx: usize, line_start_byte: usize) -> Option<TodoItem> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_uppercase() {
            let prev_is_word =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_uppercase() {
                i += 1;
            }
            if !prev_is_word && let Some(kind) = TodoKind::from_keyword(&line[start..i]) {
                let rest = &line[i..];
                let after_colon = if let Some(after) = rest.strip_prefix(':') {
                    Some(after)
                } else if let Some(scoped) = rest.strip_prefix('(') {
                    scoped.find("):").map(|close| &scoped[close + 2..])
                } else {
                    None
                };

                if let Some(msg) = after_colon {
                    return Some(TodoItem {
                        kind,
                        line: line_idx,
                        col: start,
                        byte_offset: line_start_byte + start,
                        message: msg.trim().to_owned(),
                    });
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

// ============================================================================
// 6. ToggleRegistry (`<leader>u*` UI Toggles)
// ============================================================================

/// Binary toggle state enum used by [`ToggleRegistry`] to avoid `bool` parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToggleState {
    /// Feature is enabled.
    Enabled,
    /// Feature is disabled.
    Disabled,
}

impl ToggleState {
    /// Converts to `bool` (`Enabled` -> `true`, `Disabled` -> `false`).
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }

    /// Returns the inverted [`ToggleState`].
    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::Enabled => Self::Disabled,
            Self::Disabled => Self::Enabled,
        }
    }
}

/// Complete set of built-in `<leader>u*` UI toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum UiToggle {
    /// Format on save (`<leader>uf`).
    Autoformat,
    /// Spell checking (`<leader>us`).
    Spell,
    /// Soft line wrapping (`<leader>uw`).
    Wrap,
    /// Absolute line numbers (`<leader>ul`).
    LineNumbers,
    /// Relative line numbers (`<leader>uL`).
    RelativeNumbers,
    /// Inline LSP diagnostics (`<leader>ud`).
    Diagnostics,
    /// LSP inlay type/parameter hints (`<leader>uh`).
    InlayHints,
    /// Syntax conceal level (`<leader>uc`).
    Conceal,
    /// Tree-sitter syntax highlighting (`<leader>uT`).
    Treesitter,
    /// Sticky scope context header (`<leader>ut`).
    StickyContext,
    /// Indentation guide lines (`<leader>ug`).
    IndentGuides,
    /// Smooth animated scrolling (`<leader>uS`).
    SmoothScroll,
    /// Dim inactive scope (`<leader>uD`).
    Dim,
    /// Distraction-free Zen mode (`<leader>uz`).
    Zen,
    /// Inline git blame annotations (`<leader>uB`).
    InlineBlame,
    /// Visible whitespace characters (`<leader>uW`).
    Whitespace,
}

impl UiToggle {
    /// All 16 built-in `<leader>u*` UI toggles in canonical order.
    pub const ALL: [Self; 16] = [
        Self::Autoformat,
        Self::Spell,
        Self::Wrap,
        Self::LineNumbers,
        Self::RelativeNumbers,
        Self::Diagnostics,
        Self::InlayHints,
        Self::Conceal,
        Self::Treesitter,
        Self::StickyContext,
        Self::IndentGuides,
        Self::SmoothScroll,
        Self::Dim,
        Self::Zen,
        Self::InlineBlame,
        Self::Whitespace,
    ];

    /// Canonical snake_case configuration key.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Autoformat => "autoformat",
            Self::Spell => "spell",
            Self::Wrap => "wrap",
            Self::LineNumbers => "line_numbers",
            Self::RelativeNumbers => "relative_numbers",
            Self::Diagnostics => "diagnostics",
            Self::InlayHints => "inlay_hints",
            Self::Conceal => "conceal",
            Self::Treesitter => "treesitter",
            Self::StickyContext => "sticky_context",
            Self::IndentGuides => "indent_guides",
            Self::SmoothScroll => "smooth_scroll",
            Self::Dim => "dim",
            Self::Zen => "zen",
            Self::InlineBlame => "inline_blame",
            Self::Whitespace => "whitespace",
        }
    }

    /// Leader `<leader>u<char>` suffix key.
    #[must_use]
    pub const fn leader_key(self) -> char {
        match self {
            Self::Autoformat => 'f',
            Self::Spell => 's',
            Self::Wrap => 'w',
            Self::LineNumbers => 'l',
            Self::RelativeNumbers => 'L',
            Self::Diagnostics => 'd',
            Self::InlayHints => 'h',
            Self::Conceal => 'c',
            Self::Treesitter => 'T',
            Self::StickyContext => 't',
            Self::IndentGuides => 'g',
            Self::SmoothScroll => 'S',
            Self::Dim => 'D',
            Self::Zen => 'z',
            Self::InlineBlame => 'B',
            Self::Whitespace => 'W',
        }
    }

    /// Human-readable label for the leader key-hint HUD and notifications.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Autoformat => "Toggle Autoformat",
            Self::Spell => "Toggle Spelling",
            Self::Wrap => "Toggle Word Wrap",
            Self::LineNumbers => "Toggle Line Numbers",
            Self::RelativeNumbers => "Toggle Relative Numbers",
            Self::Diagnostics => "Toggle Diagnostics",
            Self::InlayHints => "Toggle Inlay Hints",
            Self::Conceal => "Toggle Conceal",
            Self::Treesitter => "Toggle Treesitter Highlight",
            Self::StickyContext => "Toggle Sticky Context",
            Self::IndentGuides => "Toggle Indent Guides",
            Self::SmoothScroll => "Toggle Smooth Scroll",
            Self::Dim => "Toggle Dimming",
            Self::Zen => "Toggle Zen Mode",
            Self::InlineBlame => "Toggle Inline Blame",
            Self::Whitespace => "Toggle Whitespace",
        }
    }

    /// Resolves a snake_case toggle key (e.g. `"inlay_hints"`) into a [`UiToggle`].
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }

    /// Resolves a `<leader>u<ch>` key character into a [`UiToggle`].
    #[must_use]
    pub fn from_leader_key(ch: char) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.leader_key() == ch)
    }

    /// Default initial [`ToggleState`] for each UI toggle.
    #[must_use]
    pub const fn default_state(self) -> ToggleState {
        match self {
            Self::Autoformat
            | Self::LineNumbers
            | Self::RelativeNumbers
            | Self::Diagnostics
            | Self::Treesitter
            | Self::IndentGuides
            | Self::SmoothScroll => ToggleState::Enabled,
            Self::Spell
            | Self::Wrap
            | Self::InlayHints
            | Self::Conceal
            | Self::StickyContext
            | Self::Dim
            | Self::Zen
            | Self::InlineBlame
            | Self::Whitespace => ToggleState::Disabled,
        }
    }
}

/// Registry holding the live state of all 16 `<leader>u*` UI toggles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleRegistry {
    states: BTreeMap<UiToggle, ToggleState>,
}

impl Default for ToggleRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToggleRegistry {
    /// Creates a [`ToggleRegistry`] initialized with default toggle states.
    #[must_use]
    pub fn new() -> Self {
        let mut states = BTreeMap::new();
        for toggle in UiToggle::ALL {
            states.insert(toggle, toggle.default_state());
        }
        Self { states }
    }

    /// Returns the current [`ToggleState`] for `toggle`.
    #[must_use]
    pub fn state(&self, toggle: UiToggle) -> ToggleState {
        self.states
            .get(&toggle)
            .copied()
            .unwrap_or_else(|| toggle.default_state())
    }

    /// Returns `true` if `toggle` is currently [`ToggleState::Enabled`].
    #[must_use]
    pub fn is_enabled(&self, toggle: UiToggle) -> bool {
        self.state(toggle).is_enabled()
    }

    /// Explicitly sets `toggle` to `state`.
    pub fn set(&mut self, toggle: UiToggle, state: ToggleState) {
        self.states.insert(toggle, state);
    }

    /// Flips `toggle` and returns its new [`ToggleState`].
    pub fn toggle(&mut self, toggle: UiToggle) -> ToggleState {
        let next = self.state(toggle).flipped();
        self.states.insert(toggle, next);
        next
    }

    /// Flips a toggle identified by its snake_case `key` (e.g. `"zen"`).
    pub fn toggle_by_key(&mut self, key: &str) -> Option<ToggleState> {
        let toggle = UiToggle::from_key(key)?;
        Some(self.toggle(toggle))
    }

    /// Flips a toggle identified by its `<leader>u<ch>` shortcut character.
    pub fn toggle_by_leader_key(&mut self, ch: char) -> Option<(UiToggle, ToggleState)> {
        let toggle = UiToggle::from_leader_key(ch)?;
        Some((toggle, self.toggle(toggle)))
    }

    /// Returns a deterministic snapshot of all toggles and their states.
    #[must_use]
    pub fn snapshot(&self) -> Vec<(UiToggle, ToggleState)> {
        UiToggle::ALL
            .into_iter()
            .map(|t| (t, self.state(t)))
            .collect()
    }
}
