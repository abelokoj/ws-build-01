//! Integrated GPU terminal engine for Ecclesia Editor.
//!
//! This crate provides the headless VT100/xterm/256-color/TrueColor terminal
//! screen grid, 50,000-line searchable ring-buffer scrollback, OSC 133 / OSC 633
//! / OSC 7 shell integration tracking, OSC 8 hyperlink & `file:line:col` link
//! detection, Kitty Graphics Protocol APC header parsing, and cross-platform
//! shell profile auto-detection.

pub mod grid;
pub mod profiles;
pub mod shell_integration;

pub use grid::{
    CellAttrs, CursorPos, CursorVisibility, DEFAULT_SCROLLBACK_LIMIT, MAX_SEARCH_MATCHES,
    RowRegion, ScrollbackMatch, TermCell, TermColor, TermRow, TerminalBuffer, TerminalError,
};
pub use profiles::{
    ShellKind, ShellProfile, TargetPlatform, detect_available_profiles, detect_profiles_with_paths,
    osc133_init_script,
};
pub use shell_integration::{
    CommandDecoration, CommandMark, CommandStatus, DEFAULT_MAX_DECORATIONS, KittyAction,
    KittyFormat, KittyGraphicsError, KittyGraphicsHeader, KittyTransmission, Osc8Hyperlink,
    ShellIntegrationState, ShellPhase, TerminalLink, TerminalLinkKind, detect_terminal_links,
    parse_kitty_graphics_header, parse_osc7_cwd, parse_osc8_hyperlink,
};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn sgr_truecolor_256color_and_attributes() {
        let mut term = TerminalBuffer::new(4, 40);
        term.feed_bytes(
            b"\x1b[1;3;4;7;38;2;255;128;64;48;5;235mHi\x1b[0m \x1b[91;104mB\x1b[2;9mD\x1b[38:2::10:20:30mC",
        );

        let h = term.cell(0, 0).unwrap();
        assert_eq!(h.ch, 'H');
        assert_eq!(h.fg, TermColor::Rgb(255, 128, 64));
        assert_eq!(h.bg, TermColor::Indexed(235));
        assert!(h.attrs.bold);
        assert!(h.attrs.italic);
        assert!(h.attrs.underline);
        assert!(h.attrs.inverse);
        assert!(!h.attrs.dim);
        assert!(!h.attrs.strikethrough);

        let space = term.cell(0, 2).unwrap();
        assert_eq!(space.ch, ' ');
        assert_eq!(space.fg, TermColor::DefaultFg);
        assert_eq!(space.bg, TermColor::DefaultBg);
        assert!(space.attrs.is_empty());

        let bright = term.cell(0, 3).unwrap();
        assert_eq!(bright.ch, 'B');
        assert_eq!(bright.fg, TermColor::Indexed(9));
        assert_eq!(bright.bg, TermColor::Indexed(12));

        let dim_strike = term.cell(0, 4).unwrap();
        assert_eq!(dim_strike.ch, 'D');
        assert!(dim_strike.attrs.dim);
        assert!(dim_strike.attrs.strikethrough);

        let colon_rgb = term.cell(0, 5).unwrap();
        assert_eq!(colon_rgb.ch, 'C');
        assert_eq!(colon_rgb.fg, TermColor::Rgb(10, 20, 30));
    }

    #[test]
    fn csi_cursor_movement_erase_and_visibility() {
        let mut term = TerminalBuffer::new(4, 10);
        term.feed_bytes(b"0123456789\r\nabcdefghij");
        // Move to row 1 (1-based), col 4 (1-based) -> (0, 3) and erase to end of line.
        term.feed_bytes(b"\x1b[1;4H\x1b[K");
        assert_eq!(term.screen_row(0).unwrap().text(), "012");

        // Move down 1, right 2 (to row 1, col 5) and write 'Z'.
        term.feed_bytes(b"\x1b[1B\x1b[2CZ");
        assert_eq!(term.cursor(), CursorPos { row: 1, col: 6 });
        assert_eq!(term.cell(1, 5).unwrap().ch, 'Z');

        // Move up 1, left 4 -> row 0, col 2.
        term.feed_bytes(b"\x1b[1A\x1b[4D");
        assert_eq!(term.cursor(), CursorPos { row: 0, col: 2 });

        // Hide and show cursor via DECTCEM.
        term.feed_bytes(b"\x1b[?25l");
        assert_eq!(term.cursor_visibility(), CursorVisibility::Hidden);
        term.feed_bytes(b"\x1b[?25h");
        assert_eq!(term.cursor_visibility(), CursorVisibility::Visible);

        // Erase entire screen (`CSI 2 J`).
        term.feed_bytes(b"\x1b[2J");
        for r in 0..term.rows() {
            assert_eq!(term.screen_row(r).unwrap().text(), "");
        }
    }

    #[test]
    fn line_wrapping_and_exact_width_pending_wrap() {
        let mut term = TerminalBuffer::new(3, 5);
        // Writing exactly 5 chars should NOT immediately advance to row 1 until another char arrives.
        term.feed_bytes(b"hello");
        assert_eq!(term.cursor(), CursorPos { row: 0, col: 4 });
        assert!(!term.screen_row(0).unwrap().wrapped);

        // Next printable char wraps onto row 1 and marks row 0 as wrapped.
        term.feed_bytes(b"world!");
        assert!(term.screen_row(0).unwrap().wrapped);
        assert_eq!(term.screen_row(0).unwrap().text(), "hello");
        assert!(term.screen_row(1).unwrap().wrapped);
        assert_eq!(term.screen_row(1).unwrap().text(), "world");
        assert_eq!(term.screen_row(2).unwrap().text(), "!");
    }

    #[test]
    fn scrollback_ring_buffer_eviction_and_resize() {
        let mut term = TerminalBuffer::with_scrollback(3, 20, 4);
        for i in 0..10 {
            let line = format!("line-{i:02}\r\n");
            term.feed_bytes(line.as_bytes());
        }

        // Total lines emitted: 10 lines + trailing cursor on blank row 2 -> 8 lines scrolled off.
        // Capacity is 4, so 4 lines are retained and 4 evicted.
        assert_eq!(term.scrollback_len(), 4);
        assert_eq!(term.evicted_lines(), 4);
        assert_eq!(term.scrollback_row(0).unwrap().text(), "line-04");
        assert_eq!(term.scrollback_row(3).unwrap().text(), "line-07");
        assert_eq!(term.screen_row(0).unwrap().text(), "line-08");
        assert_eq!(term.screen_row(1).unwrap().text(), "line-09");
        assert_eq!(term.screen_row(2).unwrap().text(), "");

        // Shrinking rows moves top active row into scrollback to preserve cursor row.
        term.resize(2, 10);
        assert_eq!(term.rows(), 2);
        assert_eq!(term.cols(), 10);
        assert_eq!(term.scrollback_len(), 4);
        assert_eq!(term.evicted_lines(), 5);
        assert_eq!(term.screen_row(0).unwrap().text(), "line-09");
    }

    #[test]
    fn scrollback_regex_search_returns_accurate_row_and_col_spans() {
        let mut term = TerminalBuffer::with_scrollback(3, 40, 100);
        term.feed_bytes(b"alpha error: E0001\r\n");
        term.feed_bytes(b"ok line\r\n");
        term.feed_bytes("héllo error: E0002 and error: E0003\r\n".as_bytes());
        term.feed_bytes(b"active error: E0004");

        // Row 0 is in scrollback; rows 1..=3 are on the active screen.
        let matches = term.search_scrollback(r"error: E\d{4}").unwrap();
        assert_eq!(matches.len(), 4);

        assert_eq!(matches[0].region, RowRegion::Scrollback);
        assert_eq!(matches[0].row, 0);
        assert_eq!(matches[0].start_col, 6);
        assert_eq!(matches[0].end_col, 18);
        assert_eq!(matches[0].matched_text, "error: E0001");

        // Multi-byte 'é' counts as 1 char column, not 2 bytes.
        assert_eq!(matches[1].start_col, 6);
        assert_eq!(matches[1].end_col, 18);
        assert_eq!(matches[1].matched_text, "error: E0002");
        assert_eq!(matches[2].start_col, 23);
        assert_eq!(matches[2].end_col, 35);
        assert_eq!(matches[2].matched_text, "error: E0003");

        assert_eq!(matches[3].region, RowRegion::ActiveScreen);
        assert_eq!(matches[3].matched_text, "error: E0004");

        // Invalid regex produces a typed TerminalError.
        assert!(term.search_scrollback("[unclosed").is_err());
    }

    #[test]
    fn osc133_osc633_and_osc7_shell_integration_decorations() {
        let mut term = TerminalBuffer::new(10, 60);

        // First command: succeeds with exit code 0, CWD via OSC 7.
        term.feed_bytes(
            b"\x1b]7;file://workstation/home/dev/my%20repo\x07\
              \x1b]133;A\x07$ \x1b]133;B\x07cargo test\r\n\
              \x1b]133;C\x07running 3 tests\r\ntest result: ok.\r\n\
              \x1b]133;D;0\x07",
        );

        // Second command: fails with exit code 101, CWD updated via OSC 633;P;Cwd=...
        term.feed_bytes(
            b"\x1b]633;P;Cwd=C:\\dev\\EcclesiaEditor\x07\
              \x1b]633;A\x07PS> \x1b]633;B\x07\x1b]633;E;cargo build\x07cargo build\r\n\
              \x1b]633;C\x07error[E0425]: cannot find value\r\n\
              \x1b]633;D;101\x07",
        );

        let si = term.shell_integration();
        assert_eq!(si.cwd(), Some(r"C:\dev\EcclesiaEditor"));
        assert_eq!(si.decorations().len(), 2);

        let first = &si.decorations()[0];
        assert_eq!(first.prompt_row, 0);
        assert_eq!(first.command_row, Some(0));
        assert_eq!(first.output_start_row, Some(1));
        assert_eq!(first.end_row, Some(3));
        assert_eq!(first.exit_code, Some(0));
        assert_eq!(first.status(), CommandStatus::Succeeded);
        assert_eq!(first.cwd.as_deref(), Some("/home/dev/my repo"));

        let output = term.extract_command_output(first).unwrap();
        assert!(output.contains("running 3 tests"));
        assert!(output.contains("test result: ok."));
        assert!(!output.contains("PS>"));

        let second = &si.decorations()[1];
        assert_eq!(second.prompt_row, 3);
        assert_eq!(second.exit_code, Some(101));
        assert_eq!(second.status(), CommandStatus::Failed(101));
        assert_eq!(second.command_line.as_deref(), Some("cargo build"));

        // Ctrl+Up / Ctrl+Down navigation across recorded prompt rows.
        assert_eq!(si.previous_command_row(4), Some(3));
        assert_eq!(si.previous_command_row(3), Some(0));
        assert_eq!(si.previous_command_row(0), None);
        assert_eq!(si.next_command_row(0), Some(3));
        assert_eq!(si.next_command_row(3), None);

        // Windows OSC 7 file URI normalization.
        assert_eq!(
            parse_osc7_cwd("file://DESKTOP/C:/Users/dev/My%20Project"),
            Some("C:/Users/dev/My Project".to_string())
        );
    }

    #[test]
    fn osc8_hyperlinks_and_terminal_link_detection() {
        let mut term = TerminalBuffer::new(4, 60);
        term.feed_bytes(b"\x1b]8;id=doc1;https://docs.rs/vte\x07vte docs\x1b]8;;\x07 plain");

        let link = term.hyperlink_at(0, 0).unwrap();
        assert_eq!(link.id.as_deref(), Some("doc1"));
        assert_eq!(link.uri, "https://docs.rs/vte");
        assert_eq!(term.hyperlink_at(0, 7), Some(link));
        assert_eq!(term.hyperlink_at(0, 9), None);

        let line =
            r"See https://example.com/guide, path/to/file.rs:42:10 and C:\path\my.mod.rs:42.";
        let links = detect_terminal_links(line);
        assert_eq!(links.len(), 3);

        assert_eq!(links[0].kind, TerminalLinkKind::Url);
        assert_eq!(links[0].target, "https://example.com/guide");

        assert_eq!(links[1].kind, TerminalLinkKind::FileLocation);
        assert_eq!(links[1].target, "path/to/file.rs");
        assert_eq!(links[1].line, Some(42));
        assert_eq!(links[1].column, Some(10));

        assert_eq!(links[2].kind, TerminalLinkKind::FileLocation);
        assert_eq!(links[2].target, r"C:\path\my.mod.rs");
        assert_eq!(links[2].line, Some(42));
        assert_eq!(links[2].column, None);
    }

    #[test]
    fn kitty_graphics_apc_header_parsing() {
        let parsed =
            parse_kitty_graphics_header("G a=T,f=100,i=1,p=2,c=40,r=12,m=1,q=2;iVBORw0KGgo=")
                .unwrap();
        assert_eq!(parsed.action, KittyAction::TransmitAndDisplay);
        assert_eq!(parsed.format, KittyFormat::Png);
        assert_eq!(parsed.transmission, KittyTransmission::Direct);
        assert_eq!(parsed.image_id, Some(1));
        assert_eq!(parsed.placement_id, Some(2));
        assert_eq!(parsed.columns, Some(40));
        assert_eq!(parsed.rows, Some(12));
        assert!(parsed.more_chunks);
        assert_eq!(parsed.quiet, 2);
        assert_eq!(parsed.payload_base64, "iVBORw0KGgo=");

        // Full APC escape framing (`ESC _ ... ESC \`).
        let framed =
            parse_kitty_graphics_header("\x1b_Ga=q,f=24,s=10,v=20,t=f;L3RtcC9pbWc=\x1b\\").unwrap();
        assert_eq!(framed.action, KittyAction::Query);
        assert_eq!(framed.format, KittyFormat::Rgb24);
        assert_eq!(framed.transmission, KittyTransmission::File);
        assert_eq!(framed.width, Some(10));
        assert_eq!(framed.height, Some(20));
        assert_eq!(framed.payload_base64, "L3RtcC9pbWc=");

        assert_eq!(
            parse_kitty_graphics_header("X a=T;abc"),
            Err(KittyGraphicsError::MissingPrefix)
        );
        assert!(matches!(
            parse_kitty_graphics_header("G f=notanumber;abc"),
            Err(KittyGraphicsError::InvalidInteger { .. })
        ));
    }

    #[test]
    fn shell_profile_detection_and_osc133_init_scripts() {
        // Deterministic detection using a temporary directory with fake shell binaries.
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("ecclesia_term_profiles_{unique}"));
        fs::create_dir_all(&temp_dir).unwrap();

        let pwsh_path = temp_dir.join("pwsh.exe");
        let git_bash_path = temp_dir.join("git-bash.exe");
        fs::write(&pwsh_path, b"").unwrap();
        fs::write(&git_bash_path, b"").unwrap();

        let profiles = detect_profiles_with_paths(
            TargetPlatform::Windows,
            std::slice::from_ref(&temp_dir),
            &[(ShellKind::GitBash, git_bash_path.clone())],
        );

        let kinds: Vec<ShellKind> = profiles.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, vec![ShellKind::PowerShell7, ShellKind::GitBash]);
        assert_eq!(profiles[0].executable, pwsh_path);
        assert_eq!(profiles[1].executable, git_bash_path);

        let _ = fs::remove_dir_all(&temp_dir);

        // Host auto-detection runs cleanly without spawning processes.
        let host_profiles = detect_available_profiles();
        assert!(
            host_profiles
                .iter()
                .all(|p| p.executable.is_file() && !p.id.is_empty())
        );

        // Verify OSC 133 init scripts exist for PowerShell, Bash, Zsh, and Fish.
        for kind in [
            ShellKind::PowerShell7,
            ShellKind::WindowsPowerShell,
            ShellKind::Bash,
            ShellKind::GitBash,
            ShellKind::Zsh,
            ShellKind::Fish,
        ] {
            let script = osc133_init_script(kind).unwrap();
            assert!(script.contains("133;A"));
            assert!(script.contains("133;B"));
            assert!(script.contains("133;C"));
            assert!(script.contains("133;D"));
        }
        assert!(osc133_init_script(ShellKind::Cmd).is_none());

        // Silence unused PathBuf warning if platform config changes.
        let _path_check: PathBuf = pwsh_path;
    }

    #[test]
    fn grid_and_osc_regression_fixes() {
        // 1. TermRow::clear_range with start > end must not panic.
        let mut row = TermRow::blank(8);
        row.clear_range(6, 2, TermColor::DefaultBg);

        // 2. SGR 4:0 disables underline, SGR 4:3 enables underline.
        let mut term = TerminalBuffer::with_scrollback(4, 40, 2);
        term.feed_bytes(b"\x1b[4:3mU\x1b[4:0mN");
        assert!(term.cell(0, 0).unwrap().attrs.underline);
        assert!(!term.cell(0, 1).unwrap().attrs.underline);

        // 3. OSC 0/2 preserves semicolons in window title.
        term.feed_bytes(b"\x1b]2;Editor; main.rs; line 10\x07");
        assert_eq!(term.title(), Some("Editor; main.rs; line 10"));

        // 4. OSC 8 preserves semicolons in URI, OSC 7 preserves semicolons & mixed-case File://.
        term.feed_bytes(b"\x1b]8;id=semi;https://example.com/a;b=1\x07L\x1b]8;;\x07");
        assert_eq!(
            term.hyperlink_at(0, 2).map(|h| h.uri.as_str()),
            Some("https://example.com/a;b=1")
        );
        term.feed_bytes(b"\x1b]7;File://host/home/dev/dir;semi\x07");
        assert_eq!(term.shell_integration().cwd(), Some("/home/dev/dir;semi"));

        // 5. OSC 633 decodes multi-byte UTF-8 hex escapes cleanly.
        term.feed_bytes(b"\x1b]633;P;Cwd=/tmp/caf\\xc3\\xa9\\x3b1\x07");
        assert_eq!(term.shell_integration().cwd(), Some("/tmp/café;1"));

        // 6. Scrollback eviction prunes evicted shell integration decorations.
        term.feed_bytes(b"\x1b]133;A\x07p\x1b]133;C\x07o\r\n\x1b]133;D;0\x07");
        assert_eq!(term.shell_integration().decorations().len(), 1);
        for _ in 0..10 {
            term.feed_bytes(b"fill\r\n");
        }
        assert!(term.shell_integration().decorations().is_empty());

        // 7. reset() and clear_scrollback() reclaim unused hyperlinks.
        term.reset();
        term.clear_scrollback();
        assert!(term.hyperlink(0).is_none());

        // 8. Zsh init uses `print -rn` (no `-Pn`) and PowerShell escapes `\` and `;`.
        let zsh = osc133_init_script(ShellKind::Zsh).unwrap();
        assert!(!zsh.contains("print -Pn"));
        assert!(zsh.contains("print -rn"));
        let pwsh = osc133_init_script(ShellKind::PowerShell7).unwrap();
        assert!(pwsh.contains(r".Replace('\', '\\')"));
        assert!(pwsh.contains(r".Replace(';', '\x3b')"));
    }

    #[test]
    fn search_scrollback_caps_match_count() {
        let mut term = TerminalBuffer::with_scrollback(200, 100, 200);
        let line = format!("{}\r\n", "a".repeat(100));
        for _ in 0..150 {
            term.feed_bytes(line.as_bytes());
        }
        let matches = term.search_scrollback("a").unwrap();
        assert_eq!(matches.len(), MAX_SEARCH_MATCHES);
    }
}
