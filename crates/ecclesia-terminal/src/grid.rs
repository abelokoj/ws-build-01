//! VT100/xterm/256-color/TrueColor terminal screen grid and searchable
//! ring-buffer scrollback backed by [`vte::Parser`].

use std::collections::VecDeque;
use std::fmt;

use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use vte::{Params, Parser, Perform};

use crate::shell_integration::{
    CommandDecoration, Osc8Hyperlink, ShellIntegrationState, parse_osc8_hyperlink,
};

/// Default maximum number of scrollback lines retained in the ring buffer.
pub const DEFAULT_SCROLLBACK_LIMIT: usize = 50_000;

/// Maximum number of distinct OSC 8 hyperlinks retained in the intern table.
const MAX_HYPERLINKS: usize = 65_536;

/// Maximum number of regex matches returned by [`TerminalBuffer::search_scrollback`].
pub const MAX_SEARCH_MATCHES: usize = 10_000;

/// Terminal cell foreground or background color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TermColor {
    /// Theme default foreground color.
    #[default]
    DefaultFg,
    /// Theme default background color.
    DefaultBg,
    /// Standard 16-color or 256-color palette index (`0..=255`).
    Indexed(u8),
    /// 24-bit TrueColor RGB triplet.
    Rgb(u8, u8, u8),
}

/// Visual SGR text attributes for a single [`TermCell`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CellAttrs {
    /// Bold / high-intensity weight (`SGR 1`).
    pub bold: bool,
    /// Italic slant (`SGR 3`).
    pub italic: bool,
    /// Underline decoration (`SGR 4`).
    pub underline: bool,
    /// Faint / dim intensity (`SGR 2`).
    pub dim: bool,
    /// Swapped foreground and background (`SGR 7`).
    pub inverse: bool,
    /// Crossed-out / strikethrough decoration (`SGR 9`).
    pub strikethrough: bool,
}

impl CellAttrs {
    /// Returns `true` when no visual attributes are enabled.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.underline
            && !self.dim
            && !self.inverse
            && !self.strikethrough
    }

    /// Clears all visual attributes.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// A single character cell on the terminal screen or in scrollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermCell {
    /// Displayed Unicode scalar value (space `' '` when blank).
    pub ch: char,
    /// Cell foreground color.
    pub fg: TermColor,
    /// Cell background color.
    pub bg: TermColor,
    /// Visual SGR attributes active when the cell was written.
    pub attrs: CellAttrs,
    /// Optional index into the terminal's OSC 8 hyperlink table.
    pub hyperlink_id: Option<u32>,
}

impl Default for TermCell {
    fn default() -> Self {
        Self::blank()
    }
}

impl TermCell {
    /// Creates an empty space cell with default foreground/background colors.
    #[must_use]
    pub const fn blank() -> Self {
        Self {
            ch: ' ',
            fg: TermColor::DefaultFg,
            bg: TermColor::DefaultBg,
            attrs: CellAttrs {
                bold: false,
                italic: false,
                underline: false,
                dim: false,
                inverse: false,
                strikethrough: false,
            },
            hyperlink_id: None,
        }
    }

    /// Creates an empty space cell painted with the specified background color.
    #[must_use]
    pub const fn blank_with_bg(bg: TermColor) -> Self {
        Self {
            ch: ' ',
            fg: TermColor::DefaultFg,
            bg,
            attrs: CellAttrs {
                bold: false,
                italic: false,
                underline: false,
                dim: false,
                inverse: false,
                strikethrough: false,
            },
            hyperlink_id: None,
        }
    }
}

/// A single row of [`TermCell`] entries in the active grid or scrollback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermRow {
    /// Fixed-width sequence of cells for this row.
    pub cells: Vec<TermCell>,
    /// Whether this row soft-wrapped onto the following row.
    pub wrapped: bool,
}

impl TermRow {
    /// Allocates a blank row of `cols` cells with default colors.
    #[must_use]
    pub fn blank(cols: usize) -> Self {
        Self {
            cells: vec![TermCell::blank(); cols],
            wrapped: false,
        }
    }

    /// Allocates a blank row of `cols` cells filled with `bg`.
    #[must_use]
    pub fn blank_with_bg(cols: usize, bg: TermColor) -> Self {
        Self {
            cells: vec![TermCell::blank_with_bg(bg); cols],
            wrapped: false,
        }
    }

    /// Returns the number of columns in this row.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Returns `true` when this row has zero cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Extracts the row's text with trailing ASCII spaces trimmed.
    #[must_use]
    pub fn text(&self) -> String {
        let end = self
            .cells
            .iter()
            .rposition(|cell| cell.ch != ' ')
            .map_or(0, |idx| idx + 1);
        self.cells[..end].iter().map(|cell| cell.ch).collect()
    }

    /// Extracts all cell characters without trimming trailing spaces.
    #[must_use]
    pub fn full_text(&self) -> String {
        self.cells.iter().map(|cell| cell.ch).collect()
    }

    /// Clears cells in `start..end` (clamped to row length) using `bg`.
    pub fn clear_range(&mut self, start: usize, end: usize, bg: TermColor) {
        let len = self.cells.len();
        let lo = start.min(len);
        let hi = end.min(len);
        if lo >= hi {
            return;
        }
        for cell in &mut self.cells[lo..hi] {
            *cell = TermCell::blank_with_bg(bg);
        }
    }

    /// Resizes this row to `new_cols`, truncating or padding with blank cells.
    pub fn resize(&mut self, new_cols: usize) {
        self.cells.resize(new_cols, TermCell::blank());
    }
}

/// 0-based cursor coordinates within the active terminal screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CursorPos {
    /// 0-based active screen row (`0..rows`).
    pub row: usize,
    /// 0-based column (`0..cols`).
    pub col: usize,
}

/// Cursor visibility state controlled by DECTCEM (`CSI ? 25 h` / `CSI ? 25 l`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CursorVisibility {
    /// Cursor is visible (default).
    #[default]
    Visible,
    /// Cursor is hidden.
    Hidden,
}

/// Indicates whether a combined-buffer row resides in scrollback or the active viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowRegion {
    /// Row resides in the historical scrollback ring buffer.
    Scrollback,
    /// Row resides in the active viewport grid.
    ActiveScreen,
}

/// A regex search match located inside the terminal scrollback or active screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollbackMatch {
    /// 0-based row index in the current combined buffer (`0..total_rows()`).
    pub row: usize,
    /// Monotonic absolute row index including evicted scrollback lines.
    pub absolute_row: usize,
    /// Whether the matched row is in scrollback or the active viewport.
    pub region: RowRegion,
    /// Inclusive 0-based character column where the match starts.
    pub start_col: usize,
    /// Exclusive 0-based character column where the match ends.
    pub end_col: usize,
    /// Matched substring text.
    pub matched_text: String,
}

/// Error returned by terminal buffer operations.
#[derive(Debug, Error)]
pub enum TerminalError {
    /// Regex pattern passed to [`TerminalBuffer::search_scrollback`] failed to compile.
    #[error("invalid scrollback search regex: {0}")]
    InvalidSearchPattern(#[from] regex::Error),
}

/// Internal VT performer state separated from [`vte::Parser`] so `feed_bytes`
/// can borrow both cleanly without copies or interior mutability.
struct TerminalState {
    rows: usize,
    cols: usize,
    screen: Vec<TermRow>,
    scrollback: VecDeque<TermRow>,
    max_scrollback: usize,
    evicted_lines: usize,
    cursor: CursorPos,
    saved_cursor: Option<CursorPos>,
    cursor_visibility: CursorVisibility,
    pending_wrap: bool,
    fg: TermColor,
    bg: TermColor,
    attrs: CellAttrs,
    active_hyperlink: Option<u32>,
    hyperlinks: Vec<Osc8Hyperlink>,
    title: Option<String>,
    shell_integration: ShellIntegrationState,
    bell_count: u64,
}

impl TerminalState {
    fn new(rows: usize, cols: usize, max_scrollback: usize) -> Self {
        let rows = rows.max(1);
        let cols = cols.max(1);
        Self {
            rows,
            cols,
            screen: (0..rows).map(|_| TermRow::blank(cols)).collect(),
            scrollback: VecDeque::new(),
            max_scrollback,
            evicted_lines: 0,
            cursor: CursorPos::default(),
            saved_cursor: None,
            cursor_visibility: CursorVisibility::Visible,
            pending_wrap: false,
            fg: TermColor::DefaultFg,
            bg: TermColor::DefaultBg,
            attrs: CellAttrs::default(),
            active_hyperlink: None,
            hyperlinks: Vec::new(),
            title: None,
            shell_integration: ShellIntegrationState::new(),
            bell_count: 0,
        }
    }

    fn absolute_cursor_row(&self) -> usize {
        self.evicted_lines
            .saturating_add(self.scrollback.len())
            .saturating_add(self.cursor.row)
    }

    fn push_scrollback(&mut self, row: TermRow) {
        if self.max_scrollback == 0 {
            self.evicted_lines = self.evicted_lines.saturating_add(1);
            self.shell_integration.prune_before(self.evicted_lines);
            return;
        }
        if self.scrollback.len() >= self.max_scrollback {
            self.scrollback.pop_front();
            self.evicted_lines = self.evicted_lines.saturating_add(1);
            self.shell_integration.prune_before(self.evicted_lines);
        }
        self.scrollback.push_back(row);
    }

    fn scroll_up(&mut self, count: usize) {
        let steps = count.min(self.rows);
        for _ in 0..steps {
            if !self.screen.is_empty() {
                let evicted = self.screen.remove(0);
                self.push_scrollback(evicted);
            }
            self.screen.push(TermRow::blank_with_bg(self.cols, self.bg));
        }
    }

    fn scroll_down(&mut self, count: usize) {
        let steps = count.min(self.rows);
        for _ in 0..steps {
            self.screen.pop();
            self.screen
                .insert(0, TermRow::blank_with_bg(self.cols, self.bg));
        }
    }

    fn line_feed(&mut self) {
        if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        } else {
            self.scroll_up(1);
        }
    }

    fn reverse_index(&mut self) {
        if self.cursor.row > 0 {
            self.cursor.row -= 1;
        } else {
            self.scroll_down(1);
        }
    }

    fn reset(&mut self) {
        for row in &mut self.screen {
            *row = TermRow::blank(self.cols);
        }
        self.cursor = CursorPos::default();
        self.saved_cursor = None;
        self.cursor_visibility = CursorVisibility::Visible;
        self.pending_wrap = false;
        self.fg = TermColor::DefaultFg;
        self.bg = TermColor::DefaultBg;
        self.attrs.reset();
        self.active_hyperlink = None;
        self.compact_hyperlinks();
    }

    fn clear_scrollback(&mut self) {
        self.evicted_lines = self.evicted_lines.saturating_add(self.scrollback.len());
        self.scrollback.clear();
        self.shell_integration.prune_before(self.evicted_lines);
        self.compact_hyperlinks();
    }

    fn compact_hyperlinks(&mut self) {
        if self.hyperlinks.is_empty() {
            return;
        }
        let old_links = std::mem::take(&mut self.hyperlinks);
        let mut remap: Vec<Option<u32>> = vec![None; old_links.len()];
        let mut new_links: Vec<Osc8Hyperlink> = Vec::new();
        let mut map_id = |id_opt: &mut Option<u32>| {
            let Some(old_id) = *id_opt else {
                return;
            };
            let Ok(old_idx) = usize::try_from(old_id) else {
                *id_opt = None;
                return;
            };
            let Some(slot) = remap.get_mut(old_idx) else {
                *id_opt = None;
                return;
            };
            if let Some(mapped) = *slot {
                *id_opt = Some(mapped);
            } else if let Some(link) = old_links.get(old_idx)
                && let Ok(new_id) = u32::try_from(new_links.len())
            {
                new_links.push(link.clone());
                *slot = Some(new_id);
                *id_opt = Some(new_id);
            } else {
                *id_opt = None;
            }
        };

        for row in &mut self.scrollback {
            for cell in &mut row.cells {
                map_id(&mut cell.hyperlink_id);
            }
        }
        for row in &mut self.screen {
            for cell in &mut row.cells {
                map_id(&mut cell.hyperlink_id);
            }
        }
        map_id(&mut self.active_hyperlink);
        self.hyperlinks = new_links;
    }

    fn resize(&mut self, new_rows: usize, new_cols: usize) {
        let new_rows = new_rows.max(1);
        let new_cols = new_cols.max(1);

        for row in &mut self.screen {
            row.resize(new_cols);
        }

        if new_rows < self.rows {
            while self.screen.len() > new_rows {
                if self.cursor.row >= new_rows {
                    let top = self.screen.remove(0);
                    self.push_scrollback(top);
                    self.cursor.row = self.cursor.row.saturating_sub(1);
                } else {
                    self.screen.pop();
                }
            }
        } else if new_rows > self.rows {
            while self.screen.len() < new_rows {
                self.screen.push(TermRow::blank(new_cols));
            }
        }

        self.rows = new_rows;
        self.cols = new_cols;
        self.cursor.row = self.cursor.row.min(new_rows - 1);
        self.cursor.col = self.cursor.col.min(new_cols - 1);
        self.pending_wrap = false;
    }

    fn erase_in_display(&mut self, mode: u16) {
        match mode {
            0 => {
                // Cursor to end of screen.
                if let Some(row) = self.screen.get_mut(self.cursor.row) {
                    row.clear_range(self.cursor.col, self.cols, self.bg);
                    row.wrapped = false;
                }
                for row in self.screen.iter_mut().skip(self.cursor.row + 1) {
                    *row = TermRow::blank_with_bg(self.cols, self.bg);
                }
            }
            1 => {
                // Start of screen to cursor (inclusive).
                for row in self.screen.iter_mut().take(self.cursor.row) {
                    *row = TermRow::blank_with_bg(self.cols, self.bg);
                }
                if let Some(row) = self.screen.get_mut(self.cursor.row) {
                    row.clear_range(0, self.cursor.col.saturating_add(1).min(self.cols), self.bg);
                }
            }
            2 => {
                // Entire screen.
                for row in &mut self.screen {
                    *row = TermRow::blank_with_bg(self.cols, self.bg);
                }
            }
            3 => {
                // Entire screen + scrollback.
                for row in &mut self.screen {
                    *row = TermRow::blank_with_bg(self.cols, self.bg);
                }
                self.clear_scrollback();
            }
            _ => {}
        }
    }

    fn erase_in_line(&mut self, mode: u16) {
        let Some(row) = self.screen.get_mut(self.cursor.row) else {
            return;
        };
        match mode {
            0 => {
                row.clear_range(self.cursor.col, self.cols, self.bg);
                row.wrapped = false;
            }
            1 => {
                row.clear_range(0, self.cursor.col.saturating_add(1).min(self.cols), self.bg);
            }
            2 => {
                row.clear_range(0, self.cols, self.bg);
                row.wrapped = false;
            }
            _ => {}
        }
    }

    fn apply_sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.fg = TermColor::DefaultFg;
            self.bg = TermColor::DefaultBg;
            self.attrs.reset();
            return;
        }

        let mut iter = params.iter();
        while let Some(param) = iter.next() {
            let code = param.first().copied().unwrap_or(0);
            match code {
                0 => {
                    self.fg = TermColor::DefaultFg;
                    self.bg = TermColor::DefaultBg;
                    self.attrs.reset();
                }
                1 => self.attrs.bold = true,
                2 => self.attrs.dim = true,
                3 => self.attrs.italic = true,
                4 => {
                    self.attrs.underline = param.get(1).copied() != Some(0);
                }
                7 => self.attrs.inverse = true,
                9 => self.attrs.strikethrough = true,
                22 => {
                    self.attrs.bold = false;
                    self.attrs.dim = false;
                }
                23 => self.attrs.italic = false,
                24 => self.attrs.underline = false,
                27 => self.attrs.inverse = false,
                29 => self.attrs.strikethrough = false,
                30..=37 => self.fg = TermColor::Indexed((code - 30) as u8),
                38 => {
                    if let Some(color) = parse_extended_color(param, &mut iter) {
                        self.fg = color;
                    }
                }
                39 => self.fg = TermColor::DefaultFg,
                40..=47 => self.bg = TermColor::Indexed((code - 40) as u8),
                48 => {
                    if let Some(color) = parse_extended_color(param, &mut iter) {
                        self.bg = color;
                    }
                }
                49 => self.bg = TermColor::DefaultBg,
                90..=97 => self.fg = TermColor::Indexed((code - 90 + 8) as u8),
                100..=107 => self.bg = TermColor::Indexed((code - 100 + 8) as u8),
                _ => {}
            }
        }
    }

    fn intern_hyperlink(&mut self, link: Osc8Hyperlink) -> Option<u32> {
        if let Some(last) = self.hyperlinks.last()
            && *last == link
            && let Ok(idx) = u32::try_from(self.hyperlinks.len() - 1)
        {
            return Some(idx);
        }
        if self.hyperlinks.len() >= MAX_HYPERLINKS {
            self.compact_hyperlinks();
            if self.hyperlinks.len() >= MAX_HYPERLINKS {
                return None;
            }
        }
        let id = u32::try_from(self.hyperlinks.len()).ok()?;
        self.hyperlinks.push(link);
        Some(id)
    }
}

fn parse_extended_color<'a, I>(param: &[u16], iter: &mut I) -> Option<TermColor>
where
    I: Iterator<Item = &'a [u16]>,
{
    // Colon-delimited subparameters: `38:5:N`, `38:2::R:G:B`, or `38:2:R:G:B`.
    if param.len() >= 2 {
        return match param[1] {
            5 if param.len() >= 3 => Some(TermColor::Indexed(param[2].min(255) as u8)),
            2 if param.len() >= 6 => Some(TermColor::Rgb(
                param[3].min(255) as u8,
                param[4].min(255) as u8,
                param[5].min(255) as u8,
            )),
            2 if param.len() >= 5 => Some(TermColor::Rgb(
                param[2].min(255) as u8,
                param[3].min(255) as u8,
                param[4].min(255) as u8,
            )),
            _ => None,
        };
    }

    // Semicolon-delimited parameters: `38;5;N` or `38;2;R;G;B`.
    let mode = iter.next()?.first().copied().unwrap_or(0);
    match mode {
        5 => {
            let idx = iter.next()?.first().copied().unwrap_or(0);
            Some(TermColor::Indexed(idx.min(255) as u8))
        }
        2 => {
            let r = iter.next()?.first().copied().unwrap_or(0);
            let g = iter.next()?.first().copied().unwrap_or(0);
            let b = iter.next()?.first().copied().unwrap_or(0);
            Some(TermColor::Rgb(
                r.min(255) as u8,
                g.min(255) as u8,
                b.min(255) as u8,
            ))
        }
        _ => None,
    }
}

fn csi_param_at(params: &Params, index: usize) -> Option<u16> {
    params.iter().nth(index).and_then(|p| p.first().copied())
}

fn csi_count(params: &Params, index: usize, default: usize) -> usize {
    match csi_param_at(params, index) {
        Some(0) | None => default,
        Some(n) => usize::from(n),
    }
}

impl Perform for TerminalState {
    fn print(&mut self, c: char) {
        if self.pending_wrap {
            if let Some(row) = self.screen.get_mut(self.cursor.row) {
                row.wrapped = true;
            }
            self.pending_wrap = false;
            self.cursor.col = 0;
            self.line_feed();
        }

        if let Some(row) = self.screen.get_mut(self.cursor.row)
            && let Some(cell) = row.cells.get_mut(self.cursor.col)
        {
            *cell = TermCell {
                ch: c,
                fg: self.fg,
                bg: self.bg,
                attrs: self.attrs,
                hyperlink_id: self.active_hyperlink,
            };
        }

        if self.cursor.col.saturating_add(1) >= self.cols {
            self.pending_wrap = true;
        } else {
            self.cursor.col = self.cursor.col.saturating_add(1);
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => {
                self.bell_count = self.bell_count.saturating_add(1);
            }
            0x08 => {
                self.pending_wrap = false;
                self.cursor.col = self.cursor.col.saturating_sub(1);
            }
            0x09 => {
                self.pending_wrap = false;
                let next_tab = ((self.cursor.col / 8) + 1) * 8;
                self.cursor.col = next_tab.min(self.cols - 1);
            }
            0x0A..=0x0C => {
                self.pending_wrap = false;
                self.line_feed();
            }
            0x0D => {
                self.pending_wrap = false;
                self.cursor.col = 0;
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        let Some(first) = params.first().and_then(|b| std::str::from_utf8(b).ok()) else {
            return;
        };

        match first {
            "0" | "2" => {
                if params.len() >= 2 {
                    let mut parts = Vec::with_capacity(params.len() - 1);
                    let mut all_utf8 = true;
                    for seg in &params[1..] {
                        if let Ok(s) = std::str::from_utf8(seg) {
                            parts.push(s);
                        } else {
                            all_utf8 = false;
                            break;
                        }
                    }
                    if all_utf8 {
                        self.title = Some(parts.join(";"));
                    }
                }
            }
            "8" => {
                if let Some(parsed) = parse_osc8_hyperlink(params) {
                    self.active_hyperlink = parsed.and_then(|link| self.intern_hyperlink(link));
                }
            }
            "7" | "133" | "633" => {
                let abs_row = self.absolute_cursor_row();
                let _ = self.shell_integration.handle_osc(params, abs_row);
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }

        // DEC private modes (`CSI ? ... h / l`).
        if intermediates == b"?" {
            match action {
                'h' => {
                    for p in params.iter() {
                        if p.first().copied() == Some(25) {
                            self.cursor_visibility = CursorVisibility::Visible;
                        }
                    }
                }
                'l' => {
                    for p in params.iter() {
                        if p.first().copied() == Some(25) {
                            self.cursor_visibility = CursorVisibility::Hidden;
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        if !intermediates.is_empty() {
            return;
        }

        match action {
            'A' => {
                let n = csi_count(params, 0, 1);
                self.cursor.row = self.cursor.row.saturating_sub(n);
                self.pending_wrap = false;
            }
            'B' => {
                let n = csi_count(params, 0, 1);
                self.cursor.row = self.cursor.row.saturating_add(n).min(self.rows - 1);
                self.pending_wrap = false;
            }
            'C' => {
                let n = csi_count(params, 0, 1);
                self.cursor.col = self.cursor.col.saturating_add(n).min(self.cols - 1);
                self.pending_wrap = false;
            }
            'D' => {
                let n = csi_count(params, 0, 1);
                self.cursor.col = self.cursor.col.saturating_sub(n);
                self.pending_wrap = false;
            }
            'E' => {
                let n = csi_count(params, 0, 1);
                self.cursor.row = self.cursor.row.saturating_add(n).min(self.rows - 1);
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            'F' => {
                let n = csi_count(params, 0, 1);
                self.cursor.row = self.cursor.row.saturating_sub(n);
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            'G' => {
                let col_1based = csi_count(params, 0, 1);
                self.cursor.col = col_1based.saturating_sub(1).min(self.cols - 1);
                self.pending_wrap = false;
            }
            'd' => {
                let row_1based = csi_count(params, 0, 1);
                self.cursor.row = row_1based.saturating_sub(1).min(self.rows - 1);
                self.pending_wrap = false;
            }
            'H' | 'f' => {
                let row_1based = csi_count(params, 0, 1);
                let col_1based = csi_count(params, 1, 1);
                self.cursor.row = row_1based.saturating_sub(1).min(self.rows - 1);
                self.cursor.col = col_1based.saturating_sub(1).min(self.cols - 1);
                self.pending_wrap = false;
            }
            'J' => {
                let mode = csi_param_at(params, 0).unwrap_or(0);
                self.erase_in_display(mode);
            }
            'K' => {
                let mode = csi_param_at(params, 0).unwrap_or(0);
                self.erase_in_line(mode);
            }
            'S' => {
                let n = csi_count(params, 0, 1);
                self.scroll_up(n);
            }
            'T' => {
                let n = csi_count(params, 0, 1);
                self.scroll_down(n);
            }
            'L' => {
                let n = csi_count(params, 0, 1).min(self.rows - self.cursor.row);
                for _ in 0..n {
                    self.screen.pop();
                    self.screen
                        .insert(self.cursor.row, TermRow::blank_with_bg(self.cols, self.bg));
                }
                self.pending_wrap = false;
            }
            'M' => {
                let n = csi_count(params, 0, 1).min(self.rows - self.cursor.row);
                for _ in 0..n {
                    if self.cursor.row < self.screen.len() {
                        self.screen.remove(self.cursor.row);
                        self.screen.push(TermRow::blank_with_bg(self.cols, self.bg));
                    }
                }
                self.pending_wrap = false;
            }
            'P' => {
                let n = csi_count(params, 0, 1);
                if let Some(row) = self.screen.get_mut(self.cursor.row) {
                    let count = n.min(self.cols.saturating_sub(self.cursor.col));
                    row.cells.drain(self.cursor.col..self.cursor.col + count);
                    row.cells
                        .resize(self.cols, TermCell::blank_with_bg(self.bg));
                }
                self.pending_wrap = false;
            }
            '@' => {
                let n = csi_count(params, 0, 1);
                if let Some(row) = self.screen.get_mut(self.cursor.row) {
                    let count = n.min(self.cols.saturating_sub(self.cursor.col));
                    for _ in 0..count {
                        row.cells
                            .insert(self.cursor.col, TermCell::blank_with_bg(self.bg));
                    }
                    row.cells.truncate(self.cols);
                }
                self.pending_wrap = false;
            }
            'X' => {
                let n = csi_count(params, 0, 1);
                if let Some(row) = self.screen.get_mut(self.cursor.row) {
                    row.clear_range(self.cursor.col, self.cursor.col.saturating_add(n), self.bg);
                }
            }
            's' => {
                self.saved_cursor = Some(self.cursor);
            }
            'u' => {
                if let Some(saved) = self.saved_cursor {
                    self.cursor.row = saved.row.min(self.rows - 1);
                    self.cursor.col = saved.col.min(self.cols - 1);
                    self.pending_wrap = false;
                }
            }
            'm' => self.apply_sgr(params),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => self.saved_cursor = Some(self.cursor),
            b'8' => {
                if let Some(saved) = self.saved_cursor {
                    self.cursor.row = saved.row.min(self.rows - 1);
                    self.cursor.col = saved.col.min(self.cols - 1);
                    self.pending_wrap = false;
                }
            }
            b'D' => {
                self.pending_wrap = false;
                self.line_feed();
            }
            b'E' => {
                self.pending_wrap = false;
                self.cursor.col = 0;
                self.line_feed();
            }
            b'M' => {
                self.pending_wrap = false;
                self.reverse_index();
            }
            b'c' => self.reset(),
            _ => {}
        }
    }
}

/// Complete virtual terminal screen buffer with ring-buffer scrollback,
/// ANSI/xterm parser state, OSC 8 hyperlink storage, and OSC 133/633 shell
/// integration tracking.
pub struct TerminalBuffer {
    state: TerminalState,
    parser: Parser,
}

impl fmt::Debug for TerminalBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalBuffer")
            .field("rows", &self.state.rows)
            .field("cols", &self.state.cols)
            .field("scrollback_len", &self.state.scrollback.len())
            .field("max_scrollback", &self.state.max_scrollback)
            .field("cursor", &self.state.cursor)
            .field("cursor_visibility", &self.state.cursor_visibility)
            .field("title", &self.state.title)
            .finish()
    }
}

impl TerminalBuffer {
    /// Creates a new `rows × cols` terminal buffer with the default
    /// [`DEFAULT_SCROLLBACK_LIMIT`] (50,000 lines).
    #[must_use]
    pub fn new(rows: usize, cols: usize) -> Self {
        Self::with_scrollback(rows, cols, DEFAULT_SCROLLBACK_LIMIT)
    }

    /// Creates a new `rows × cols` terminal buffer with a custom maximum
    /// scrollback ring-buffer capacity.
    #[must_use]
    pub fn with_scrollback(rows: usize, cols: usize, max_scrollback: usize) -> Self {
        Self {
            state: TerminalState::new(rows, cols, max_scrollback),
            parser: Parser::new(),
        }
    }

    /// Feeds raw PTY output bytes through the `vte` state machine into the grid.
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.state, bytes);
    }

    /// Resizes the active screen to `new_rows × new_cols` (clamped to at least `1 × 1`).
    pub fn resize(&mut self, new_rows: usize, new_cols: usize) {
        self.state.resize(new_rows, new_cols);
    }

    /// Resets the active screen, cursor, and SGR attributes without discarding scrollback.
    pub fn reset(&mut self) {
        self.state.reset();
    }

    /// Clears all lines stored in the scrollback ring buffer.
    pub fn clear_scrollback(&mut self) {
        self.state.clear_scrollback();
    }

    /// Returns the active viewport height in rows.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.state.rows
    }

    /// Returns the active viewport width in columns.
    #[must_use]
    pub const fn cols(&self) -> usize {
        self.state.cols
    }

    /// Returns the configured maximum scrollback line capacity.
    #[must_use]
    pub const fn max_scrollback(&self) -> usize {
        self.state.max_scrollback
    }

    /// Returns the current number of lines stored in the scrollback ring buffer.
    #[must_use]
    pub fn scrollback_len(&self) -> usize {
        self.state.scrollback.len()
    }

    /// Returns the total number of lines evicted from scrollback since creation.
    #[must_use]
    pub const fn evicted_lines(&self) -> usize {
        self.state.evicted_lines
    }

    /// Returns the total number of addressable rows across scrollback and active screen.
    #[must_use]
    pub fn total_rows(&self) -> usize {
        self.state.scrollback.len() + self.state.screen.len()
    }

    /// Returns the current 0-based cursor position in the active screen.
    #[must_use]
    pub const fn cursor(&self) -> CursorPos {
        self.state.cursor
    }

    /// Returns the monotonic absolute row index of the cursor.
    #[must_use]
    pub fn absolute_cursor_row(&self) -> usize {
        self.state.absolute_cursor_row()
    }

    /// Returns the current cursor visibility state.
    #[must_use]
    pub const fn cursor_visibility(&self) -> CursorVisibility {
        self.state.cursor_visibility
    }

    /// Returns the active viewport rows top-to-bottom.
    #[must_use]
    pub fn screen(&self) -> &[TermRow] {
        &self.state.screen
    }

    /// Returns a specific row from the active viewport (`0..rows()`).
    #[must_use]
    pub fn screen_row(&self, row: usize) -> Option<&TermRow> {
        self.state.screen.get(row)
    }

    /// Returns the historical scrollback ring buffer ordered oldest-to-newest.
    #[must_use]
    pub const fn scrollback(&self) -> &VecDeque<TermRow> {
        &self.state.scrollback
    }

    /// Returns a specific row from scrollback (`0..scrollback_len()`).
    #[must_use]
    pub fn scrollback_row(&self, index: usize) -> Option<&TermRow> {
        self.state.scrollback.get(index)
    }

    /// Returns a row by combined index (`0..total_rows()`), where
    /// `0..scrollback_len()` addresses scrollback and the remainder addresses
    /// the active screen.
    #[must_use]
    pub fn row(&self, combined_index: usize) -> Option<&TermRow> {
        let sb_len = self.state.scrollback.len();
        if combined_index < sb_len {
            self.state.scrollback.get(combined_index)
        } else {
            self.state.screen.get(combined_index - sb_len)
        }
    }

    /// Returns a row by monotonic absolute row index (such as one stored in a
    /// [`CommandDecoration`]), or `None` if that row has already been evicted.
    #[must_use]
    pub fn row_by_absolute(&self, absolute_row: usize) -> Option<&TermRow> {
        let combined = absolute_row.checked_sub(self.state.evicted_lines)?;
        self.row(combined)
    }

    /// Returns a reference to the cell at `(screen_row, col)` on the active screen.
    #[must_use]
    pub fn cell(&self, screen_row: usize, col: usize) -> Option<&TermCell> {
        self.state.screen.get(screen_row)?.cells.get(col)
    }

    /// Looks up an OSC 8 hyperlink by its interned identifier.
    #[must_use]
    pub fn hyperlink(&self, id: u32) -> Option<&Osc8Hyperlink> {
        let idx = usize::try_from(id).ok()?;
        self.state.hyperlinks.get(idx)
    }

    /// Returns the OSC 8 hyperlink attached to `(screen_row, col)`, if any.
    #[must_use]
    pub fn hyperlink_at(&self, screen_row: usize, col: usize) -> Option<&Osc8Hyperlink> {
        let id = self.cell(screen_row, col)?.hyperlink_id?;
        self.hyperlink(id)
    }

    /// Returns the most recent window title set by OSC 0 or OSC 2.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.state.title.as_deref()
    }

    /// Returns the cumulative number of BEL (`0x07`) control characters received.
    #[must_use]
    pub const fn bell_count(&self) -> u64 {
        self.state.bell_count
    }

    /// Returns a reference to the OSC 133 / OSC 633 / OSC 7 shell integration state.
    #[must_use]
    pub const fn shell_integration(&self) -> &ShellIntegrationState {
        &self.state.shell_integration
    }

    /// Extracts the joined output text for a recorded [`CommandDecoration`]
    /// (supports select-command-output in the terminal UI).
    #[must_use]
    pub fn extract_command_output(&self, decoration: &CommandDecoration) -> Option<String> {
        let range = decoration.output_row_range()?;
        let mut lines = Vec::new();
        for abs_row in range {
            if let Some(row) = self.row_by_absolute(abs_row) {
                lines.push(row.text());
            }
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// Searches all retained scrollback and active screen rows using a regular
    /// expression and returns every matching row/column span in order.
    ///
    /// # Errors
    ///
    /// Returns [`TerminalError::InvalidSearchPattern`] if `pattern` is not a valid regex.
    pub fn search_scrollback(&self, pattern: &str) -> Result<Vec<ScrollbackMatch>, TerminalError> {
        let re = Regex::new(pattern)?;
        let sb_len = self.state.scrollback.len();
        let mut matches = Vec::new();

        for (idx, row) in self
            .state
            .scrollback
            .iter()
            .chain(self.state.screen.iter())
            .enumerate()
        {
            let text = row.text();
            if text.is_empty() {
                continue;
            }
            let region = if idx < sb_len {
                RowRegion::Scrollback
            } else {
                RowRegion::ActiveScreen
            };
            let absolute_row = self.state.evicted_lines.saturating_add(idx);

            let mut prev_byte = 0usize;
            let mut prev_col = 0usize;
            for m in re.find_iter(&text) {
                if matches.len() >= MAX_SEARCH_MATCHES {
                    return Ok(matches);
                }
                let start_col = if m.start() >= prev_byte {
                    prev_col + text[prev_byte..m.start()].chars().count()
                } else {
                    text[..m.start()].chars().count()
                };
                let end_col = start_col + m.as_str().chars().count();
                prev_byte = m.end();
                prev_col = end_col;
                matches.push(ScrollbackMatch {
                    row: idx,
                    absolute_row,
                    region,
                    start_col,
                    end_col,
                    matched_text: m.as_str().to_string(),
                });
            }
        }

        Ok(matches)
    }
}
