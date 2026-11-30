//! Vim/Neovim registers, marks, jump list, change list, and macro recording bank.
//!
//! Provides exact Vim register semantics (`""`, `"0`, `"1`–`"9`, `"-`, `a`–`z` overwrite,
//! `A`–`Z` append, `"_` black hole, `"/` search, `":` command), local and global marks,
//! `<C-o>`/`<C-i>` jump history, `g;`/`g,` edit history, and `q`/`@` macro storage.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::mode::KeyChord;

/// Maximum number of entries retained in [`JumpList`] and [`ChangeList`] (matches Vim's default 100).
const MAX_HISTORY_ENTRIES: usize = 100;

/// Shape of text stored in a Vim register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RegisterKind {
    /// Inline character range.
    #[default]
    Charwise,
    /// Whole lines (pasted above/below the current line).
    Linewise,
    /// Rectangular visual-block column selection.
    Blockwise,
}

/// Content stored inside a single Vim register slot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RegisterEntry {
    /// Stored UTF-8 text payload.
    pub text: String,
    /// Paste geometry of the payload.
    pub kind: RegisterKind,
}

impl RegisterEntry {
    /// Creates a new [`RegisterEntry`] with `text` and `kind`.
    #[must_use]
    pub fn new(text: impl Into<String>, kind: RegisterKind) -> Self {
        Self {
            text: text.into(),
            kind,
        }
    }
}

/// Strongly typed Vim register designator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegisterName {
    /// Unnamed default register (`""`).
    Unnamed,
    /// Last yank register (`"0`).
    Yank,
    /// Numbered delete ring (`"1` through `"9`).
    Numbered(u8),
    /// Small delete register (`"-`, deletes shorter than one line).
    SmallDelete,
    /// Named register overwrite (`"a`..`"z`, stored as lowercase ASCII).
    Named(char),
    /// Named register append (`"A`..`"Z`, stored as lowercase ASCII target).
    NamedAppend(char),
    /// Black-hole discard register (`"_`).
    BlackHole,
    /// Last search pattern register (`"/`).
    Search,
    /// Last executed Ex command register (`":`).
    Command,
}

impl RegisterName {
    /// Parses a single register character into a [`RegisterName`].
    #[must_use]
    pub const fn from_char(ch: char) -> Option<Self> {
        match ch {
            '"' => Some(Self::Unnamed),
            '0' => Some(Self::Yank),
            '1'..='9' => Some(Self::Numbered((ch as u8) - b'0')),
            '-' => Some(Self::SmallDelete),
            'a'..='z' => Some(Self::Named(ch)),
            'A'..='Z' => Some(Self::NamedAppend(ch.to_ascii_lowercase())),
            '_' => Some(Self::BlackHole),
            '/' => Some(Self::Search),
            ':' => Some(Self::Command),
            _ => None,
        }
    }
}

/// Complete Vim/Neovim register bank.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RegisterBank {
    unnamed: Option<RegisterEntry>,
    yank: Option<RegisterEntry>,
    numbered: [Option<RegisterEntry>; 9],
    small_delete: Option<RegisterEntry>,
    named: BTreeMap<char, RegisterEntry>,
    search: Option<RegisterEntry>,
    command: Option<RegisterEntry>,
}

impl RegisterBank {
    /// Creates an empty [`RegisterBank`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the current value of `reg`. Always returns `None` for [`RegisterName::BlackHole`].
    #[must_use]
    pub fn read(&self, reg: RegisterName) -> Option<&RegisterEntry> {
        match reg {
            RegisterName::Unnamed => self.unnamed.as_ref(),
            RegisterName::Yank => self.yank.as_ref(),
            RegisterName::Numbered(n) => {
                let idx = usize::from(n.checked_sub(1)?);
                self.numbered.get(idx).and_then(Option::as_ref)
            }
            RegisterName::SmallDelete => self.small_delete.as_ref(),
            RegisterName::Named(c) | RegisterName::NamedAppend(c) => {
                self.named.get(&c.to_ascii_lowercase())
            }
            RegisterName::BlackHole => None,
            RegisterName::Search => self.search.as_ref(),
            RegisterName::Command => self.command.as_ref(),
        }
    }

    /// Convenience wrapper around [`Self::read`] accepting a raw register character.
    #[must_use]
    pub fn read_char(&self, ch: char) -> Option<&RegisterEntry> {
        RegisterName::from_char(ch).and_then(|reg| self.read(reg))
    }

    /// Returns the unnamed register (`""`), if populated.
    #[must_use]
    pub fn unnamed(&self) -> Option<&RegisterEntry> {
        self.unnamed.as_ref()
    }

    /// Records a yank operation according to Vim register rules.
    ///
    /// - `"_` discards the yank without touching any register.
    /// - No explicit register updates both `""` and `"0`.
    /// - Named registers (`a`–`z` overwrite, `A`–`Z` append) update both the named slot and `""`.
    pub fn record_yank(&mut self, explicit: Option<RegisterName>, entry: RegisterEntry) {
        match explicit {
            Some(RegisterName::BlackHole) => {}
            None | Some(RegisterName::Unnamed) => {
                self.yank = Some(entry.clone());
                self.unnamed = Some(entry);
            }
            Some(RegisterName::Yank) => {
                self.yank = Some(entry.clone());
                self.unnamed = Some(entry);
            }
            Some(RegisterName::Named(c)) => {
                let key = c.to_ascii_lowercase();
                self.named.insert(key, entry.clone());
                self.unnamed = Some(entry);
            }
            Some(RegisterName::NamedAppend(c)) => {
                let combined = self.append_named(c, entry);
                self.unnamed = Some(combined);
            }
            Some(other) => {
                self.write_direct(other, entry.clone());
                self.unnamed = Some(entry);
            }
        }
    }

    /// Records a delete or change operation according to Vim register rules.
    ///
    /// - `"_` discards the deletion without updating `""`, `"-`, or `"1`–`"9`.
    /// - Multi-line or [`RegisterKind::Linewise`] deletes shift the `"1`–`"9` ring.
    /// - Single-line charwise deletes without an explicit register populate `"-`.
    /// - Named registers overwrite (`a`–`z`) or append (`A`–`Z`) and mirror into `""`.
    pub fn record_delete(&mut self, explicit: Option<RegisterName>, entry: RegisterEntry) {
        if explicit == Some(RegisterName::BlackHole) {
            return;
        }

        let is_large = entry.kind == RegisterKind::Linewise || entry.text.contains('\n');
        if is_large {
            self.push_numbered_ring(entry.clone());
        } else if explicit.is_none() {
            self.small_delete = Some(entry.clone());
        }

        match explicit {
            None | Some(RegisterName::Unnamed) => {
                self.unnamed = Some(entry);
            }
            Some(RegisterName::Named(c)) => {
                let key = c.to_ascii_lowercase();
                self.named.insert(key, entry.clone());
                self.unnamed = Some(entry);
            }
            Some(RegisterName::NamedAppend(c)) => {
                let combined = self.append_named(c, entry);
                self.unnamed = Some(combined);
            }
            Some(other) => {
                self.write_direct(other, entry.clone());
                self.unnamed = Some(entry);
            }
        }
    }

    /// Directly writes `entry` to `reg` (`"_` is a no-op; `A`–`Z` appends).
    pub fn write(&mut self, reg: RegisterName, entry: RegisterEntry) {
        match reg {
            RegisterName::BlackHole => {}
            RegisterName::NamedAppend(c) => {
                let _ = self.append_named(c, entry);
            }
            other => self.write_direct(other, entry),
        }
    }

    /// Updates the last search register (`"/`).
    pub fn set_search(&mut self, pattern: impl Into<String>) {
        self.search = Some(RegisterEntry::new(pattern, RegisterKind::Charwise));
    }

    /// Updates the last Ex command register (`":`).
    pub fn set_command(&mut self, command: impl Into<String>) {
        self.command = Some(RegisterEntry::new(command, RegisterKind::Charwise));
    }

    fn write_direct(&mut self, reg: RegisterName, entry: RegisterEntry) {
        match reg {
            RegisterName::Unnamed => self.unnamed = Some(entry),
            RegisterName::Yank => self.yank = Some(entry),
            RegisterName::Numbered(n) => {
                if let Some(idx) = n.checked_sub(1).map(usize::from)
                    && let Some(slot) = self.numbered.get_mut(idx)
                {
                    *slot = Some(entry);
                }
            }
            RegisterName::SmallDelete => self.small_delete = Some(entry),
            RegisterName::Named(c) | RegisterName::NamedAppend(c) => {
                self.named.insert(c.to_ascii_lowercase(), entry);
            }
            RegisterName::BlackHole => {}
            RegisterName::Search => self.search = Some(entry),
            RegisterName::Command => self.command = Some(entry),
        }
    }

    fn append_named(&mut self, reg: char, incoming: RegisterEntry) -> RegisterEntry {
        let key = reg.to_ascii_lowercase();
        let entry = self
            .named
            .entry(key)
            .or_insert_with(|| RegisterEntry::new(String::new(), incoming.kind));
        if (entry.kind == RegisterKind::Linewise || incoming.kind == RegisterKind::Linewise)
            && !entry.text.is_empty()
            && !entry.text.ends_with('\n')
        {
            entry.text.push('\n');
        }
        entry.text.push_str(&incoming.text);
        if incoming.kind == RegisterKind::Linewise {
            entry.kind = RegisterKind::Linewise;
        }
        entry.clone()
    }

    fn push_numbered_ring(&mut self, entry: RegisterEntry) {
        for idx in (1..self.numbered.len()).rev() {
            self.numbered[idx] = self.numbered[idx - 1].take();
        }
        self.numbered[0] = Some(entry);
    }
}

/// A cross-file global mark location (`A`–`Z`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalMark {
    /// Target file path.
    pub file_path: PathBuf,
    /// UTF-8 byte offset within the target buffer.
    pub byte_offset: usize,
}

/// Storage for buffer-local (`a`–`z`) and workspace-global (`A`–`Z`) Vim marks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MarkStore {
    local: BTreeMap<char, usize>,
    global: BTreeMap<char, GlobalMark>,
}

impl MarkStore {
    /// Creates an empty [`MarkStore`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a buffer-local mark (`'a'..='z'`). Returns `false` if `mark` is out of range.
    pub fn set_local(&mut self, mark: char, byte_offset: usize) -> bool {
        if !mark.is_ascii_lowercase() {
            return false;
        }
        self.local.insert(mark, byte_offset);
        true
    }

    /// Looks up a buffer-local mark (`'a'..='z'`).
    #[must_use]
    pub fn local(&self, mark: char) -> Option<usize> {
        self.local.get(&mark).copied()
    }

    /// Sets a global mark (`'A'..='Z'`). Returns `false` if `mark` is out of range.
    pub fn set_global(
        &mut self,
        mark: char,
        file_path: impl Into<PathBuf>,
        byte_offset: usize,
    ) -> bool {
        if !mark.is_ascii_uppercase() {
            return false;
        }
        self.global.insert(
            mark,
            GlobalMark {
                file_path: file_path.into(),
                byte_offset,
            },
        );
        true
    }

    /// Looks up a global mark (`'A'..='Z'`).
    #[must_use]
    pub fn global(&self, mark: char) -> Option<&GlobalMark> {
        self.global.get(&mark)
    }

    /// Deletes either a local (`a`–`z`) or global (`A`–`Z`) mark. Returns `true` if it existed.
    pub fn delete(&mut self, mark: char) -> bool {
        if mark.is_ascii_lowercase() {
            self.local.remove(&mark).is_some()
        } else if mark.is_ascii_uppercase() {
            self.global.remove(&mark).is_some()
        } else {
            false
        }
    }

    /// Clears all buffer-local marks (`a`–`z`).
    pub fn clear_local(&mut self) {
        self.local.clear();
    }
}

/// A recorded navigation position in [`JumpList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JumpEntry {
    /// Optional file path (`None` for unnamed or current buffer).
    pub file_path: Option<PathBuf>,
    /// UTF-8 byte offset within the buffer.
    pub byte_offset: usize,
}

impl JumpEntry {
    /// Creates a buffer-local jump entry at `byte_offset`.
    #[must_use]
    pub const fn in_current_buffer(byte_offset: usize) -> Self {
        Self {
            file_path: None,
            byte_offset,
        }
    }

    /// Creates a file-qualified jump entry.
    #[must_use]
    pub fn in_file(file_path: impl Into<PathBuf>, byte_offset: usize) -> Self {
        Self {
            file_path: Some(file_path.into()),
            byte_offset,
        }
    }
}

/// Vim jump history supporting `<C-o>` ([`Self::back`]) and `<C-i>` ([`Self::forward`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JumpList {
    entries: Vec<JumpEntry>,
    cursor: usize,
}

impl JumpList {
    /// Creates an empty [`JumpList`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a new jump origin, discarding any forward entries beyond the current cursor.
    pub fn push(&mut self, entry: JumpEntry) {
        if self.cursor < self.entries.len() {
            self.entries.truncate(self.cursor);
        }
        if self.entries.last() == Some(&entry) {
            self.cursor = self.entries.len();
            return;
        }
        self.entries.push(entry);
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            let overflow = self.entries.len() - MAX_HISTORY_ENTRIES;
            self.entries.drain(0..overflow);
        }
        self.cursor = self.entries.len();
    }

    /// Steps backward in the jump list (`<C-o>`), saving `current` when leaving the newest head.
    pub fn back(&mut self, current: JumpEntry) -> Option<&JumpEntry> {
        if self.cursor == 0 {
            return None;
        }
        if self.cursor == self.entries.len() && self.entries.last() != Some(&current) {
            self.entries.push(current);
            if self.entries.len() > MAX_HISTORY_ENTRIES {
                self.entries.remove(0);
                self.cursor = self.cursor.saturating_sub(1);
            }
        }
        self.cursor = self.cursor.saturating_sub(1);
        self.entries.get(self.cursor)
    }

    /// Steps forward in the jump list (`<C-i>`).
    pub fn forward(&mut self) -> Option<&JumpEntry> {
        if self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor)
    }

    /// Returns the number of stored jump entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no jumps have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Exposes the underlying jump entries in chronological order.
    #[must_use]
    pub fn entries(&self) -> &[JumpEntry] {
        &self.entries
    }
}

/// Vim buffer edit history supporting `g;` ([`Self::older`]) and `g,` ([`Self::newer`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangeList {
    entries: Vec<usize>,
    cursor: usize,
}

impl ChangeList {
    /// Creates an empty [`ChangeList`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the byte offset of a buffer modification and resets navigation to the latest edit.
    pub fn record(&mut self, byte_offset: usize) {
        if self.entries.last() != Some(&byte_offset) {
            self.entries.push(byte_offset);
            if self.entries.len() > MAX_HISTORY_ENTRIES {
                let overflow = self.entries.len() - MAX_HISTORY_ENTRIES;
                self.entries.drain(0..overflow);
            }
        }
        self.cursor = self.entries.len();
    }

    /// Moves to the next older change offset (`g;`).
    pub fn older(&mut self) -> Option<usize> {
        if self.entries.is_empty() || self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.entries.get(self.cursor).copied()
    }

    /// Moves to the next newer change offset (`g,`).
    pub fn newer(&mut self) -> Option<usize> {
        if self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor).copied()
    }

    /// Returns the number of recorded change locations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no edits have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Storage and recorder for Vim keyboard macros (`q<reg>` / `@<reg>` / `@@`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MacroBank {
    macros: BTreeMap<char, Vec<KeyChord>>,
    recording_target: Option<(char, bool)>,
    recording_buffer: Vec<KeyChord>,
    last_executed: Option<char>,
}

impl MacroBank {
    /// Creates an empty [`MacroBank`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Begins recording keystrokes into register `reg` (`a`–`z` overwrite, `A`–`Z` append).
    ///
    /// Returns `false` if `reg` is not an ASCII letter or a recording is already active.
    pub fn start_recording(&mut self, reg: char) -> bool {
        if self.recording_target.is_some() || !reg.is_ascii_alphabetic() {
            return false;
        }
        let append = reg.is_ascii_uppercase();
        self.recording_target = Some((reg.to_ascii_lowercase(), append));
        self.recording_buffer.clear();
        true
    }

    /// Returns the active recording register (lowercase), if recording is in progress.
    #[must_use]
    pub fn recording_register(&self) -> Option<char> {
        self.recording_target.map(|(reg, _)| reg)
    }

    /// Appends a [`KeyChord`] to the active macro recording buffer (no-op if not recording).
    pub fn record_key(&mut self, chord: KeyChord) {
        if self.recording_target.is_some() {
            self.recording_buffer.push(chord);
        }
    }

    /// Finishes the active macro recording, saving it to the bank and returning `(reg, keys)`.
    pub fn stop_recording(&mut self) -> Option<(char, Vec<KeyChord>)> {
        let (reg, append) = self.recording_target.take()?;
        let recorded = std::mem::take(&mut self.recording_buffer);
        if append {
            let slot = self.macros.entry(reg).or_default();
            slot.extend(recorded.iter().copied());
            Some((reg, slot.clone()))
        } else {
            self.macros.insert(reg, recorded.clone());
            Some((reg, recorded))
        }
    }

    /// Retrieves the stored key sequence for register `reg` (`a`–`z`, case-insensitive).
    #[must_use]
    pub fn get_macro(&self, reg: char) -> Option<&[KeyChord]> {
        let key = reg.to_ascii_lowercase();
        self.macros.get(&key).map(Vec::as_slice)
    }

    /// Marks `reg` as the most recently executed macro (for `@@` repeat).
    pub fn mark_executed(&mut self, reg: char) {
        if reg.is_ascii_alphabetic() {
            self.last_executed = Some(reg.to_ascii_lowercase());
        }
    }

    /// Returns the register of the most recently executed macro (`@@`), if any.
    #[must_use]
    pub const fn last_executed(&self) -> Option<char> {
        self.last_executed
    }
}
