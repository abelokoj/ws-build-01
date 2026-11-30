//! Modal input profiles, Vim/Neovim modes, key chords, and Zero-Collision Chrome Arbitration.
//!
//! Defines the 3-tier input profile selector ([`InputProfile`]), the full 10+ mode Vim/Neovim
//! state enumeration ([`VimMode`]) with cursor shapes and statusline labels, and [`arbitrate_key`]
//! which deterministically routes every keystroke between the modal engine, shell chrome, and the
//! focused surface without keybinding collisions.

use serde::{Deserialize, Serialize};

/// Three-tier input mode selector controlling how Ecclesia interprets keystrokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum InputProfile {
    /// Standard CUA / VS Code keybindings with no modal state machine.
    #[default]
    StandardVsCode,
    /// Full Vim / Neovim + LazyVim modal editing with Vim bindings in every editor mode.
    VimLazyVim,
    /// Modal Normal/Visual/OperatorPending editing paired with CUA shortcuts in Insert mode.
    Hybrid,
}

impl InputProfile {
    /// Human-readable display label for settings and status bars.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::StandardVsCode => "Standard (VS Code)",
            Self::VimLazyVim => "Vim / LazyVim",
            Self::Hybrid => "Hybrid (Vim + CUA Insert)",
        }
    }

    /// Returns `true` when this profile activates the native modal finite-state machine.
    #[must_use]
    pub const fn uses_modal_fsm(self) -> bool {
        matches!(self, Self::VimLazyVim | Self::Hybrid)
    }

    /// Returns `true` when Insert-like modes delegate standard CUA chords to the editor surface.
    #[must_use]
    pub const fn uses_cua_in_insert(self) -> bool {
        matches!(self, Self::Hybrid)
    }
}

/// Visual cursor geometry rendered in the editor canvas for a given [`VimMode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CursorShape {
    /// Full cell block cursor (Normal, Visual, Select, Terminal).
    #[default]
    Block,
    /// Thin vertical I-beam cursor (Insert, CommandLine).
    Bar,
    /// Horizontal bottom underline cursor (Replace, VirtualReplace).
    Underline,
    /// Half-height lower block cursor (OperatorPending).
    HalfBlock,
}

/// Native Vim/Neovim modal editing states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VimMode {
    /// Default navigation and command mode.
    #[default]
    Normal,
    /// Text insertion mode.
    Insert,
    /// Characterwise visual selection (`v`).
    VisualChar,
    /// Linewise visual selection (`V`).
    VisualLine,
    /// Blockwise / columnar visual selection (`<C-v>`).
    VisualBlock,
    /// Select mode (printable input replaces selection and enters Insert).
    Select,
    /// Overwrite character-by-character mode (`R`).
    Replace,
    /// Virtual-column overwrite mode (`gR`).
    VirtualReplace,
    /// Operator accepted, awaiting a motion or text object (`d`, `c`, `y`, `gc`, ...).
    OperatorPending,
    /// Ex command or search prompt mode (`:`, `/`, `?`).
    CommandLine,
    /// Integrated terminal pass-through mode (`:terminal`).
    Terminal,
}

impl VimMode {
    /// Short uppercase statusline badge matching Neovim / LazyVim lualine conventions.
    #[must_use]
    pub const fn statusline_label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::VisualChar => "VISUAL",
            Self::VisualLine => "V-LINE",
            Self::VisualBlock => "V-BLOCK",
            Self::Select => "SELECT",
            Self::Replace => "REPLACE",
            Self::VirtualReplace => "V-REPLACE",
            Self::OperatorPending => "O-PENDING",
            Self::CommandLine => "COMMAND",
            Self::Terminal => "TERMINAL",
        }
    }

    /// Returns the recommended [`CursorShape`] for this mode.
    #[must_use]
    pub const fn cursor_shape(self) -> CursorShape {
        match self {
            Self::Normal
            | Self::VisualChar
            | Self::VisualLine
            | Self::VisualBlock
            | Self::Select
            | Self::Terminal => CursorShape::Block,
            Self::Insert | Self::CommandLine => CursorShape::Bar,
            Self::Replace | Self::VirtualReplace => CursorShape::Underline,
            Self::OperatorPending => CursorShape::HalfBlock,
        }
    }

    /// Returns `true` for any visual selection mode (`VisualChar`, `VisualLine`, `VisualBlock`).
    #[must_use]
    pub const fn is_visual(self) -> bool {
        matches!(
            self,
            Self::VisualChar | Self::VisualLine | Self::VisualBlock
        )
    }

    /// Returns `true` for modes that directly type characters into the buffer.
    #[must_use]
    pub const fn is_insert_like(self) -> bool {
        matches!(self, Self::Insert | Self::Replace | Self::VirtualReplace)
    }
}

/// UI surface currently holding keyboard focus inside the Ecclesia window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FocusTarget {
    /// A code or prose editor buffer pane.
    #[default]
    EditorPane,
    /// An embedded Vivaldi-style web side panel or preview pane.
    WebPanel,
    /// An integrated terminal emulator pane.
    TerminalPane,
    /// Shell chrome controls (address bar, Quick Commands, tab strip, toolbar).
    ChromeToolbar,
}

/// Logical non-modifier key identifier used inside [`KeyChord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    /// Any Unicode character key (including `' '` for Space).
    Char(char),
    /// Function key (`1..=24` for `F1..=F24`).
    Function(u8),
    /// Escape key (`<Esc>`).
    Escape,
    /// Enter / Return key (`<CR>`).
    Enter,
    /// Tab key (`<Tab>`).
    Tab,
    /// Backspace key (`<BS>`).
    Backspace,
    /// Forward delete key (`<Del>`).
    Delete,
    /// Up arrow key.
    Up,
    /// Down arrow key.
    Down,
    /// Left arrow key.
    Left,
    /// Right arrow key.
    Right,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
}

/// A normalized keyboard event consisting of a [`Key`] and its modifier flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    /// Primary logical key pressed.
    pub key: Key,
    /// Whether Control is held.
    pub ctrl: bool,
    /// Whether Alt / Option is held.
    pub alt: bool,
    /// Whether Shift is held.
    pub shift: bool,
    /// Whether Meta / Super / Command is held.
    pub meta: bool,
}

impl KeyChord {
    /// Creates an unmodified [`KeyChord`] for `key`.
    #[must_use]
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    /// Creates an unmodified character [`KeyChord`].
    #[must_use]
    pub const fn char(ch: char) -> Self {
        Self::plain(Key::Char(ch))
    }

    /// Creates a `Ctrl+<ch>` chord.
    #[must_use]
    pub const fn ctrl(ch: char) -> Self {
        Self {
            key: Key::Char(ch),
            ctrl: true,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    /// Creates an `Alt+<ch>` chord.
    #[must_use]
    pub const fn alt(ch: char) -> Self {
        Self {
            key: Key::Char(ch),
            ctrl: false,
            alt: true,
            shift: false,
            meta: false,
        }
    }

    /// Creates a function-key chord (`F1`..`F24`).
    #[must_use]
    pub const fn function(n: u8) -> Self {
        Self::plain(Key::Function(n))
    }

    /// Creates an unmodified `<Esc>` chord.
    #[must_use]
    pub const fn escape() -> Self {
        Self::plain(Key::Escape)
    }

    /// Creates an unmodified `<CR>` chord.
    #[must_use]
    pub const fn enter() -> Self {
        Self::plain(Key::Enter)
    }

    /// Creates an unmodified `<Tab>` chord.
    #[must_use]
    pub const fn tab() -> Self {
        Self::plain(Key::Tab)
    }

    /// Creates an unmodified `<BS>` chord.
    #[must_use]
    pub const fn backspace() -> Self {
        Self::plain(Key::Backspace)
    }

    /// Returns a copy of this chord with Shift enabled.
    #[must_use]
    pub const fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }

    /// Returns a copy of this chord with Control enabled.
    #[must_use]
    pub const fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    /// Returns a copy of this chord with Alt enabled.
    #[must_use]
    pub const fn with_alt(mut self) -> Self {
        self.alt = true;
        self
    }

    /// Returns a copy of this chord with Meta enabled.
    #[must_use]
    pub const fn with_meta(mut self) -> Self {
        self.meta = true;
        self
    }

    /// Returns `true` when Control, Alt, and Meta are all released (Shift may be held for uppercase).
    #[must_use]
    pub const fn is_unmodified(self) -> bool {
        !self.ctrl && !self.alt && !self.meta
    }

    /// Returns `true` when Control is the sole active modifier.
    #[must_use]
    pub const fn is_ctrl_only(self) -> bool {
        self.ctrl && !self.alt && !self.meta && !self.shift
    }

    /// Returns `true` when Alt is the sole active modifier.
    #[must_use]
    pub const fn is_alt_only(self) -> bool {
        self.alt && !self.ctrl && !self.meta && !self.shift
    }

    /// Returns the lowercased ASCII character if this chord is a `Ctrl+<char>` (no Alt/Meta/Shift).
    #[must_use]
    pub const fn ctrl_ascii_lower(self) -> Option<char> {
        if self.is_ctrl_only()
            && let Key::Char(ch) = self.key
        {
            return Some(ch.to_ascii_lowercase());
        }
        None
    }
}

/// Routing destination chosen by [`arbitrate_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyRoute {
    /// Route to the native Vim/LazyVim modal finite-state machine.
    ModalEngine,
    /// Route to the Ecclesia shell chrome (Quick Commands, workspaces, panels, tabs).
    ShellChrome,
    /// Pass directly to the focused surface (standard text input, web view, or terminal PTY).
    PassThrough,
}

/// Arbitrates a single [`KeyChord`] according to the Zero-Collision Chrome Arbitration Table.
///
/// Guarantees:
/// - `F2` (Quick Commands) and `F4` (Side Panel toggle) always route to [`KeyRoute::ShellChrome`].
/// - `Alt+1`..`Alt+9` (Workspace switcher) always route to [`KeyRoute::ShellChrome`].
/// - `<C-w>` routes to [`KeyRoute::ModalEngine`] in [`FocusTarget::EditorPane`] under modal
///   profiles, and to [`KeyRoute::ShellChrome`] in [`FocusTarget::WebPanel`] (or under
///   [`InputProfile::StandardVsCode`]).
/// - `<C-h>`, `<C-j>`, `<C-k>`, `<C-l>` route to [`KeyRoute::ModalEngine`] for seamless
///   directional split navigation under [`InputProfile::VimLazyVim`] and [`InputProfile::Hybrid`].
/// - In [`InputProfile::Hybrid`] during Insert-like modes, standard CUA shortcuts (`Ctrl+C/V/X/Z/Y/A/S/F`,
///   `Ctrl+Shift+Z`) pass directly through to the editor surface while modal navigation stays active.
#[must_use]
pub fn arbitrate_key(
    profile: InputProfile,
    mode: VimMode,
    focus: FocusTarget,
    chord: KeyChord,
) -> KeyRoute {
    // 1. Universal Shell Chrome hotkeys (zero-collision across all profiles, modes, and panes).
    if is_universal_shell_chrome(chord) {
        return KeyRoute::ShellChrome;
    }

    // 2. Chrome toolbar always owns its input.
    if focus == FocusTarget::ChromeToolbar {
        return KeyRoute::ShellChrome;
    }

    // 3. Directional split navigation (<C-h/j/k/l>) under modal profiles across all content panes.
    if profile.uses_modal_fsm() && is_directional_split_nav(chord) {
        return KeyRoute::ModalEngine;
    }

    // 4. Focus-specific arbitration.
    match focus {
        FocusTarget::WebPanel => {
            if chord.ctrl_ascii_lower() == Some('w') {
                KeyRoute::ShellChrome
            } else {
                KeyRoute::PassThrough
            }
        }
        FocusTarget::TerminalPane => {
            if !profile.uses_modal_fsm() {
                return KeyRoute::PassThrough;
            }
            if chord.ctrl_ascii_lower() == Some('\\') || mode != VimMode::Terminal {
                KeyRoute::ModalEngine
            } else {
                KeyRoute::PassThrough
            }
        }
        FocusTarget::EditorPane => match profile {
            InputProfile::StandardVsCode => {
                if chord.ctrl_ascii_lower() == Some('w') {
                    KeyRoute::ShellChrome
                } else {
                    KeyRoute::PassThrough
                }
            }
            InputProfile::VimLazyVim => KeyRoute::ModalEngine,
            InputProfile::Hybrid => {
                if mode.is_insert_like() && is_hybrid_cua_shortcut(chord) {
                    KeyRoute::PassThrough
                } else {
                    KeyRoute::ModalEngine
                }
            }
        },
        FocusTarget::ChromeToolbar => KeyRoute::ShellChrome,
    }
}

/// Returns `true` for universal Vivaldi-inspired shell chrome hotkeys.
const fn is_universal_shell_chrome(chord: KeyChord) -> bool {
    // F2 (Quick Commands) and F4 (Side Panel) are always owned by shell chrome.
    if matches!(chord.key, Key::Function(2 | 4)) && !chord.ctrl && !chord.alt && !chord.meta {
        return true;
    }

    // Alt+1..Alt+9 workspace / tab stack switching is always owned by shell chrome.
    if chord.is_alt_only()
        && let Key::Char(ch) = chord.key
        && matches!(ch, '1'..='9')
    {
        return true;
    }

    // Ctrl+Tab / Ctrl+Shift+Tab tab stack cycling is always owned by shell chrome.
    if matches!(chord.key, Key::Tab) && chord.ctrl && !chord.alt && !chord.meta {
        return true;
    }

    // Ctrl+Shift+P (Command Palette) and Ctrl+Shift+B (Break Mode).
    if chord.ctrl
        && chord.shift
        && !chord.alt
        && !chord.meta
        && let Key::Char(ch) = chord.key
        && matches!(ch.to_ascii_lowercase(), 'p' | 'b')
    {
        return true;
    }

    false
}

/// Returns `true` for `<C-h>`, `<C-j>`, `<C-k>`, or `<C-l>`.
const fn is_directional_split_nav(chord: KeyChord) -> bool {
    matches!(chord.ctrl_ascii_lower(), Some('h' | 'j' | 'k' | 'l'))
}

/// Returns `true` for CUA editing shortcuts honored in [`InputProfile::Hybrid`] Insert mode.
const fn is_hybrid_cua_shortcut(chord: KeyChord) -> bool {
    if chord.ctrl
        && !chord.alt
        && !chord.meta
        && let Key::Char(ch) = chord.key
    {
        let lower = ch.to_ascii_lowercase();
        if !chord.shift {
            return matches!(lower, 'c' | 'v' | 'x' | 'z' | 'y' | 'a' | 's' | 'f');
        }
        // Ctrl+Shift+Z (Redo)
        return lower == 'z';
    }
    if chord.meta
        && !chord.ctrl
        && !chord.alt
        && let Key::Char(ch) = chord.key
    {
        let lower = ch.to_ascii_lowercase();
        if !chord.shift {
            return matches!(lower, 'c' | 'v' | 'x' | 'z' | 'a' | 's' | 'f');
        }
        return lower == 'z';
    }
    false
}
