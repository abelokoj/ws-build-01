//! Native Vim/Neovim finite-state machine (`ModalEngine`) with semantic `.` dot-repeat.
//!
//! Processes [`KeyChord`] events across Normal, Insert, Visual (char/line/block), Select,
//! Replace, VirtualReplace, OperatorPending, CommandLine, and Terminal modes, executing
//! composable `operator + motion` and `operator + text-object` edits directly against
//! [`ecclesia_text::Rope`].

use std::borrow::Cow;
use std::ops::Range;

use ecclesia_text::Rope;
use serde::{Deserialize, Serialize};

use crate::lazyvim::{UiToggle, WhichKeyTree};
use crate::mode::{Key, KeyChord, VimMode};
use crate::motion::{
    Motion, TextObjectDirection, TextObjectKind, TextObjectScope, clamp_char_boundary,
    clamp_normal_cursor, line_byte_bounds, line_content_bounds, next_char_boundary,
    prev_char_boundary, resolve_motion, resolve_text_object, try_resolve_motion,
};
use crate::registers::{
    ChangeList, JumpEntry, JumpList, MacroBank, MarkStore, RegisterBank, RegisterEntry,
    RegisterKind, RegisterName,
};

/// Cardinal direction for split pane navigation (`<C-h/j/k/l>` and `<C-w> h/j/k/l`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Direction {
    /// Move focus to the split on the left (`h`).
    Left,
    /// Move focus to the split below (`j`).
    Down,
    /// Move focus to the split above (`k`).
    Up,
    /// Move focus to the split on the right (`l`).
    Right,
}

/// Viewport scroll command emitted by `zz`/`zt`/`zb`/`<C-d>`/`<C-u>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ViewportScroll {
    /// Center cursor line vertically (`zz`).
    Center,
    /// Scroll cursor line to top (`zt`).
    Top,
    /// Scroll cursor line to bottom (`zb`).
    Bottom,
    /// Scroll half a viewport down (`<C-d>`).
    HalfPageDown,
    /// Scroll half a viewport up (`<C-u>`).
    HalfPageUp,
}

/// LazyVim v14/v15+ high-level action emitted by `<leader>`, `g*`, and bracket key sequences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LazyVimAction {
    /// Fuzzy find files (`<leader><space>`, `<leader>ff`).
    FindFiles,
    /// Open recent files picker (`<leader>fr`).
    RecentFiles,
    /// Switch open buffer (`<leader>,`, `<leader>fb`).
    SwitchBuffer,
    /// Switch to alternate buffer (`<leader>bb`).
    AlternateBuffer,
    /// Close current buffer (`<leader>bd`).
    DeleteBuffer,
    /// Live workspace grep (`<leader>/`, `<leader>sg`).
    LiveGrep,
    /// Jump to document/workspace symbol (`<leader>ss`).
    GotoSymbol,
    /// Search TODO/FIXME annotations (`<leader>st`).
    SearchTodos,
    /// Toggle file explorer (`<leader>e`, `<leader>fe`).
    FileExplorer,
    /// Open `oil.nvim`-style editable directory buffer (`-`).
    OilDirectory,
    /// Open LazyGit view (`<leader>gg`).
    LazyGit,
    /// Open Git status picker (`<leader>gs`).
    GitStatus,
    /// Trigger LSP code action (`<leader>ca`).
    CodeAction,
    /// Trigger LSP format document (`<leader>cf`).
    FormatDocument,
    /// Trigger LSP symbol rename (`<leader>cr`).
    RenameSymbol,
    /// Open diagnostics panel (`<leader>xx`).
    Diagnostics,
    /// Jump to LSP definition (`gd`).
    GotoDefinition,
    /// Show LSP references (`gr`).
    GotoReferences,
    /// Show LSP hover documentation (`K`).
    HoverDocs,
    /// Jump to next diagnostic (`]d`).
    NextDiagnostic,
    /// Jump to previous diagnostic (`[d`).
    PrevDiagnostic,
    /// Jump to next TODO comment (`]t`).
    NextTodo,
    /// Jump to previous TODO comment (`[t`).
    PrevTodo,
    /// Toggle a LazyVim `<leader>u*` UI setting.
    ToggleUi(UiToggle),
    /// Window management command (`<C-w>` / `<leader>w` + key).
    WindowCommand(char),
    /// Quit all windows (`<leader>qq`).
    QuitAll,
    /// Jump to a Harpoon pinned slot `1..=9` (`<leader>1`..`<leader>9`).
    HarpoonJump(u8),
    /// Any other registered `<leader>` key chord sequence.
    LeaderChord(String),
}

/// Composable Vim editing operator accepted in Normal, OperatorPending, and Visual modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operator {
    /// Delete range into register (`d`).
    Delete,
    /// Delete range into register and enter Insert mode (`c`).
    Change,
    /// Copy range into register without modifying buffer (`y`).
    Yank,
    /// Shift lines right (`>`).
    Indent,
    /// Shift lines left (`<`).
    Outdent,
    /// Convert characters to lowercase (`gu`).
    Lowercase,
    /// Convert characters to uppercase (`gU`).
    Uppercase,
    /// Invert character case (`g~`).
    ToggleCase,
    /// Toggle line comments (`gc`).
    Comment,
}

/// Multi-key prefix currently awaiting completion inside [`PendingState`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PrefixState {
    /// No active prefix.
    #[default]
    None,
    /// `"` pressed, awaiting a register designator character.
    Register,
    /// `f`/`F`/`t`/`T` pressed, awaiting a target character.
    FindChar {
        /// `true` for `f`/`t`, `false` for `F`/`T`.
        forward: bool,
        /// `true` for `t`/`T`, `false` for `f`/`F`.
        till: bool,
    },
    /// `g` pressed in Normal, Visual, or OperatorPending mode.
    G,
    /// `z` pressed in Normal mode.
    Z,
    /// `<C-w>` pressed in Normal mode.
    Window,
    /// `i`/`a` pressed in OperatorPending or Visual mode, awaiting optional `n`/`l` and object kind.
    TextObject {
        /// Inner (`i`) or Around (`a`).
        scope: TextObjectScope,
        /// Optional `mini.ai` direction modifier (`n` = Next, `l` = Last).
        direction: Option<TextObjectDirection>,
    },
    /// `]` pressed in Normal mode.
    BracketNext,
    /// `[` pressed in Normal mode.
    BracketPrev,
    /// `<leader>` (Space) pressed in Normal mode with accumulated suffix tokens.
    Leader(String),
    /// `m` pressed, awaiting a mark character (`a`–`z` / `A`–`Z`).
    MarkSet,
    /// `'` (linewise) or `` ` `` (charwise) pressed, awaiting a mark character.
    MarkJump {
        /// `true` for `'`, `false` for `` ` ``.
        linewise: bool,
    },
    /// `q` pressed, awaiting macro register character.
    MacroRecord,
    /// `@` pressed, awaiting macro register character (or `@` for last executed).
    MacroPlay,
    /// `r` pressed, awaiting replacement character.
    ReplaceChar,
}

/// Pending multi-key command accumulator held by [`ModalEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PendingState {
    /// Leading count before an operator (e.g. `3` in `3dw`).
    pub count1: Option<usize>,
    /// Explicit register prefix (e.g. `"a`).
    pub register: Option<RegisterName>,
    /// Active operator awaiting a motion or text object.
    pub operator: Option<Operator>,
    /// Secondary count after an operator (e.g. `2` in `d2w`).
    pub count2: Option<usize>,
    /// Active multi-key prefix.
    pub prefix: PrefixState,
}

impl PendingState {
    /// Resets all pending fields back to empty.
    pub fn clear(&mut self) {
        self.count1 = None;
        self.register = None;
        self.operator = None;
        self.count2 = None;
        self.prefix = PrefixState::None;
    }

    /// Computes the combined repeat count (`count1 * count2`, minimum `1`).
    #[must_use]
    pub fn effective_count(&self) -> usize {
        self.count1
            .unwrap_or(1)
            .saturating_mul(self.count2.unwrap_or(1))
            .max(1)
    }

    /// Returns `true` when no counts, register, operator, or prefix are active.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count1.is_none()
            && self.register.is_none()
            && self.operator.is_none()
            && self.count2.is_none()
            && self.prefix == PrefixState::None
    }

    fn push_digit(&mut self, digit: usize) {
        let slot = if self.operator.is_some() {
            &mut self.count2
        } else {
            &mut self.count1
        };
        let next = slot.unwrap_or(0).saturating_mul(10).saturating_add(digit);
        *slot = Some(next.min(100_000));
    }
}

/// How an insert session was entered (used by semantic `.` dot-repeat).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InsertEntry {
    /// Insert before cursor (`i`).
    BeforeCursor,
    /// Insert after cursor (`a`).
    AfterCursor,
    /// Insert at first non-blank of line (`I`).
    LineFirstNonBlank,
    /// Append at end of line (`A`).
    LineEnd,
    /// Open a new line below (`o`).
    OpenBelow,
    /// Open a new line above (`O`).
    OpenAbove,
}

/// Semantic record of the last buffer-modifying edit for rock-solid `.` dot-repeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatableAction {
    /// `operator + motion` (e.g. `dw`, `cw` + text, `>j`).
    OperatorMotion {
        /// Applied operator.
        operator: Operator,
        /// Target motion.
        motion: Motion,
        /// Repeat count.
        count: usize,
        /// Optional register.
        register: Option<RegisterName>,
        /// Text typed if `operator == Operator::Change`.
        inserted_text: String,
    },
    /// Doubled linewise operator (e.g. `dd`, `cc` + text, `>>`, `gcc`).
    OperatorLine {
        /// Applied operator.
        operator: Operator,
        /// Number of lines affected.
        count: usize,
        /// Optional register.
        register: Option<RegisterName>,
        /// Text typed if `operator == Operator::Change`.
        inserted_text: String,
    },
    /// `operator + text-object` (e.g. `ciw` + text, `di"`, `da(`, `cie` + text).
    OperatorTextObject {
        /// Applied operator.
        operator: Operator,
        /// Text object kind.
        kind: TextObjectKind,
        /// Inner or around scope.
        scope: TextObjectScope,
        /// Current / Next / Last direction.
        direction: TextObjectDirection,
        /// Optional register.
        register: Option<RegisterName>,
        /// Text typed if `operator == Operator::Change`.
        inserted_text: String,
    },
    /// Inline character deletion (`x` / `X`).
    DeleteChars {
        /// Number of characters deleted.
        count: usize,
        /// `true` for `X` (backward), `false` for `x` (forward).
        backward: bool,
        /// Optional register.
        register: Option<RegisterName>,
    },
    /// Single-character overwrite (`r<ch>`).
    ReplaceChar {
        /// Replacement character.
        ch: char,
        /// Repeat count.
        count: usize,
    },
    /// Insert session (`i`, `a`, `I`, `A`, `o`, `O`) and its typed payload.
    InsertText {
        /// How insert mode was entered.
        entry: InsertEntry,
        /// Text typed before exiting Insert mode.
        text: String,
    },
    /// Register paste (`p` / `P`).
    Paste {
        /// `true` for `P` (before/above), `false` for `p` (after/below).
        before: bool,
        /// Optional register.
        register: Option<RegisterName>,
        /// Repeat count.
        count: usize,
    },
    /// Line join (`J`).
    JoinLines {
        /// Number of lines joined.
        count: usize,
    },
    /// Character case toggle (`~`).
    ToggleCharCase {
        /// Number of characters toggled.
        count: usize,
    },
}

/// Effect emitted by [`ModalEngine::handle_key`] to notify the editor host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModalEffect {
    /// Key was consumed (e.g. prefix accumulated) or had no observable effect.
    Noop,
    /// Active [`VimMode`] changed.
    ModeChanged {
        /// Previous mode.
        from: VimMode,
        /// New mode.
        to: VimMode,
    },
    /// Buffer text inside [`ecclesia_text::Rope`] was modified.
    BufferEdited {
        /// Updated cursor UTF-8 byte offset (guaranteed valid char boundary).
        cursor_byte: usize,
        /// Starting byte offset of the edit.
        range_start: usize,
        /// Number of bytes removed.
        deleted_bytes: usize,
        /// Number of bytes inserted.
        inserted_bytes: usize,
    },
    /// Cursor moved without modifying buffer text.
    CursorMoved {
        /// Updated cursor UTF-8 byte offset.
        byte_offset: usize,
    },
    /// Open command line / search prompt with leading prompt character (`:`, `/`, `?`).
    OpenCommandLine(char),
    /// Trigger a LazyVim v14/v15+ host command or UI overlay.
    TriggerLazyVim(LazyVimAction),
    /// Navigate focus to an adjacent split pane (`<C-h/j/k/l>`, `<C-w> h/j/k/l`).
    SplitNavigate(Direction),
    /// Request host undo (`u`).
    UndoRequested,
    /// Request host redo (`<C-r>`).
    RedoRequested,
    /// Repeat last search (`n` / `N`).
    SearchNext {
        /// `true` for `N` (reverse direction), `false` for `n`.
        reverse: bool,
    },
    /// Request a viewport scroll adjustment.
    ViewportScroll(ViewportScroll),
    /// Request replay of a recorded macro (`@<reg>` / `@@`).
    MacroPlaybackRequested {
        /// Lowercase macro register name.
        register: char,
        /// Recorded key sequence to feed back into the engine.
        keys: Vec<KeyChord>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveInsertRecord {
    base: RepeatableAction,
    typed: String,
}

/// Native 10-mode Vim/Neovim modal finite-state machine.
#[derive(Debug, Clone)]
pub struct ModalEngine {
    mode: VimMode,
    cursor_byte: usize,
    visual_anchor: Option<usize>,
    pending: PendingState,
    registers: RegisterBank,
    marks: MarkStore,
    jumps: JumpList,
    changes: ChangeList,
    macros: MacroBank,
    last_find: Option<(char, bool, bool)>,
    last_action: Option<RepeatableAction>,
    active_insert: Option<ActiveInsertRecord>,
    indent_width: usize,
    comment_prefix: String,
    which_key: WhichKeyTree,
}

impl Default for ModalEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ModalEngine {
    /// Creates a new [`ModalEngine`] initialized in [`VimMode::Normal`] at byte offset `0`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mode: VimMode::Normal,
            cursor_byte: 0,
            visual_anchor: None,
            pending: PendingState::default(),
            registers: RegisterBank::new(),
            marks: MarkStore::new(),
            jumps: JumpList::new(),
            changes: ChangeList::new(),
            macros: MacroBank::new(),
            last_find: None,
            last_action: None,
            active_insert: None,
            indent_width: 4,
            comment_prefix: "// ".to_owned(),
            which_key: WhichKeyTree::lazyvim_default(),
        }
    }

    /// Returns the active [`VimMode`].
    #[must_use]
    pub const fn mode(&self) -> VimMode {
        self.mode
    }

    /// Directly sets the active [`VimMode`], clearing pending state.
    pub fn set_mode(&mut self, mode: VimMode) {
        self.mode = mode;
        self.pending.clear();
        if !mode.is_visual() && mode != VimMode::Select {
            self.visual_anchor = None;
        }
    }

    /// Returns the current cursor UTF-8 byte offset.
    #[must_use]
    pub const fn cursor_byte(&self) -> usize {
        self.cursor_byte
    }

    /// Moves the cursor to `byte_offset`, clamped to a valid UTF-8 boundary in `rope`.
    pub fn set_cursor_byte(&mut self, byte_offset: usize, rope: &Rope) {
        self.cursor_byte = clamp_char_boundary(rope, byte_offset);
    }

    /// Returns the active visual selection byte range over `rope`, if in a visual mode.
    #[must_use]
    pub fn visual_selection(&self, rope: &Rope) -> Option<Range<usize>> {
        let anchor = clamp_char_boundary(rope, self.visual_anchor?);
        let cursor = clamp_char_boundary(rope, self.cursor_byte);
        let lo = anchor.min(cursor);
        let hi = anchor.max(cursor);

        match self.mode {
            VimMode::VisualLine => {
                let start_line = rope.byte_to_line(lo);
                let end_line = rope.byte_to_line(hi);
                let start = line_byte_bounds(rope, start_line).start;
                let end = line_byte_bounds(rope, end_line).end;
                Some(start..end)
            }
            VimMode::VisualChar | VimMode::VisualBlock | VimMode::Select => {
                let end = if hi < rope.len_bytes() {
                    next_char_boundary(rope, hi)
                } else {
                    hi
                };
                Some(lo..end)
            }
            _ => None,
        }
    }

    /// Returns the current [`PendingState`].
    #[must_use]
    pub const fn pending(&self) -> &PendingState {
        &self.pending
    }

    /// Immutable access to the [`RegisterBank`].
    #[must_use]
    pub const fn registers(&self) -> &RegisterBank {
        &self.registers
    }

    /// Mutable access to the [`RegisterBank`].
    pub fn registers_mut(&mut self) -> &mut RegisterBank {
        &mut self.registers
    }

    /// Immutable access to the [`MarkStore`].
    #[must_use]
    pub const fn marks(&self) -> &MarkStore {
        &self.marks
    }

    /// Mutable access to the [`MarkStore`].
    pub fn marks_mut(&mut self) -> &mut MarkStore {
        &mut self.marks
    }

    /// Immutable access to the [`JumpList`].
    #[must_use]
    pub const fn jumps(&self) -> &JumpList {
        &self.jumps
    }

    /// Mutable access to the [`JumpList`].
    pub fn jumps_mut(&mut self) -> &mut JumpList {
        &mut self.jumps
    }

    /// Immutable access to the [`ChangeList`].
    #[must_use]
    pub const fn changes(&self) -> &ChangeList {
        &self.changes
    }

    /// Immutable access to the [`MacroBank`].
    #[must_use]
    pub const fn macros(&self) -> &MacroBank {
        &self.macros
    }

    /// Mutable access to the [`MacroBank`].
    pub fn macros_mut(&mut self) -> &mut MacroBank {
        &mut self.macros
    }

    /// Returns the last recorded [`RepeatableAction`] for `.` dot-repeat.
    #[must_use]
    pub const fn last_action(&self) -> Option<&RepeatableAction> {
        self.last_action.as_ref()
    }

    /// Configures the number of spaces inserted/removed by `>` and `<` (minimum 1).
    pub fn set_indent_width(&mut self, width: usize) {
        self.indent_width = width.max(1);
    }

    /// Configures the line comment token used by `gc` / `gcc` (e.g. `"// "` or `"# "`).
    pub fn set_comment_prefix(&mut self, prefix: impl Into<String>) {
        self.comment_prefix = prefix.into();
    }

    /// Processes a sequence of [`KeyChord`]s and collects all emitted [`ModalEffect`]s.
    pub fn feed_keys(&mut self, rope: &mut Rope, keys: &[KeyChord]) -> Vec<ModalEffect> {
        let mut effects = Vec::with_capacity(keys.len());
        for &chord in keys {
            effects.push(self.handle_key(rope, chord));
        }
        effects
    }

    /// Replays the macro stored in register `reg` directly against `rope`.
    pub fn replay_macro(&mut self, rope: &mut Rope, reg: char) -> Vec<ModalEffect> {
        let Some(keys) = self.macros.get_macro(reg).map(<[KeyChord]>::to_vec) else {
            return Vec::new();
        };
        self.macros.mark_executed(reg);
        self.feed_keys(rope, &keys)
    }

    /// Processes a single [`KeyChord`] against `rope`, mutating the buffer and FSM state as needed.
    pub fn handle_key(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        self.cursor_byte = clamp_char_boundary(rope, self.cursor_byte);

        // Stop macro recording on bare `q` in Normal mode without recording the stopping `q`.
        let is_stopping_macro = self.mode == VimMode::Normal
            && self.pending.is_empty()
            && self.macros.recording_register().is_some()
            && chord.is_unmodified()
            && chord.key == Key::Char('q');

        if is_stopping_macro {
            let _ = self.macros.stop_recording();
            return ModalEffect::Noop;
        }
        if self.macros.recording_register().is_some() {
            self.macros.record_key(chord);
        }

        // Global directional split navigation (<C-h/j/k/l>).
        if let Some(dir) = ctrl_direction(chord) {
            self.pending.clear();
            return ModalEffect::SplitNavigate(dir);
        }

        let effect = match self.mode {
            VimMode::Normal => self.handle_normal(rope, chord),
            VimMode::Insert | VimMode::Replace | VimMode::VirtualReplace => {
                self.handle_insert_like(rope, chord)
            }
            VimMode::VisualChar | VimMode::VisualLine | VimMode::VisualBlock => {
                self.handle_visual(rope, chord)
            }
            VimMode::Select => self.handle_select(rope, chord),
            VimMode::OperatorPending => self.handle_operator_pending(rope, chord),
            VimMode::CommandLine => self.handle_command_line(chord),
            VimMode::Terminal => self.handle_terminal(chord),
        };

        // Guarantee cursor invariant after every single keystroke.
        self.cursor_byte = clamp_char_boundary(rope, self.cursor_byte);
        effect
    }

    fn transition_mode(&mut self, to: VimMode) -> ModalEffect {
        let from = self.mode;
        self.mode = to;
        if !to.is_visual() && to != VimMode::Select {
            self.visual_anchor = None;
        }
        if from == to {
            ModalEffect::Noop
        } else {
            ModalEffect::ModeChanged { from, to }
        }
    }

    fn handle_command_line(&mut self, chord: KeyChord) -> ModalEffect {
        if matches!(chord.key, Key::Escape | Key::Enter) || chord.ctrl_ascii_lower() == Some('c') {
            self.pending.clear();
            self.transition_mode(VimMode::Normal)
        } else {
            ModalEffect::Noop
        }
    }

    fn handle_terminal(&mut self, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape || chord.ctrl_ascii_lower() == Some('\\') {
            self.pending.clear();
            self.transition_mode(VimMode::Normal)
        } else {
            ModalEffect::Noop
        }
    }

    fn handle_insert_like(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape
            || chord.ctrl_ascii_lower() == Some('[')
            || chord.ctrl_ascii_lower() == Some('c')
        {
            self.finalize_active_insert();
            // Vim steps back one char on the line when leaving Insert mode.
            let line_start = line_byte_bounds(rope, rope.byte_to_line(self.cursor_byte)).start;
            if self.cursor_byte > line_start {
                self.cursor_byte = prev_char_boundary(rope, self.cursor_byte);
            }
            self.cursor_byte = clamp_normal_cursor(rope, self.cursor_byte);
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        }

        match chord.key {
            Key::Backspace if chord.is_unmodified() => {
                if self.cursor_byte == 0 {
                    return ModalEffect::Noop;
                }
                let prev = prev_char_boundary(rope, self.cursor_byte);
                let deleted = self.cursor_byte - prev;
                rope.delete(prev..self.cursor_byte);
                self.cursor_byte = prev;
                self.changes.record(prev);
                if let Some(rec) = &mut self.active_insert {
                    rec.typed.pop();
                }
                ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: prev,
                    deleted_bytes: deleted,
                    inserted_bytes: 0,
                }
            }
            Key::Delete if chord.is_unmodified() => {
                if self.cursor_byte >= rope.len_bytes() {
                    return ModalEffect::Noop;
                }
                let next = next_char_boundary(rope, self.cursor_byte);
                let deleted = next - self.cursor_byte;
                rope.delete(self.cursor_byte..next);
                self.changes.record(self.cursor_byte);
                ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: self.cursor_byte,
                    deleted_bytes: deleted,
                    inserted_bytes: 0,
                }
            }
            Key::Enter if chord.is_unmodified() => self.insert_str_at_cursor(rope, "\n"),
            Key::Tab if chord.is_unmodified() => self.insert_str_at_cursor(rope, "\t"),
            Key::Left if chord.is_unmodified() => {
                self.cursor_byte = resolve_motion(rope, self.cursor_byte, Motion::Left, 1);
                ModalEffect::CursorMoved {
                    byte_offset: self.cursor_byte,
                }
            }
            Key::Right if chord.is_unmodified() => {
                let line = rope.byte_to_line(self.cursor_byte);
                let content_end = line_content_bounds(rope, line).end;
                if self.cursor_byte < content_end {
                    self.cursor_byte = next_char_boundary(rope, self.cursor_byte).min(content_end);
                }
                ModalEffect::CursorMoved {
                    byte_offset: self.cursor_byte,
                }
            }
            Key::Up if chord.is_unmodified() => {
                self.cursor_byte = resolve_motion(rope, self.cursor_byte, Motion::Up, 1);
                ModalEffect::CursorMoved {
                    byte_offset: self.cursor_byte,
                }
            }
            Key::Down if chord.is_unmodified() => {
                self.cursor_byte = resolve_motion(rope, self.cursor_byte, Motion::Down, 1);
                ModalEffect::CursorMoved {
                    byte_offset: self.cursor_byte,
                }
            }
            Key::Char(ch) if chord.is_unmodified() => {
                let mut buf = [0_u8; 4];
                let s = ch.encode_utf8(&mut buf);
                if matches!(self.mode, VimMode::Replace | VimMode::VirtualReplace) {
                    self.overwrite_str_at_cursor(rope, s)
                } else {
                    self.insert_str_at_cursor(rope, s)
                }
            }
            _ => ModalEffect::Noop,
        }
    }

    fn insert_str_at_cursor(&mut self, rope: &mut Rope, text: &str) -> ModalEffect {
        let start = self.cursor_byte;
        rope.insert(start, text);
        self.cursor_byte = start + text.len();
        self.changes.record(start);
        if let Some(rec) = &mut self.active_insert {
            rec.typed.push_str(text);
        }
        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes: 0,
            inserted_bytes: text.len(),
        }
    }

    fn overwrite_str_at_cursor(&mut self, rope: &mut Rope, text: &str) -> ModalEffect {
        let start = self.cursor_byte;
        let line = rope.byte_to_line(start);
        let content_end = line_content_bounds(rope, line).end;
        let end = if start < content_end {
            next_char_boundary(rope, start).min(content_end)
        } else {
            start
        };
        let deleted = end - start;
        rope.replace(start..end, text);
        self.cursor_byte = start + text.len();
        self.changes.record(start);
        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes: deleted,
            inserted_bytes: text.len(),
        }
    }

    fn finalize_active_insert(&mut self) {
        let Some(ActiveInsertRecord { mut base, typed }) = self.active_insert.take() else {
            return;
        };
        match &mut base {
            RepeatableAction::OperatorMotion { inserted_text, .. }
            | RepeatableAction::OperatorLine { inserted_text, .. }
            | RepeatableAction::OperatorTextObject { inserted_text, .. } => {
                *inserted_text = typed;
            }
            RepeatableAction::InsertText { text, .. } => {
                *text = typed;
            }
            _ => {}
        }
        self.last_action = Some(base);
    }

    fn handle_normal(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape || chord.ctrl_ascii_lower() == Some('c') {
            self.pending.clear();
            return ModalEffect::Noop;
        }

        // Dispatch active multi-key prefixes first.
        if self.pending.prefix != PrefixState::None {
            return self.handle_normal_prefix(rope, chord);
        }

        // Control chords in Normal mode.
        if let Some(ctrl_ch) = chord.ctrl_ascii_lower() {
            return match ctrl_ch {
                'w' => {
                    self.pending.prefix = PrefixState::Window;
                    ModalEffect::Noop
                }
                'v' => {
                    self.pending.clear();
                    self.visual_anchor = Some(self.cursor_byte);
                    self.transition_mode(VimMode::VisualBlock)
                }
                'r' => {
                    self.pending.clear();
                    ModalEffect::RedoRequested
                }
                'o' => {
                    self.pending.clear();
                    let cur = JumpEntry::in_current_buffer(self.cursor_byte);
                    if let Some(entry) = self.jumps.back(cur) {
                        self.cursor_byte = clamp_normal_cursor(rope, entry.byte_offset);
                        ModalEffect::CursorMoved {
                            byte_offset: self.cursor_byte,
                        }
                    } else {
                        ModalEffect::Noop
                    }
                }
                'i' => {
                    self.pending.clear();
                    if let Some(entry) = self.jumps.forward() {
                        self.cursor_byte = clamp_normal_cursor(rope, entry.byte_offset);
                        ModalEffect::CursorMoved {
                            byte_offset: self.cursor_byte,
                        }
                    } else {
                        ModalEffect::Noop
                    }
                }
                'd' => {
                    self.pending.clear();
                    ModalEffect::ViewportScroll(ViewportScroll::HalfPageDown)
                }
                'u' => {
                    self.pending.clear();
                    ModalEffect::ViewportScroll(ViewportScroll::HalfPageUp)
                }
                _ => ModalEffect::Noop,
            };
        }

        if !chord.is_unmodified() {
            return ModalEffect::Noop;
        }

        match chord.key {
            Key::Left => self.apply_normal_motion(rope, Motion::Left),
            Key::Right => self.apply_normal_motion(rope, Motion::Right),
            Key::Up => self.apply_normal_motion(rope, Motion::Up),
            Key::Down => self.apply_normal_motion(rope, Motion::Down),
            Key::Home => self.apply_normal_motion(rope, Motion::LineStart),
            Key::End => self.apply_normal_motion(rope, Motion::LineEnd),
            Key::Char(ch) => self.handle_normal_char(rope, ch),
            _ => ModalEffect::Noop,
        }
    }

    fn handle_normal_char(&mut self, rope: &mut Rope, ch: char) -> ModalEffect {
        // Count digits (`0` is LineStart unless a count is already accumulating).
        if ch.is_ascii_digit() && (ch != '0' || self.pending.count1.is_some()) {
            let digit = usize::from((ch as u8) - b'0');
            self.pending.push_digit(digit);
            return ModalEffect::Noop;
        }

        match ch {
            // Prefixes
            '"' => {
                self.pending.prefix = PrefixState::Register;
                ModalEffect::Noop
            }
            ' ' => {
                self.pending.prefix = PrefixState::Leader(String::new());
                ModalEffect::Noop
            }
            'g' => {
                self.pending.prefix = PrefixState::G;
                ModalEffect::Noop
            }
            'z' => {
                self.pending.prefix = PrefixState::Z;
                ModalEffect::Noop
            }
            ']' => {
                self.pending.prefix = PrefixState::BracketNext;
                ModalEffect::Noop
            }
            '[' => {
                self.pending.prefix = PrefixState::BracketPrev;
                ModalEffect::Noop
            }
            'm' => {
                self.pending.prefix = PrefixState::MarkSet;
                ModalEffect::Noop
            }
            '\'' => {
                self.pending.prefix = PrefixState::MarkJump { linewise: true };
                ModalEffect::Noop
            }
            '`' => {
                self.pending.prefix = PrefixState::MarkJump { linewise: false };
                ModalEffect::Noop
            }
            'q' => {
                self.pending.prefix = PrefixState::MacroRecord;
                ModalEffect::Noop
            }
            '@' => {
                self.pending.prefix = PrefixState::MacroPlay;
                ModalEffect::Noop
            }
            'r' => {
                self.pending.prefix = PrefixState::ReplaceChar;
                ModalEffect::Noop
            }
            'f' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: false,
                };
                ModalEffect::Noop
            }
            'F' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: false,
                };
                ModalEffect::Noop
            }
            't' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: true,
                };
                ModalEffect::Noop
            }
            'T' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: true,
                };
                ModalEffect::Noop
            }

            // Motions
            'h' => self.apply_normal_motion(rope, Motion::Left),
            'j' => self.apply_normal_motion(rope, Motion::Down),
            'k' => self.apply_normal_motion(rope, Motion::Up),
            'l' => self.apply_normal_motion(rope, Motion::Right),
            'w' => self.apply_normal_motion(rope, Motion::WordForward),
            'e' => self.apply_normal_motion(rope, Motion::WordEnd),
            'b' => self.apply_normal_motion(rope, Motion::WordBack),
            '0' => self.apply_normal_motion(rope, Motion::LineStart),
            '^' => self.apply_normal_motion(rope, Motion::FirstNonBlank),
            '$' => self.apply_normal_motion(rope, Motion::LineEnd),
            'G' => {
                self.jumps
                    .push(JumpEntry::in_current_buffer(self.cursor_byte));
                let explicit_line = self.pending.count1;
                self.pending.clear();
                let motion = match explicit_line {
                    Some(line_1based) => Motion::GotoLine(line_1based),
                    None => Motion::DocEnd,
                };
                let target = resolve_motion(rope, self.cursor_byte, motion, 1);
                self.cursor_byte = clamp_normal_cursor(rope, target);
                ModalEffect::CursorMoved {
                    byte_offset: self.cursor_byte,
                }
            }
            '%' => {
                self.jumps
                    .push(JumpEntry::in_current_buffer(self.cursor_byte));
                self.apply_normal_motion(rope, Motion::MatchingBracket)
            }
            ';' => {
                if let Some((target, forward, till)) = self.last_find {
                    self.apply_normal_motion(
                        rope,
                        Motion::FindChar {
                            ch: target,
                            forward,
                            till,
                        },
                    )
                } else {
                    self.pending.clear();
                    ModalEffect::Noop
                }
            }
            ',' => {
                if let Some((target, forward, till)) = self.last_find {
                    self.apply_normal_motion(
                        rope,
                        Motion::FindChar {
                            ch: target,
                            forward: !forward,
                            till,
                        },
                    )
                } else {
                    self.pending.clear();
                    ModalEffect::Noop
                }
            }

            // Operators entering OperatorPending
            'd' => self.begin_operator(Operator::Delete),
            'c' => self.begin_operator(Operator::Change),
            'y' => self.begin_operator(Operator::Yank),
            '>' => self.begin_operator(Operator::Indent),
            '<' => self.begin_operator(Operator::Outdent),

            // Operator shorthands
            'D' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_operator_motion(rope, Operator::Delete, Motion::LineEnd, count, reg)
            }
            'C' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_operator_motion(rope, Operator::Change, Motion::LineEnd, count, reg)
            }
            'Y' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_operator_motion(rope, Operator::Yank, Motion::LineEnd, count, reg)
            }
            'S' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_operator_lines(rope, Operator::Change, count, reg)
            }
            'x' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.delete_inline_chars(rope, count, false, reg)
            }
            'X' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.delete_inline_chars(rope, count, true, reg)
            }
            's' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_operator_motion(rope, Operator::Change, Motion::Right, count, reg)
            }
            '~' => {
                let count = self.pending.effective_count();
                self.pending.clear();
                self.toggle_inline_case(rope, count)
            }
            'J' => {
                let count = self.pending.effective_count();
                self.pending.clear();
                self.join_lines(rope, count)
            }

            // Paste
            'p' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_paste(rope, false, reg, count)
            }
            'P' => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                self.execute_paste(rope, true, reg, count)
            }

            // Insert / Replace / Visual / CommandLine transitions
            'i' => self.enter_insert(rope, InsertEntry::BeforeCursor),
            'a' => self.enter_insert(rope, InsertEntry::AfterCursor),
            'I' => self.enter_insert(rope, InsertEntry::LineFirstNonBlank),
            'A' => self.enter_insert(rope, InsertEntry::LineEnd),
            'o' => self.enter_insert(rope, InsertEntry::OpenBelow),
            'O' => self.enter_insert(rope, InsertEntry::OpenAbove),
            'R' => {
                self.pending.clear();
                self.transition_mode(VimMode::Replace)
            }
            'v' => {
                self.pending.clear();
                self.visual_anchor = Some(self.cursor_byte);
                self.transition_mode(VimMode::VisualChar)
            }
            'V' => {
                self.pending.clear();
                self.visual_anchor = Some(self.cursor_byte);
                self.transition_mode(VimMode::VisualLine)
            }
            ':' | '/' | '?' => {
                self.pending.clear();
                self.mode = VimMode::CommandLine;
                ModalEffect::OpenCommandLine(ch)
            }

            // Undo, dot-repeat, search repeat, LazyVim direct normal bindings
            'u' => {
                self.pending.clear();
                ModalEffect::UndoRequested
            }
            '.' => {
                let override_count = self.pending.count1;
                self.pending.clear();
                self.execute_dot_repeat(rope, override_count)
            }
            'n' => {
                self.pending.clear();
                ModalEffect::SearchNext { reverse: false }
            }
            'N' => {
                self.pending.clear();
                ModalEffect::SearchNext { reverse: true }
            }
            'K' => {
                self.pending.clear();
                ModalEffect::TriggerLazyVim(LazyVimAction::HoverDocs)
            }
            '-' => {
                self.pending.clear();
                ModalEffect::TriggerLazyVim(LazyVimAction::OilDirectory)
            }
            _ => {
                self.pending.clear();
                ModalEffect::Noop
            }
        }
    }

    fn handle_normal_prefix(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        let prefix = std::mem::take(&mut self.pending.prefix);
        if !chord.is_unmodified() {
            self.pending.clear();
            return ModalEffect::Noop;
        }
        if chord.key == Key::Tab
            && let PrefixState::Leader(mut seq) = prefix
        {
            seq.push_str("<tab>");
            if self.which_key.is_prefix_group(&seq) {
                self.pending.prefix = PrefixState::Leader(seq);
                return ModalEffect::Noop;
            }
            self.pending.clear();
            return ModalEffect::TriggerLazyVim(LazyVimAction::LeaderChord(seq));
        }
        let Key::Char(ch) = chord.key else {
            self.pending.clear();
            return ModalEffect::Noop;
        };

        match prefix {
            PrefixState::Register => {
                self.pending.register = RegisterName::from_char(ch);
                ModalEffect::Noop
            }
            PrefixState::FindChar { forward, till } => {
                self.last_find = Some((ch, forward, till));
                self.apply_normal_motion(rope, Motion::FindChar { ch, forward, till })
            }
            PrefixState::ReplaceChar => {
                let count = self.pending.effective_count();
                self.pending.clear();
                self.replace_inline_char(rope, ch, count)
            }
            PrefixState::G => match ch {
                'g' => {
                    self.jumps
                        .push(JumpEntry::in_current_buffer(self.cursor_byte));
                    let raw_count = self.pending.count1.unwrap_or(1);
                    self.pending.clear();
                    self.cursor_byte = clamp_normal_cursor(
                        rope,
                        resolve_motion(rope, self.cursor_byte, Motion::DocStart, raw_count),
                    );
                    ModalEffect::CursorMoved {
                        byte_offset: self.cursor_byte,
                    }
                }
                'u' => self.begin_operator(Operator::Lowercase),
                'U' => self.begin_operator(Operator::Uppercase),
                '~' => self.begin_operator(Operator::ToggleCase),
                'c' => self.begin_operator(Operator::Comment),
                'R' => {
                    self.pending.clear();
                    self.transition_mode(VimMode::VirtualReplace)
                }
                'd' => {
                    self.pending.clear();
                    ModalEffect::TriggerLazyVim(LazyVimAction::GotoDefinition)
                }
                'r' => {
                    self.pending.clear();
                    ModalEffect::TriggerLazyVim(LazyVimAction::GotoReferences)
                }
                ';' => {
                    self.pending.clear();
                    if let Some(off) = self.changes.older() {
                        self.cursor_byte = clamp_normal_cursor(rope, off);
                        ModalEffect::CursorMoved {
                            byte_offset: self.cursor_byte,
                        }
                    } else {
                        ModalEffect::Noop
                    }
                }
                ',' => {
                    self.pending.clear();
                    if let Some(off) = self.changes.newer() {
                        self.cursor_byte = clamp_normal_cursor(rope, off);
                        ModalEffect::CursorMoved {
                            byte_offset: self.cursor_byte,
                        }
                    } else {
                        ModalEffect::Noop
                    }
                }
                _ => {
                    self.pending.clear();
                    ModalEffect::Noop
                }
            },
            PrefixState::Z => {
                self.pending.clear();
                match ch {
                    'z' => ModalEffect::ViewportScroll(ViewportScroll::Center),
                    't' => ModalEffect::ViewportScroll(ViewportScroll::Top),
                    'b' => ModalEffect::ViewportScroll(ViewportScroll::Bottom),
                    _ => ModalEffect::Noop,
                }
            }
            PrefixState::Window => {
                self.pending.clear();
                match ch {
                    'h' => ModalEffect::SplitNavigate(Direction::Left),
                    'j' => ModalEffect::SplitNavigate(Direction::Down),
                    'k' => ModalEffect::SplitNavigate(Direction::Up),
                    'l' => ModalEffect::SplitNavigate(Direction::Right),
                    other => ModalEffect::TriggerLazyVim(LazyVimAction::WindowCommand(other)),
                }
            }
            PrefixState::BracketNext => {
                self.pending.clear();
                match ch {
                    'd' => ModalEffect::TriggerLazyVim(LazyVimAction::NextDiagnostic),
                    't' => ModalEffect::TriggerLazyVim(LazyVimAction::NextTodo),
                    _ => ModalEffect::Noop,
                }
            }
            PrefixState::BracketPrev => {
                self.pending.clear();
                match ch {
                    'd' => ModalEffect::TriggerLazyVim(LazyVimAction::PrevDiagnostic),
                    't' => ModalEffect::TriggerLazyVim(LazyVimAction::PrevTodo),
                    _ => ModalEffect::Noop,
                }
            }
            PrefixState::MarkSet => {
                self.pending.clear();
                if ch.is_ascii_lowercase() {
                    self.marks.set_local(ch, self.cursor_byte);
                }
                ModalEffect::Noop
            }
            PrefixState::MarkJump { linewise } => {
                self.pending.clear();
                if let Some(target) = self.marks.local(ch) {
                    self.jumps
                        .push(JumpEntry::in_current_buffer(self.cursor_byte));
                    let clamped = clamp_char_boundary(rope, target);
                    self.cursor_byte = if linewise {
                        resolve_motion(rope, clamped, Motion::FirstNonBlank, 1)
                    } else {
                        clamp_normal_cursor(rope, clamped)
                    };
                    ModalEffect::CursorMoved {
                        byte_offset: self.cursor_byte,
                    }
                } else {
                    ModalEffect::Noop
                }
            }
            PrefixState::MacroRecord => {
                self.pending.clear();
                let _ = self.macros.start_recording(ch);
                ModalEffect::Noop
            }
            PrefixState::MacroPlay => {
                let count = self.pending.effective_count();
                self.pending.clear();
                let reg = if ch == '@' {
                    self.macros.last_executed()
                } else {
                    Some(ch.to_ascii_lowercase())
                };
                if let Some(target_reg) = reg
                    && let Some(recorded) = self.macros.get_macro(target_reg)
                {
                    let mut keys = Vec::with_capacity(recorded.len().saturating_mul(count));
                    for _ in 0..count {
                        keys.extend_from_slice(recorded);
                    }
                    self.macros.mark_executed(target_reg);
                    return ModalEffect::MacroPlaybackRequested {
                        register: target_reg,
                        keys,
                    };
                }
                ModalEffect::Noop
            }
            PrefixState::Leader(mut seq) => {
                if ch == ' ' && seq.is_empty() {
                    self.pending.clear();
                    return ModalEffect::TriggerLazyVim(LazyVimAction::FindFiles);
                }
                seq.push(ch);
                if let Some(action) = resolve_lazyvim_leader(&seq) {
                    self.pending.clear();
                    return ModalEffect::TriggerLazyVim(action);
                }
                if self.which_key.is_prefix_group(&seq) {
                    self.pending.prefix = PrefixState::Leader(seq);
                    return ModalEffect::Noop;
                }
                self.pending.clear();
                ModalEffect::TriggerLazyVim(LazyVimAction::LeaderChord(seq))
            }
            PrefixState::None | PrefixState::TextObject { .. } => {
                self.pending.clear();
                ModalEffect::Noop
            }
        }
    }

    fn handle_operator_pending(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape || chord.ctrl_ascii_lower() == Some('c') {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        }

        let Some(op) = self.pending.operator else {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        };

        if !chord.is_unmodified() {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        }

        let Key::Char(ch) = chord.key else {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        };

        // Handle active sub-prefixes inside OperatorPending (`f/F/t/T`, `i/a`, `g`).
        let prefix = std::mem::take(&mut self.pending.prefix);
        match prefix {
            PrefixState::FindChar { forward, till } => {
                self.last_find = Some((ch, forward, till));
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                return self.execute_operator_motion(
                    rope,
                    op,
                    Motion::FindChar { ch, forward, till },
                    count,
                    reg,
                );
            }
            PrefixState::TextObject { scope, direction } => {
                // Support `mini.ai` next/last modifiers: `in`, `an`, `il`, `al`.
                if direction.is_none() && matches!(ch, 'n' | 'l') {
                    let next_dir = if ch == 'n' {
                        TextObjectDirection::Next
                    } else {
                        TextObjectDirection::Last
                    };
                    self.pending.prefix = PrefixState::TextObject {
                        scope,
                        direction: Some(next_dir),
                    };
                    return ModalEffect::Noop;
                }

                let reg = self.pending.register;
                self.pending.clear();
                let Some(kind) = parse_text_object_kind(ch) else {
                    return self.transition_mode(VimMode::Normal);
                };
                return self.execute_operator_text_object(
                    rope,
                    op,
                    kind,
                    scope,
                    direction.unwrap_or(TextObjectDirection::Current),
                    reg,
                );
            }
            PrefixState::G => {
                let count = self.pending.effective_count();
                let reg = self.pending.register;
                self.pending.clear();
                if ch == 'g' {
                    return self.execute_operator_motion(rope, op, Motion::DocStart, count, reg);
                }
                return self.transition_mode(VimMode::Normal);
            }
            _ => {}
        }

        // Accumulate post-operator count (`d2w`).
        if ch.is_ascii_digit() && (ch != '0' || self.pending.count2.is_some()) {
            let digit = usize::from((ch as u8) - b'0');
            self.pending.push_digit(digit);
            return ModalEffect::Noop;
        }

        // Doubled operator triggers linewise execution (`dd`, `cc`, `yy`, `>>`, `<<`, `gcc`, `guu`, `gUU`, `g~~`).
        let is_doubled = matches!(
            (op, ch),
            (Operator::Delete, 'd')
                | (Operator::Change, 'c')
                | (Operator::Yank, 'y')
                | (Operator::Indent, '>')
                | (Operator::Outdent, '<')
                | (Operator::Comment, 'c')
                | (Operator::Lowercase, 'u')
                | (Operator::Uppercase, 'U')
                | (Operator::ToggleCase, '~')
        );
        if is_doubled {
            let count = self.pending.effective_count();
            let reg = self.pending.register;
            self.pending.clear();
            return self.execute_operator_lines(rope, op, count, reg);
        }

        // Text-object scope prefix (`i` / `a`).
        if ch == 'i' || ch == 'a' {
            let scope = if ch == 'i' {
                TextObjectScope::Inner
            } else {
                TextObjectScope::Around
            };
            self.pending.prefix = PrefixState::TextObject {
                scope,
                direction: None,
            };
            return ModalEffect::Noop;
        }

        // Sub-prefixes inside OperatorPending.
        match ch {
            'f' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: false,
                };
                return ModalEffect::Noop;
            }
            'F' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: false,
                };
                return ModalEffect::Noop;
            }
            't' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: true,
                };
                return ModalEffect::Noop;
            }
            'T' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: true,
                };
                return ModalEffect::Noop;
            }
            'g' => {
                self.pending.prefix = PrefixState::G;
                return ModalEffect::Noop;
            }
            _ => {}
        }

        let motion = match ch {
            'h' => Some(Motion::Left),
            'j' => Some(Motion::Down),
            'k' => Some(Motion::Up),
            'l' => Some(Motion::Right),
            'w' => Some(Motion::WordForward),
            'e' => Some(Motion::WordEnd),
            'b' => Some(Motion::WordBack),
            '0' => Some(Motion::LineStart),
            '^' => Some(Motion::FirstNonBlank),
            '$' => Some(Motion::LineEnd),
            'G' => {
                if self.pending.count1.is_some() || self.pending.count2.is_some() {
                    Some(Motion::GotoLine(self.pending.effective_count()))
                } else {
                    Some(Motion::DocEnd)
                }
            }
            '%' => Some(Motion::MatchingBracket),
            ';' => self.last_find.map(|(c, forward, till)| Motion::FindChar {
                ch: c,
                forward,
                till,
            }),
            ',' => self.last_find.map(|(c, forward, till)| Motion::FindChar {
                ch: c,
                forward: !forward,
                till,
            }),
            _ => None,
        };

        let count = self.pending.effective_count();
        let reg = self.pending.register;
        self.pending.clear();

        if let Some(motion) = motion {
            self.execute_operator_motion(rope, op, motion, count, reg)
        } else {
            self.transition_mode(VimMode::Normal)
        }
    }

    fn handle_visual(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape || chord.ctrl_ascii_lower() == Some('c') {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        }

        if chord.ctrl_ascii_lower() == Some('v') {
            self.pending.clear();
            return if self.mode == VimMode::VisualBlock {
                self.transition_mode(VimMode::Normal)
            } else {
                self.transition_mode(VimMode::VisualBlock)
            };
        }

        if chord.ctrl_ascii_lower() == Some('g') {
            self.pending.clear();
            return self.transition_mode(VimMode::Select);
        }

        if !chord.is_unmodified() {
            return ModalEffect::Noop;
        }

        let Key::Char(ch) = chord.key else {
            return ModalEffect::Noop;
        };

        // Handle active visual prefixes (`f/F/t/T`, `i/a`, `g`, `"`).
        let prefix = std::mem::take(&mut self.pending.prefix);
        match prefix {
            PrefixState::Register => {
                self.pending.register = RegisterName::from_char(ch);
                return ModalEffect::Noop;
            }
            PrefixState::FindChar { forward, till } => {
                self.last_find = Some((ch, forward, till));
                return self.apply_visual_motion(rope, Motion::FindChar { ch, forward, till });
            }
            PrefixState::TextObject { scope, direction } => {
                if direction.is_none() && matches!(ch, 'n' | 'l') {
                    let next_dir = if ch == 'n' {
                        TextObjectDirection::Next
                    } else {
                        TextObjectDirection::Last
                    };
                    self.pending.prefix = PrefixState::TextObject {
                        scope,
                        direction: Some(next_dir),
                    };
                    return ModalEffect::Noop;
                }
                self.pending.clear();
                if let Some(kind) = parse_text_object_kind(ch)
                    && let Some(range) = resolve_text_object(
                        rope,
                        self.cursor_byte,
                        kind,
                        scope,
                        direction.unwrap_or(TextObjectDirection::Current),
                    )
                    && !range.is_empty()
                {
                    self.visual_anchor = Some(range.start);
                    self.cursor_byte = prev_char_boundary(rope, range.end);
                    return ModalEffect::CursorMoved {
                        byte_offset: self.cursor_byte,
                    };
                }
                return ModalEffect::Noop;
            }
            PrefixState::G => match ch {
                'g' => return self.apply_visual_motion(rope, Motion::DocStart),
                'c' => return self.execute_visual_operator(rope, Operator::Comment),
                'u' => return self.execute_visual_operator(rope, Operator::Lowercase),
                'U' => return self.execute_visual_operator(rope, Operator::Uppercase),
                '~' => return self.execute_visual_operator(rope, Operator::ToggleCase),
                _ => {
                    self.pending.clear();
                    return ModalEffect::Noop;
                }
            },
            _ => {}
        }

        // Count digits (`0` is LineStart unless a count is already accumulating).
        if ch.is_ascii_digit() && (ch != '0' || self.pending.count1.is_some()) {
            let digit = usize::from((ch as u8) - b'0');
            self.pending.push_digit(digit);
            return ModalEffect::Noop;
        }

        match ch {
            'v' => {
                self.pending.clear();
                if self.mode == VimMode::VisualChar {
                    self.transition_mode(VimMode::Normal)
                } else {
                    self.transition_mode(VimMode::VisualChar)
                }
            }
            'V' => {
                self.pending.clear();
                if self.mode == VimMode::VisualLine {
                    self.transition_mode(VimMode::Normal)
                } else {
                    self.transition_mode(VimMode::VisualLine)
                }
            }
            '"' => {
                self.pending.prefix = PrefixState::Register;
                ModalEffect::Noop
            }
            'g' => {
                self.pending.prefix = PrefixState::G;
                ModalEffect::Noop
            }
            'i' => {
                self.pending.prefix = PrefixState::TextObject {
                    scope: TextObjectScope::Inner,
                    direction: None,
                };
                ModalEffect::Noop
            }
            'a' => {
                self.pending.prefix = PrefixState::TextObject {
                    scope: TextObjectScope::Around,
                    direction: None,
                };
                ModalEffect::Noop
            }
            'f' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: false,
                };
                ModalEffect::Noop
            }
            'F' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: false,
                };
                ModalEffect::Noop
            }
            't' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: true,
                    till: true,
                };
                ModalEffect::Noop
            }
            'T' => {
                self.pending.prefix = PrefixState::FindChar {
                    forward: false,
                    till: true,
                };
                ModalEffect::Noop
            }
            'd' | 'x' => self.execute_visual_operator(rope, Operator::Delete),
            'c' | 's' => self.execute_visual_operator(rope, Operator::Change),
            'y' => self.execute_visual_operator(rope, Operator::Yank),
            '>' => self.execute_visual_operator(rope, Operator::Indent),
            '<' => self.execute_visual_operator(rope, Operator::Outdent),
            'u' => self.execute_visual_operator(rope, Operator::Lowercase),
            'U' => self.execute_visual_operator(rope, Operator::Uppercase),
            '~' => self.execute_visual_operator(rope, Operator::ToggleCase),
            ':' => {
                self.pending.clear();
                self.mode = VimMode::CommandLine;
                ModalEffect::OpenCommandLine(':')
            }
            'h' => self.apply_visual_motion(rope, Motion::Left),
            'j' => self.apply_visual_motion(rope, Motion::Down),
            'k' => self.apply_visual_motion(rope, Motion::Up),
            'l' => self.apply_visual_motion(rope, Motion::Right),
            'w' => self.apply_visual_motion(rope, Motion::WordForward),
            'e' => self.apply_visual_motion(rope, Motion::WordEnd),
            'b' => self.apply_visual_motion(rope, Motion::WordBack),
            '0' => self.apply_visual_motion(rope, Motion::LineStart),
            '^' => self.apply_visual_motion(rope, Motion::FirstNonBlank),
            '$' => self.apply_visual_motion(rope, Motion::LineEnd),
            'G' => {
                let motion = match self.pending.count1 {
                    Some(line_1based) => Motion::GotoLine(line_1based),
                    None => Motion::DocEnd,
                };
                self.apply_visual_motion(rope, motion)
            }
            '%' => self.apply_visual_motion(rope, Motion::MatchingBracket),
            _ => {
                self.pending.clear();
                ModalEffect::Noop
            }
        }
    }

    fn handle_select(&mut self, rope: &mut Rope, chord: KeyChord) -> ModalEffect {
        if chord.key == Key::Escape || chord.ctrl_ascii_lower() == Some('c') {
            self.pending.clear();
            return self.transition_mode(VimMode::Normal);
        }

        if chord.ctrl_ascii_lower() == Some('g') {
            self.pending.clear();
            return self.transition_mode(VimMode::VisualChar);
        }

        if !chord.is_unmodified() {
            return ModalEffect::Noop;
        }

        match chord.key {
            Key::Backspace | Key::Delete => self.replace_select_and_insert(rope, ""),
            Key::Enter => self.replace_select_and_insert(rope, "\n"),
            Key::Tab => self.replace_select_and_insert(rope, "\t"),
            Key::Char(ch) if !ch.is_control() => {
                let mut buf = [0_u8; 4];
                let s = ch.encode_utf8(&mut buf);
                self.replace_select_and_insert(rope, s)
            }
            _ => ModalEffect::Noop,
        }
    }

    fn replace_select_and_insert(&mut self, rope: &mut Rope, text: &str) -> ModalEffect {
        let range = self
            .visual_selection(rope)
            .unwrap_or(self.cursor_byte..self.cursor_byte);
        let start = clamp_char_boundary(rope, range.start);
        let end = clamp_char_boundary(rope, range.end).max(start);
        let deleted_bytes = end - start;
        let reg = self.pending.register;

        if deleted_bytes > 0 {
            let removed = rope.slice(start..end);
            self.registers
                .record_delete(reg, RegisterEntry::new(removed, RegisterKind::Charwise));
        }

        self.pending.clear();
        self.visual_anchor = None;
        self.active_insert = None;
        let prev_mode = self.mode;
        self.mode = VimMode::Insert;

        if deleted_bytes == 0 && text.is_empty() {
            self.cursor_byte = start;
            return ModalEffect::ModeChanged {
                from: prev_mode,
                to: VimMode::Insert,
            };
        }

        rope.replace(start..end, text);
        self.cursor_byte = start + text.len();
        self.changes.record(start);
        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes,
            inserted_bytes: text.len(),
        }
    }

    fn begin_operator(&mut self, operator: Operator) -> ModalEffect {
        self.pending.operator = Some(operator);
        self.transition_mode(VimMode::OperatorPending)
    }

    fn apply_normal_motion(&mut self, rope: &Rope, motion: Motion) -> ModalEffect {
        let count = self.pending.effective_count();
        self.pending.clear();
        let target = resolve_motion(rope, self.cursor_byte, motion, count);
        self.cursor_byte = clamp_normal_cursor(rope, target);
        ModalEffect::CursorMoved {
            byte_offset: self.cursor_byte,
        }
    }

    fn apply_visual_motion(&mut self, rope: &Rope, motion: Motion) -> ModalEffect {
        let count = self.pending.effective_count();
        self.pending.clear();
        let target = resolve_motion(rope, self.cursor_byte, motion, count);
        self.cursor_byte = clamp_normal_cursor(rope, target);
        ModalEffect::CursorMoved {
            byte_offset: self.cursor_byte,
        }
    }

    fn enter_insert(&mut self, rope: &mut Rope, entry: InsertEntry) -> ModalEffect {
        self.pending.clear();
        let mut edited: Option<ModalEffect> = None;

        match entry {
            InsertEntry::BeforeCursor => {}
            InsertEntry::AfterCursor => {
                let line = rope.byte_to_line(self.cursor_byte);
                let content_end = line_content_bounds(rope, line).end;
                if self.cursor_byte < content_end {
                    self.cursor_byte = next_char_boundary(rope, self.cursor_byte).min(content_end);
                }
            }
            InsertEntry::LineFirstNonBlank => {
                self.cursor_byte = resolve_motion(rope, self.cursor_byte, Motion::FirstNonBlank, 1);
            }
            InsertEntry::LineEnd => {
                let line = rope.byte_to_line(self.cursor_byte);
                self.cursor_byte = line_content_bounds(rope, line).end;
            }
            InsertEntry::OpenBelow => {
                let line = rope.byte_to_line(self.cursor_byte);
                let insert_at = line_content_bounds(rope, line).end;
                rope.insert(insert_at, "\n");
                self.cursor_byte = insert_at + 1;
                self.changes.record(insert_at);
                edited = Some(ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: insert_at,
                    deleted_bytes: 0,
                    inserted_bytes: 1,
                });
            }
            InsertEntry::OpenAbove => {
                let line = rope.byte_to_line(self.cursor_byte);
                let insert_at = line_byte_bounds(rope, line).start;
                rope.insert(insert_at, "\n");
                self.cursor_byte = insert_at;
                self.changes.record(insert_at);
                edited = Some(ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: insert_at,
                    deleted_bytes: 0,
                    inserted_bytes: 1,
                });
            }
        }

        self.mode = VimMode::Insert;
        self.active_insert = Some(ActiveInsertRecord {
            base: RepeatableAction::InsertText {
                entry,
                text: String::new(),
            },
            typed: String::new(),
        });

        edited.unwrap_or(ModalEffect::ModeChanged {
            from: VimMode::Normal,
            to: VimMode::Insert,
        })
    }

    fn execute_operator_motion(
        &mut self,
        rope: &mut Rope,
        operator: Operator,
        motion: Motion,
        count: usize,
        register: Option<RegisterName>,
    ) -> ModalEffect {
        // Classic Vim `cw` behavior: on a non-whitespace word, change to word end without eating trailing spaces.
        let effective_motion = if operator == Operator::Change
            && motion == Motion::WordForward
            && self.cursor_byte < rope.len_bytes()
        {
            let next = next_char_boundary(rope, self.cursor_byte);
            let cur = rope.slice(self.cursor_byte..next);
            if cur.chars().next().is_some_and(|c| !c.is_whitespace()) {
                Motion::WordEnd
            } else {
                motion
            }
        } else {
            motion
        };

        let start_cursor = self.cursor_byte;
        let dest = if effective_motion == Motion::Right {
            // In operator-pending (`dl`, `cl`, `s`, `2s`), `l` may step up to `content_end` so
            // deleting/substituting on the last character of a line includes that character.
            let line = rope.byte_to_line(start_cursor);
            let content_end = line_content_bounds(rope, line).end;
            let mut end = start_cursor.min(content_end);
            for _ in 0..count {
                if end >= content_end {
                    break;
                }
                end = next_char_boundary(rope, end).min(content_end);
            }
            end
        } else {
            let Some(dest) = try_resolve_motion(rope, start_cursor, effective_motion, count) else {
                return self.transition_mode(VimMode::Normal);
            };
            dest
        };

        let (range, reg_kind) = if effective_motion.is_linewise() {
            let line_a = rope.byte_to_line(start_cursor);
            let line_b = rope.byte_to_line(dest);
            let lo = line_a.min(line_b);
            let hi = line_a.max(line_b);
            let r = line_range_for_delete(rope, lo, hi, operator);
            (r, RegisterKind::Linewise)
        } else {
            let lo = start_cursor.min(dest);
            let mut hi = start_cursor.max(dest);
            if effective_motion.is_inclusive() && hi < rope.len_bytes() {
                let line = rope.byte_to_line(hi);
                let content_end = line_content_bounds(rope, line).end;
                if hi < content_end {
                    hi = next_char_boundary(rope, hi).min(content_end);
                }
            }
            (lo..hi, RegisterKind::Charwise)
        };

        let action = RepeatableAction::OperatorMotion {
            operator,
            motion,
            count,
            register,
            inserted_text: String::new(),
        };

        self.apply_operator_range(rope, operator, range, reg_kind, register, Some(action))
    }

    fn execute_operator_lines(
        &mut self,
        rope: &mut Rope,
        operator: Operator,
        count: usize,
        register: Option<RegisterName>,
    ) -> ModalEffect {
        let start_line = rope.byte_to_line(self.cursor_byte);
        let end_line = start_line
            .saturating_add(count.saturating_sub(1))
            .min(rope.len_lines().saturating_sub(1));
        let range = line_range_for_delete(rope, start_line, end_line, operator);
        let action = RepeatableAction::OperatorLine {
            operator,
            count,
            register,
            inserted_text: String::new(),
        };
        self.apply_operator_range(
            rope,
            operator,
            range,
            RegisterKind::Linewise,
            register,
            Some(action),
        )
    }

    fn execute_operator_text_object(
        &mut self,
        rope: &mut Rope,
        operator: Operator,
        kind: TextObjectKind,
        scope: TextObjectScope,
        direction: TextObjectDirection,
        register: Option<RegisterName>,
    ) -> ModalEffect {
        let Some(range) = resolve_text_object(rope, self.cursor_byte, kind, scope, direction)
        else {
            return self.transition_mode(VimMode::Normal);
        };
        let reg_kind = if kind == TextObjectKind::Paragraph {
            RegisterKind::Linewise
        } else {
            RegisterKind::Charwise
        };
        let action = RepeatableAction::OperatorTextObject {
            operator,
            kind,
            scope,
            direction,
            register,
            inserted_text: String::new(),
        };
        self.apply_operator_range(rope, operator, range, reg_kind, register, Some(action))
    }

    fn execute_visual_operator(&mut self, rope: &mut Rope, operator: Operator) -> ModalEffect {
        let Some(range) = self.visual_selection(rope) else {
            return self.transition_mode(VimMode::Normal);
        };
        let reg_kind = match self.mode {
            VimMode::VisualLine => RegisterKind::Linewise,
            VimMode::VisualBlock => RegisterKind::Blockwise,
            _ => RegisterKind::Charwise,
        };
        let reg = self.pending.register;
        self.pending.clear();
        self.visual_anchor = None;
        self.apply_operator_range(rope, operator, range, reg_kind, reg, None)
    }

    fn apply_operator_range(
        &mut self,
        rope: &mut Rope,
        operator: Operator,
        range: Range<usize>,
        reg_kind: RegisterKind,
        register: Option<RegisterName>,
        repeatable: Option<RepeatableAction>,
    ) -> ModalEffect {
        let start = clamp_char_boundary(rope, range.start);
        let end = clamp_char_boundary(rope, range.end).max(start);
        let range = start..end;

        match operator {
            Operator::Yank => {
                let mut text = rope.slice(range.clone());
                if reg_kind == RegisterKind::Linewise && !text.ends_with('\n') {
                    text.push('\n');
                }
                self.registers
                    .record_yank(register, RegisterEntry::new(text, reg_kind));
                self.cursor_byte = clamp_normal_cursor(rope, start);
                self.transition_mode(VimMode::Normal)
            }
            Operator::Delete => {
                let deleted_bytes = range.len();
                if deleted_bytes == 0 {
                    return self.transition_mode(VimMode::Normal);
                }
                let mut removed = rope.slice(range.clone());
                if reg_kind == RegisterKind::Linewise {
                    if let Some(stripped) = removed
                        .strip_prefix("\r\n")
                        .or_else(|| removed.strip_prefix('\n'))
                    {
                        removed = stripped.to_owned();
                    }
                    if !removed.ends_with('\n') {
                        removed.push('\n');
                    }
                }
                self.registers
                    .record_delete(register, RegisterEntry::new(removed, reg_kind));
                rope.delete(range);
                self.changes.record(start);
                self.cursor_byte = clamp_normal_cursor(rope, start);
                self.mode = VimMode::Normal;
                if let Some(action) = repeatable {
                    self.last_action = Some(action);
                }
                ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: start,
                    deleted_bytes,
                    inserted_bytes: 0,
                }
            }
            Operator::Change => {
                let prev_mode = self.mode;
                let deleted_bytes = range.len();
                if deleted_bytes > 0 {
                    let mut removed = rope.slice(range.clone());
                    if reg_kind == RegisterKind::Linewise && !removed.ends_with('\n') {
                        removed.push('\n');
                    }
                    self.registers
                        .record_delete(register, RegisterEntry::new(removed, reg_kind));
                    rope.delete(range);
                    self.changes.record(start);
                }
                self.cursor_byte = clamp_char_boundary(rope, start);
                self.mode = VimMode::Insert;
                if let Some(base) = repeatable {
                    self.active_insert = Some(ActiveInsertRecord {
                        base,
                        typed: String::new(),
                    });
                }
                if deleted_bytes == 0 {
                    if prev_mode == VimMode::Insert {
                        ModalEffect::Noop
                    } else {
                        ModalEffect::ModeChanged {
                            from: prev_mode,
                            to: VimMode::Insert,
                        }
                    }
                } else {
                    ModalEffect::BufferEdited {
                        cursor_byte: self.cursor_byte,
                        range_start: start,
                        deleted_bytes,
                        inserted_bytes: 0,
                    }
                }
            }
            Operator::Indent | Operator::Outdent | Operator::Comment => {
                let start_line = rope.byte_to_line(start);
                let end_probe = if end > start {
                    prev_char_boundary(rope, end)
                } else {
                    start
                };
                let end_line = rope.byte_to_line(end_probe);
                let full_start = line_byte_bounds(rope, start_line).start;
                let full_end = line_byte_bounds(rope, end_line).end;
                let original = rope.slice(full_start..full_end);
                let transformed = match operator {
                    Operator::Indent => indent_block(&original, self.indent_width),
                    Operator::Outdent => outdent_block(&original, self.indent_width),
                    Operator::Comment => toggle_comment_block(&original, &self.comment_prefix),
                    _ => original.clone(),
                };
                let deleted_bytes = full_end - full_start;
                let inserted_bytes = transformed.len();
                rope.replace(full_start..full_end, &transformed);
                self.changes.record(full_start);
                self.cursor_byte = clamp_normal_cursor(
                    rope,
                    resolve_motion(rope, full_start, Motion::FirstNonBlank, 1),
                );
                self.mode = VimMode::Normal;
                if let Some(action) = repeatable {
                    self.last_action = Some(action);
                }
                ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: full_start,
                    deleted_bytes,
                    inserted_bytes,
                }
            }
            Operator::Lowercase | Operator::Uppercase | Operator::ToggleCase => {
                let original = rope.slice(range.clone());
                let transformed = match operator {
                    Operator::Lowercase => original.to_lowercase(),
                    Operator::Uppercase => original.to_uppercase(),
                    Operator::ToggleCase => toggle_case_str(&original),
                    _ => original.clone(),
                };
                let deleted_bytes = range.len();
                let inserted_bytes = transformed.len();
                rope.replace(range, &transformed);
                self.changes.record(start);
                self.cursor_byte = clamp_normal_cursor(rope, start);
                self.mode = VimMode::Normal;
                if let Some(action) = repeatable {
                    self.last_action = Some(action);
                }
                ModalEffect::BufferEdited {
                    cursor_byte: self.cursor_byte,
                    range_start: start,
                    deleted_bytes,
                    inserted_bytes,
                }
            }
        }
    }

    fn delete_inline_chars(
        &mut self,
        rope: &mut Rope,
        count: usize,
        backward: bool,
        register: Option<RegisterName>,
    ) -> ModalEffect {
        let line = rope.byte_to_line(self.cursor_byte);
        let content = line_content_bounds(rope, line);
        if content.is_empty() {
            return ModalEffect::Noop;
        }

        let (start, end) = if backward {
            let mut s = self.cursor_byte.min(content.end);
            for _ in 0..count {
                if s <= content.start {
                    break;
                }
                s = prev_char_boundary(rope, s).max(content.start);
            }
            (s, self.cursor_byte.min(content.end))
        } else {
            let s = self.cursor_byte.min(content.end);
            let mut e = s;
            for _ in 0..count {
                if e >= content.end {
                    break;
                }
                e = next_char_boundary(rope, e).min(content.end);
            }
            (s, e)
        };

        if start >= end {
            return ModalEffect::Noop;
        }

        let removed = rope.slice(start..end);
        self.registers.record_delete(
            register,
            RegisterEntry::new(removed, RegisterKind::Charwise),
        );
        let deleted_bytes = end - start;
        rope.delete(start..end);
        self.changes.record(start);
        self.cursor_byte = clamp_normal_cursor(rope, start);
        self.last_action = Some(RepeatableAction::DeleteChars {
            count,
            backward,
            register,
        });

        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes,
            inserted_bytes: 0,
        }
    }

    fn replace_inline_char(&mut self, rope: &mut Rope, ch: char, count: usize) -> ModalEffect {
        let line = rope.byte_to_line(self.cursor_byte);
        let content = line_content_bounds(rope, line);
        if self.cursor_byte >= content.end {
            return ModalEffect::Noop;
        }

        let mut end = self.cursor_byte;
        let mut matched = 0;
        for _ in 0..count {
            if end >= content.end {
                break;
            }
            end = next_char_boundary(rope, end).min(content.end);
            matched += 1;
        }
        if matched < count {
            return ModalEffect::Noop;
        }

        let replacement: String = std::iter::repeat_n(ch, count).collect();
        let start = self.cursor_byte;
        let deleted_bytes = end - start;
        let inserted_bytes = replacement.len();
        rope.replace(start..end, &replacement);
        self.changes.record(start);
        self.cursor_byte =
            clamp_normal_cursor(rope, start + inserted_bytes.saturating_sub(ch.len_utf8()));
        self.last_action = Some(RepeatableAction::ReplaceChar { ch, count });

        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes,
            inserted_bytes,
        }
    }

    fn toggle_inline_case(&mut self, rope: &mut Rope, count: usize) -> ModalEffect {
        let line = rope.byte_to_line(self.cursor_byte);
        let content = line_content_bounds(rope, line);
        if self.cursor_byte >= content.end {
            return ModalEffect::Noop;
        }
        let start = self.cursor_byte;
        let mut end = start;
        for _ in 0..count {
            if end >= content.end {
                break;
            }
            end = next_char_boundary(rope, end).min(content.end);
        }
        let original = rope.slice(start..end);
        let toggled = toggle_case_str(&original);
        let deleted_bytes = end - start;
        let inserted_bytes = toggled.len();
        rope.replace(start..end, &toggled);
        self.changes.record(start);
        self.cursor_byte = clamp_normal_cursor(rope, start + inserted_bytes);
        self.last_action = Some(RepeatableAction::ToggleCharCase { count });

        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes,
            inserted_bytes,
        }
    }

    fn join_lines(&mut self, rope: &mut Rope, count: usize) -> ModalEffect {
        let joins = count.saturating_sub(1).max(1);
        let cur_line = rope.byte_to_line(self.cursor_byte);
        let last_line = cur_line
            .saturating_add(joins)
            .min(rope.len_lines().saturating_sub(1));
        if last_line <= cur_line {
            return ModalEffect::Noop;
        }

        let start = line_byte_bounds(rope, cur_line).start;
        let end = line_content_bounds(rope, last_line).end;
        let slice = rope.slice(start..end);
        let mut joined = String::with_capacity(slice.len());
        let mut first_join_pos = start;

        for (idx, raw) in slice.split('\n').enumerate() {
            let part = raw.strip_suffix('\r').unwrap_or(raw);
            if idx == 0 {
                joined.push_str(part);
                first_join_pos = start + joined.len();
            } else {
                let trimmed = part.trim_start();
                if !joined.is_empty() && !joined.ends_with(' ') && !trimmed.is_empty() {
                    joined.push(' ');
                }
                joined.push_str(trimmed);
            }
        }

        let deleted_bytes = end - start;
        let inserted_bytes = joined.len();
        rope.replace(start..end, &joined);
        self.changes.record(start);
        self.cursor_byte = clamp_normal_cursor(rope, first_join_pos);
        self.last_action = Some(RepeatableAction::JoinLines { count });

        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: start,
            deleted_bytes,
            inserted_bytes,
        }
    }

    fn execute_paste(
        &mut self,
        rope: &mut Rope,
        before: bool,
        register: Option<RegisterName>,
        count: usize,
    ) -> ModalEffect {
        let reg = register.unwrap_or(RegisterName::Unnamed);
        let Some(entry) = self.registers.read(reg).cloned() else {
            return ModalEffect::Noop;
        };
        if entry.text.is_empty() {
            return ModalEffect::Noop;
        }

        let (insert_at, payload, final_cursor) = match entry.kind {
            RegisterKind::Linewise => {
                let normalized: Cow<'_, str> = if entry.text.ends_with('\n') {
                    Cow::Borrowed(entry.text.as_str())
                } else {
                    Cow::Owned(format!("{}\n", entry.text))
                };
                let text: String = std::iter::repeat_n(normalized.as_ref(), count).collect();
                let line = rope.byte_to_line(self.cursor_byte);
                let bounds = line_byte_bounds(rope, line);
                if before {
                    (bounds.start, text, bounds.start)
                } else {
                    let existing = rope.slice(bounds.clone());
                    if existing.ends_with('\n') {
                        (bounds.end, text, bounds.end)
                    } else {
                        let stripped = text.strip_suffix('\n').unwrap_or(&text);
                        let prefixed = format!("\n{stripped}");
                        (bounds.end, prefixed, bounds.end + 1)
                    }
                }
            }
            RegisterKind::Charwise | RegisterKind::Blockwise => {
                let repeated: String = std::iter::repeat_n(entry.text.as_str(), count).collect();
                let line = rope.byte_to_line(self.cursor_byte);
                let content_end = line_content_bounds(rope, line).end;
                let pos = if before {
                    self.cursor_byte
                } else if self.cursor_byte < content_end {
                    next_char_boundary(rope, self.cursor_byte).min(content_end)
                } else {
                    content_end
                };
                let end_cursor = pos + payload_last_char_offset(&repeated);
                (pos, repeated, end_cursor)
            }
        };

        let inserted_bytes = payload.len();
        rope.insert(insert_at, &payload);
        self.changes.record(insert_at);
        self.cursor_byte = clamp_normal_cursor(rope, final_cursor);
        self.last_action = Some(RepeatableAction::Paste {
            before,
            register,
            count,
        });

        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start: insert_at,
            deleted_bytes: 0,
            inserted_bytes,
        }
    }

    fn execute_dot_repeat(
        &mut self,
        rope: &mut Rope,
        override_count: Option<usize>,
    ) -> ModalEffect {
        let Some(action) = self.last_action.clone() else {
            return ModalEffect::Noop;
        };

        match action {
            RepeatableAction::OperatorMotion {
                operator,
                motion,
                count,
                register,
                inserted_text,
            } => {
                let c = override_count.unwrap_or(count);
                let effective_motion = match (motion, override_count) {
                    (Motion::GotoLine(_) | Motion::DocEnd, Some(line)) => Motion::GotoLine(line),
                    _ => motion,
                };
                let eff =
                    self.execute_operator_motion(rope, operator, effective_motion, c, register);
                if operator == Operator::Change && self.mode == VimMode::Insert {
                    return self.finish_dot_change(
                        rope,
                        &inserted_text,
                        eff,
                        RepeatableAction::OperatorMotion {
                            operator,
                            motion: effective_motion,
                            count: c,
                            register,
                            inserted_text: inserted_text.clone(),
                        },
                    );
                }
                eff
            }
            RepeatableAction::OperatorLine {
                operator,
                count,
                register,
                inserted_text,
            } => {
                let c = override_count.unwrap_or(count);
                let eff = self.execute_operator_lines(rope, operator, c, register);
                if operator == Operator::Change && self.mode == VimMode::Insert {
                    return self.finish_dot_change(
                        rope,
                        &inserted_text,
                        eff,
                        RepeatableAction::OperatorLine {
                            operator,
                            count: c,
                            register,
                            inserted_text: inserted_text.clone(),
                        },
                    );
                }
                eff
            }
            RepeatableAction::OperatorTextObject {
                operator,
                kind,
                scope,
                direction,
                register,
                inserted_text,
            } => {
                let eff = self
                    .execute_operator_text_object(rope, operator, kind, scope, direction, register);
                if operator == Operator::Change && self.mode == VimMode::Insert {
                    return self.finish_dot_change(
                        rope,
                        &inserted_text,
                        eff,
                        RepeatableAction::OperatorTextObject {
                            operator,
                            kind,
                            scope,
                            direction,
                            register,
                            inserted_text: inserted_text.clone(),
                        },
                    );
                }
                eff
            }
            RepeatableAction::DeleteChars {
                count,
                backward,
                register,
            } => {
                self.delete_inline_chars(rope, override_count.unwrap_or(count), backward, register)
            }
            RepeatableAction::ReplaceChar { ch, count } => {
                self.replace_inline_char(rope, ch, override_count.unwrap_or(count))
            }
            RepeatableAction::InsertText { entry, text } => {
                let eff = self.enter_insert(rope, entry);
                self.finish_dot_change(
                    rope,
                    &text,
                    eff,
                    RepeatableAction::InsertText {
                        entry,
                        text: text.clone(),
                    },
                )
            }
            RepeatableAction::Paste {
                before,
                register,
                count,
            } => self.execute_paste(rope, before, register, override_count.unwrap_or(count)),
            RepeatableAction::JoinLines { count } => {
                self.join_lines(rope, override_count.unwrap_or(count))
            }
            RepeatableAction::ToggleCharCase { count } => {
                self.toggle_inline_case(rope, override_count.unwrap_or(count))
            }
        }
    }

    fn finish_dot_change(
        &mut self,
        rope: &mut Rope,
        inserted_text: &str,
        pre_effect: ModalEffect,
        recorded: RepeatableAction,
    ) -> ModalEffect {
        let insert_start = self.cursor_byte;
        if !inserted_text.is_empty() {
            rope.insert(insert_start, inserted_text);
            self.cursor_byte = insert_start + inserted_text.len();
            self.changes.record(insert_start);
        }
        let line_start = line_byte_bounds(rope, rope.byte_to_line(self.cursor_byte)).start;
        if self.cursor_byte > line_start {
            self.cursor_byte = prev_char_boundary(rope, self.cursor_byte);
        }
        self.cursor_byte = clamp_normal_cursor(rope, self.cursor_byte);
        self.active_insert = None;
        self.mode = VimMode::Normal;
        self.last_action = Some(recorded);

        let (range_start, deleted_bytes, pre_inserted) = match pre_effect {
            ModalEffect::BufferEdited {
                range_start,
                deleted_bytes,
                inserted_bytes,
                ..
            } => (range_start, deleted_bytes, inserted_bytes),
            _ => (insert_start, 0, 0),
        };
        let inserted_bytes = pre_inserted + inserted_text.len();
        if deleted_bytes == 0 && inserted_bytes == 0 {
            return ModalEffect::CursorMoved {
                byte_offset: self.cursor_byte,
            };
        }
        ModalEffect::BufferEdited {
            cursor_byte: self.cursor_byte,
            range_start,
            deleted_bytes,
            inserted_bytes,
        }
    }
}

fn ctrl_direction(chord: KeyChord) -> Option<Direction> {
    match chord.ctrl_ascii_lower()? {
        'h' => Some(Direction::Left),
        'j' => Some(Direction::Down),
        'k' => Some(Direction::Up),
        'l' => Some(Direction::Right),
        _ => None,
    }
}

fn parse_text_object_kind(ch: char) -> Option<TextObjectKind> {
    match ch {
        'w' => Some(TextObjectKind::Word),
        'W' => Some(TextObjectKind::BigWord),
        '"' | '\'' | '`' => Some(TextObjectKind::Quote(ch)),
        '(' | ')' | 'b' => Some(TextObjectKind::Parens),
        '[' | ']' => Some(TextObjectKind::Brackets),
        '{' | '}' | 'B' => Some(TextObjectKind::Braces),
        '<' | '>' => Some(TextObjectKind::AngleBrackets),
        'p' => Some(TextObjectKind::Paragraph),
        'e' => Some(TextObjectKind::SubWord),
        'g' => Some(TextObjectKind::EntireBuffer),
        _ => None,
    }
}

fn resolve_lazyvim_leader(seq: &str) -> Option<LazyVimAction> {
    match seq {
        "," => Some(LazyVimAction::SwitchBuffer),
        "/" => Some(LazyVimAction::LiveGrep),
        "e" | "fe" => Some(LazyVimAction::FileExplorer),
        "ff" => Some(LazyVimAction::FindFiles),
        "fr" => Some(LazyVimAction::RecentFiles),
        "fb" => Some(LazyVimAction::SwitchBuffer),
        "bb" => Some(LazyVimAction::AlternateBuffer),
        "bd" => Some(LazyVimAction::DeleteBuffer),
        "gg" => Some(LazyVimAction::LazyGit),
        "gs" => Some(LazyVimAction::GitStatus),
        "sg" => Some(LazyVimAction::LiveGrep),
        "ss" => Some(LazyVimAction::GotoSymbol),
        "st" => Some(LazyVimAction::SearchTodos),
        "ca" => Some(LazyVimAction::CodeAction),
        "cf" => Some(LazyVimAction::FormatDocument),
        "cr" => Some(LazyVimAction::RenameSymbol),
        "xx" | "xX" => Some(LazyVimAction::Diagnostics),
        "qq" => Some(LazyVimAction::QuitAll),
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() && s.as_bytes()[0] != b'0' => {
            Some(LazyVimAction::HarpoonJump(s.as_bytes()[0] - b'0'))
        }
        s if s.starts_with('u') && s.chars().count() == 2 => {
            let key_ch = s.chars().nth(1)?;
            UiToggle::from_leader_key(key_ch).map(LazyVimAction::ToggleUi)
        }
        s if s.starts_with('w') && s.chars().count() == 2 => {
            let key_ch = s.chars().nth(1)?;
            Some(LazyVimAction::WindowCommand(key_ch))
        }
        _ => None,
    }
}

fn line_range_for_delete(
    rope: &Rope,
    start_line: usize,
    end_line: usize,
    operator: Operator,
) -> Range<usize> {
    let mut start = line_byte_bounds(rope, start_line).start;
    let end = if operator == Operator::Change {
        line_content_bounds(rope, end_line).end
    } else {
        line_byte_bounds(rope, end_line).end
    };

    // When deleting the last line(s) that lack a trailing `\n`, also consume the preceding `\n`
    // so no dangling empty line remains (matches Vim `dd` on the last line).
    if operator == Operator::Delete && start_line > 0 && end == rope.len_bytes() {
        let slice = rope.slice(start..end);
        if !slice.ends_with('\n') && start > 0 {
            let prev = prev_char_boundary(rope, start);
            if rope.slice(prev..start) == "\n" {
                start = prev;
                if start > 0 {
                    let maybe_cr = prev_char_boundary(rope, start);
                    if rope.slice(maybe_cr..start) == "\r" {
                        start = maybe_cr;
                    }
                }
            }
        }
    }

    start..end
}

fn payload_last_char_offset(s: &str) -> usize {
    match s.chars().next_back() {
        Some(ch) => s.len().saturating_sub(ch.len_utf8()),
        None => 0,
    }
}

fn indent_block(block: &str, width: usize) -> String {
    let pad: String = std::iter::repeat_n(' ', width).collect();
    let mut out = String::with_capacity(block.len() + width * 4);
    for chunk in block.split_inclusive('\n') {
        let is_blank = chunk
            .trim_end_matches(['\r', '\n'])
            .chars()
            .all(char::is_whitespace);
        if !is_blank {
            out.push_str(&pad);
        }
        out.push_str(chunk);
    }
    out
}

fn outdent_block(block: &str, width: usize) -> String {
    let mut out = String::with_capacity(block.len());
    for chunk in block.split_inclusive('\n') {
        if let Some(stripped) = chunk.strip_prefix('\t') {
            out.push_str(stripped);
            continue;
        }
        let removable = chunk.bytes().take(width).take_while(|&b| b == b' ').count();
        out.push_str(&chunk[removable..]);
    }
    out
}

fn toggle_comment_block(block: &str, prefix: &str) -> String {
    let trimmed_prefix = prefix.trim_end();
    if trimmed_prefix.is_empty() {
        return block.to_owned();
    }

    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let non_empty: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return block.to_owned();
    }

    let all_commented = non_empty
        .iter()
        .all(|l| l.trim_start().starts_with(trimmed_prefix));

    let min_indent = non_empty
        .iter()
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);

    let mut out = String::with_capacity(block.len() + lines.len() * prefix.len());
    for line in lines {
        if line.trim().is_empty() {
            out.push_str(line);
            continue;
        }
        if all_commented {
            let ws_len = line.len() - line.trim_start().len();
            out.push_str(&line[..ws_len]);
            let rest = &line[ws_len..];
            if let Some(stripped) = rest.strip_prefix(prefix) {
                out.push_str(stripped);
            } else if let Some(stripped) = rest.strip_prefix(trimmed_prefix) {
                out.push_str(stripped);
            } else {
                out.push_str(rest);
            }
        } else {
            let mut split_at = min_indent.min(line.len());
            while split_at > 0 && !line.is_char_boundary(split_at) {
                split_at -= 1;
            }
            out.push_str(&line[..split_at]);
            out.push_str(prefix);
            out.push_str(&line[split_at..]);
        }
    }
    out
}

fn toggle_case_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_uppercase() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else if ch.is_lowercase() {
            for uc in ch.to_uppercase() {
                out.push(uc);
            }
        } else {
            out.push(ch);
        }
    }
    out
}
