//! Native 10-Mode Vim Modal Engine, 3-Tier Input Mode Selector, Zero-Collision Shell Key
//! Arbitration, Ex Command Engine, and Leader Preset Engines for Ecclesia Editor.
//!
//! Zero UI or OS windowing dependencies. Operates directly over [`ecclesia_text::Rope`].

#![forbid(unsafe_code)]

pub mod ex;
pub mod flash;
pub mod fsm;
pub mod mode;
pub mod motion;
pub mod presets;
pub mod registers;
pub mod structural_edit;

pub use ex::{
    ExCommand, ExCommandKind, ExError, ExRange, LineAddress, PreviewHunk, SortOptions,
    SubstituteFlags, SubstituteResult, execute_sort, execute_substitute, parse_ex_command,
};
pub use flash::{FLASH_LABELS, FlashJumpState, FlashMatch, compute_flash_labels};
pub use fsm::{
    Direction, InsertEntry, LeaderAction, ModalEffect, ModalEngine, Operator, PendingState,
    PrefixState, RepeatableAction, ViewportScroll,
};
pub use mode::{
    CursorShape, FocusTarget, InputProfile, Key, KeyChord, KeyRoute, VimMode, arbitrate_key,
};
pub use motion::{
    Motion, TextObjectDirection, TextObjectKind, TextObjectScope, clamp_char_boundary,
    resolve_motion, resolve_text_object,
};
pub use presets::{
    DirBufferDiffEngine, DirBufferDiffError, DirBufferEntry, DirBufferEntryKind, FlashCaseMode,
    FlashEngine, FlashSplit, FlashTarget, FsOp, MAX_PINNED_SLOTS, PinnedFileSlots, TodoItem,
    TodoKind, TodoScanner, ToggleRegistry, ToggleState, UiToggle, WhichKeyEntry, WhichKeyKind,
    WhichKeyTree,
};
pub use registers::{
    ChangeList, GlobalMark, JumpEntry, JumpList, MacroBank, MarkStore, RegisterBank, RegisterEntry,
    RegisterKind, RegisterName,
};
pub use structural_edit::{
    AutoPairEdit, add_surround, delete_surround, find_delimiter_text_object, replace_surround,
    should_delete_empty_pair, surround_pair_for, try_auto_pair_char,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ModalEngine>();
    assert_send_sync::<RegisterBank>();
    assert_send_sync::<WhichKeyTree>();
    assert_send_sync::<FlashEngine>();
    assert_send_sync::<FlashMatch>();
    assert_send_sync::<FlashJumpState>();
    assert_send_sync::<AutoPairEdit>();
    assert_send_sync::<PinnedFileSlots>();
    assert_send_sync::<ToggleRegistry>();
    assert_send_sync::<ExError>();
    assert_send_sync::<DirBufferDiffError>();
};

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use ecclesia_text::Rope;
    use proptest::prelude::*;

    use super::*;

    fn type_chars(engine: &mut ModalEngine, rope: &mut Rope, s: &str) -> Vec<ModalEffect> {
        let keys: Vec<KeyChord> = s.chars().map(KeyChord::char).collect();
        engine.feed_keys(rope, &keys)
    }

    // ========================================================================
    // 1. Zero-Collision Chrome Arbitration & Mode Tests
    // ========================================================================

    #[test]
    fn vim_mode_labels_and_cursor_shapes_match_spec() {
        assert_eq!(VimMode::Normal.statusline_label(), "NORMAL");
        assert_eq!(VimMode::Normal.cursor_shape(), CursorShape::Block);
        assert_eq!(VimMode::Insert.statusline_label(), "INSERT");
        assert_eq!(VimMode::Insert.cursor_shape(), CursorShape::Bar);
        assert_eq!(VimMode::VisualChar.statusline_label(), "VISUAL");
        assert_eq!(VimMode::VisualLine.statusline_label(), "V-LINE");
        assert_eq!(VimMode::VisualBlock.statusline_label(), "V-BLOCK");
        assert_eq!(VimMode::Replace.cursor_shape(), CursorShape::Underline);
        assert_eq!(
            VimMode::VirtualReplace.cursor_shape(),
            CursorShape::Underline
        );
        assert_eq!(
            VimMode::OperatorPending.cursor_shape(),
            CursorShape::HalfBlock
        );
        assert_eq!(VimMode::CommandLine.cursor_shape(), CursorShape::Bar);
        assert_eq!(VimMode::Terminal.statusline_label(), "TERMINAL");
        assert_eq!(InputProfile::default(), InputProfile::Standard);
    }

    #[test]
    fn zero_collision_shell_arbitration_table() {
        // F2 and F4 always route to ShellChrome regardless of profile, mode, or focus.
        for profile in [
            InputProfile::Standard,
            InputProfile::Modal,
            InputProfile::Hybrid,
        ] {
            for mode in [
                VimMode::Normal,
                VimMode::Insert,
                VimMode::VisualChar,
                VimMode::Terminal,
            ] {
                for focus in [
                    FocusTarget::EditorPane,
                    FocusTarget::WebPanel,
                    FocusTarget::TerminalPane,
                    FocusTarget::ChromeToolbar,
                ] {
                    assert_eq!(
                        arbitrate_key(profile, mode, focus, KeyChord::function(2)),
                        KeyRoute::ShellChrome
                    );
                    assert_eq!(
                        arbitrate_key(profile, mode, focus, KeyChord::function(4)),
                        KeyRoute::ShellChrome
                    );
                    for digit in '1'..='9' {
                        assert_eq!(
                            arbitrate_key(profile, mode, focus, KeyChord::alt(digit)),
                            KeyRoute::ShellChrome
                        );
                    }
                }
            }
        }

        // <C-w>: ModalEngine in EditorPane under Modal/Hybrid, ShellChrome in WebPanel and Standard.
        assert_eq!(
            arbitrate_key(
                InputProfile::Modal,
                VimMode::Normal,
                FocusTarget::EditorPane,
                KeyChord::ctrl('w')
            ),
            KeyRoute::ModalEngine
        );
        assert_eq!(
            arbitrate_key(
                InputProfile::Hybrid,
                VimMode::Normal,
                FocusTarget::EditorPane,
                KeyChord::ctrl('w')
            ),
            KeyRoute::ModalEngine
        );
        assert_eq!(
            arbitrate_key(
                InputProfile::Modal,
                VimMode::Normal,
                FocusTarget::WebPanel,
                KeyChord::ctrl('w')
            ),
            KeyRoute::ShellChrome
        );
        assert_eq!(
            arbitrate_key(
                InputProfile::Standard,
                VimMode::Normal,
                FocusTarget::EditorPane,
                KeyChord::ctrl('w')
            ),
            KeyRoute::ShellChrome
        );

        // <C-h/j/k/l> directional split navigation routes to ModalEngine under modal profiles.
        for ch in ['h', 'j', 'k', 'l'] {
            assert_eq!(
                arbitrate_key(
                    InputProfile::Modal,
                    VimMode::Insert,
                    FocusTarget::EditorPane,
                    KeyChord::ctrl(ch)
                ),
                KeyRoute::ModalEngine
            );
            assert_eq!(
                arbitrate_key(
                    InputProfile::Hybrid,
                    VimMode::Normal,
                    FocusTarget::TerminalPane,
                    KeyChord::ctrl(ch)
                ),
                KeyRoute::ModalEngine
            );
        }

        // Hybrid Insert mode passes CUA keys through, while Normal mode stays ModalEngine.
        for cua in ['c', 'v', 'x', 'z', 'y', 'a', 's', 'f'] {
            assert_eq!(
                arbitrate_key(
                    InputProfile::Hybrid,
                    VimMode::Insert,
                    FocusTarget::EditorPane,
                    KeyChord::ctrl(cua)
                ),
                KeyRoute::PassThrough
            );
            assert_eq!(
                arbitrate_key(
                    InputProfile::Hybrid,
                    VimMode::Normal,
                    FocusTarget::EditorPane,
                    KeyChord::ctrl(cua)
                ),
                KeyRoute::ModalEngine
            );
        }
    }

    // ========================================================================
    // 2. Registers, Marks, JumpList, ChangeList, MacroBank Tests
    // ========================================================================

    #[test]
    fn register_bank_semantics_cover_all_register_classes() {
        let mut bank = RegisterBank::new();

        // Unnamed + yank ("0)
        bank.record_yank(None, RegisterEntry::new("alpha", RegisterKind::Charwise));
        assert_eq!(bank.read_char('"').unwrap().text, "alpha");
        assert_eq!(bank.read_char('0').unwrap().text, "alpha");

        // Small delete ("-) does not overwrite "0
        bank.record_delete(None, RegisterEntry::new("x", RegisterKind::Charwise));
        assert_eq!(bank.read_char('-').unwrap().text, "x");
        assert_eq!(bank.read_char('"').unwrap().text, "x");
        assert_eq!(bank.read_char('0').unwrap().text, "alpha");

        // Linewise deletes shift the numbered ring "1.."9
        bank.record_delete(None, RegisterEntry::new("line1\n", RegisterKind::Linewise));
        bank.record_delete(None, RegisterEntry::new("line2\n", RegisterKind::Linewise));
        assert_eq!(bank.read_char('1').unwrap().text, "line2\n");
        assert_eq!(bank.read_char('2').unwrap().text, "line1\n");

        // Named overwrite (a..z) and append (A..Z)
        bank.record_yank(
            RegisterName::from_char('a'),
            RegisterEntry::new("foo", RegisterKind::Charwise),
        );
        bank.record_yank(
            RegisterName::from_char('A'),
            RegisterEntry::new("bar", RegisterKind::Charwise),
        );
        assert_eq!(bank.read_char('a').unwrap().text, "foobar");
        assert_eq!(bank.read_char('"').unwrap().text, "foobar");

        // Black hole ("_) discards everything
        bank.record_delete(
            RegisterName::from_char('_'),
            RegisterEntry::new("secret\n", RegisterKind::Linewise),
        );
        assert!(bank.read_char('_').is_none());
        assert_eq!(bank.read_char('1').unwrap().text, "line2\n");
        assert_eq!(bank.read_char('"').unwrap().text, "foobar");

        // Search ("/) and Command (":)
        bank.set_search("needle");
        bank.set_command("%s/a/b/g");
        assert_eq!(bank.read_char('/').unwrap().text, "needle");
        assert_eq!(bank.read_char(':').unwrap().text, "%s/a/b/g");
    }

    #[test]
    fn marks_jumps_changes_and_macros() {
        let mut marks = MarkStore::new();
        assert!(marks.set_local('m', 42));
        assert_eq!(marks.local('m'), Some(42));
        assert!(marks.set_global('A', "src/main.rs", 100));
        assert_eq!(marks.global('A').unwrap().byte_offset, 100);

        let mut jumps = JumpList::new();
        jumps.push(JumpEntry::in_current_buffer(10));
        jumps.push(JumpEntry::in_current_buffer(50));
        assert_eq!(
            jumps
                .back(JumpEntry::in_current_buffer(90))
                .unwrap()
                .byte_offset,
            50
        );
        assert_eq!(
            jumps
                .back(JumpEntry::in_current_buffer(50))
                .unwrap()
                .byte_offset,
            10
        );
        assert_eq!(jumps.forward().unwrap().byte_offset, 50);
        assert_eq!(jumps.forward().unwrap().byte_offset, 90);

        let mut changes = ChangeList::new();
        changes.record(5);
        changes.record(25);
        assert_eq!(changes.older(), Some(25));
        assert_eq!(changes.older(), Some(5));
        assert_eq!(changes.newer(), Some(25));

        let mut macros = MacroBank::new();
        assert!(macros.start_recording('q'));
        macros.record_key(KeyChord::char('d'));
        macros.record_key(KeyChord::char('w'));
        let (reg, keys) = macros.stop_recording().unwrap();
        assert_eq!(reg, 'q');
        assert_eq!(keys.len(), 2);
        macros.mark_executed('q');
        assert_eq!(macros.last_executed(), Some('q'));
        assert_eq!(macros.get_macro('q').unwrap().len(), 2);
    }

    // ========================================================================
    // 3. Motion & Text Object Tests
    // ========================================================================

    #[test]
    fn motions_handle_unicode_crlf_brackets_and_find_char() {
        let rope = Rope::from_text("  hello 🚀 (a + [b]) world\r\nsecond line");
        assert_eq!(resolve_motion(&rope, 0, Motion::FirstNonBlank, 1), 2);
        let rocket_pos = resolve_motion(&rope, 2, Motion::WordForward, 1);
        assert_eq!(
            &rope.to_string_owned()[rocket_pos..rocket_pos + '🚀'.len_utf8()],
            "🚀"
        );

        let open_paren = rope.to_string_owned().find('(').unwrap();
        let close_paren = rope.to_string_owned().find(')').unwrap();
        assert_eq!(
            resolve_motion(&rope, open_paren, Motion::MatchingBracket, 1),
            close_paren
        );
        assert_eq!(
            resolve_motion(&rope, close_paren, Motion::MatchingBracket, 1),
            open_paren
        );

        let till_b = resolve_motion(&rope, open_paren, Motion::till_forward('b'), 1);
        assert_eq!(&rope.to_string_owned()[till_b..till_b + 1], "[");
    }

    #[test]
    fn text_objects_support_quotes_pairs_subwords_and_directions() {
        let rope = Rope::from_text("let camelCaseWord = \"one\" + \"two\" + (alpha) + (beta);");
        let text = rope.to_string_owned();

        // SubWord (`e`) text object on camelCaseWord
        let case_pos = text.find("Case").unwrap();
        let inner_sub = resolve_text_object(
            &rope,
            case_pos + 1,
            TextObjectKind::SubWord,
            TextObjectScope::Inner,
            TextObjectDirection::Current,
        )
        .unwrap();
        assert_eq!(&text[inner_sub], "Case");

        // Next quote (`in"`) from start of line -> finds "one", and from inside "one" -> finds "two"
        let inside_one = text.find("one").unwrap();
        let next_quote = resolve_text_object(
            &rope,
            inside_one,
            TextObjectKind::Quote('"'),
            TextObjectScope::Inner,
            TextObjectDirection::Next,
        )
        .unwrap();
        assert_eq!(&text[next_quote], "two");

        // Last parens (`il(`) from end of line -> finds "beta"
        let last_parens = resolve_text_object(
            &rope,
            text.len() - 1,
            TextObjectKind::Parens,
            TextObjectScope::Inner,
            TextObjectDirection::Last,
        )
        .unwrap();
        assert_eq!(&text[last_parens], "beta");

        // snake_case Around SubWord (`ae`) includes delimiter
        let snake = Rope::from_text("snake_case_name");
        let ae = resolve_text_object(
            &snake,
            1,
            TextObjectKind::SubWord,
            TextObjectScope::Around,
            TextObjectDirection::Current,
        )
        .unwrap();
        assert_eq!(&snake.to_string_owned()[ae], "snake_");
    }

    // ========================================================================
    // 4. ModalEngine FSM + Dot-Repeat Tests
    // ========================================================================

    #[test]
    fn modal_fsm_ciw_and_dot_repeat_work_end_to_end() {
        let mut rope = Rope::from_text("alpha beta gamma");
        let mut engine = ModalEngine::new();

        // `ciw` + "one" + <Esc>
        type_chars(&mut engine, &mut rope, "ciw");
        assert_eq!(engine.mode(), VimMode::Insert);
        type_chars(&mut engine, &mut rope, "one");
        engine.handle_key(&mut rope, KeyChord::escape());
        assert_eq!(engine.mode(), VimMode::Normal);
        assert_eq!(rope.to_string_owned(), "one beta gamma");

        // Move to "beta" with `w` and press `.` to repeat `ciw` -> "one"!
        engine.handle_key(&mut rope, KeyChord::char('w'));
        engine.handle_key(&mut rope, KeyChord::char('.'));
        assert_eq!(rope.to_string_owned(), "one one gamma");
        assert_eq!(engine.mode(), VimMode::Normal);
    }

    #[test]
    fn modal_fsm_operators_comment_indent_yank_paste_and_leader() {
        let mut rope = Rope::from_text("let a = 1;\nlet b = 2;\n");
        let mut engine = ModalEngine::new();

        // `gcc` comments line 0; second `gcc` uncomments it.
        type_chars(&mut engine, &mut rope, "gcc");
        assert_eq!(rope.to_string_owned(), "// let a = 1;\nlet b = 2;\n");
        type_chars(&mut engine, &mut rope, "gcc");
        assert_eq!(rope.to_string_owned(), "let a = 1;\nlet b = 2;\n");

        // `>>` indents, `<<` outdents.
        type_chars(&mut engine, &mut rope, ">>");
        assert_eq!(rope.to_string_owned(), "    let a = 1;\nlet b = 2;\n");
        type_chars(&mut engine, &mut rope, "<<");
        assert_eq!(rope.to_string_owned(), "let a = 1;\nlet b = 2;\n");

        // `yy` + `p` duplicates line 0 below.
        type_chars(&mut engine, &mut rope, "yyp");
        assert_eq!(
            rope.to_string_owned(),
            "let a = 1;\nlet a = 1;\nlet b = 2;\n"
        );

        // `dd` removes duplicated line.
        type_chars(&mut engine, &mut rope, "dd");
        assert_eq!(rope.to_string_owned(), "let a = 1;\nlet b = 2;\n");

        // Leader `<leader>ff` and `<C-l>` split navigation.
        let eff = type_chars(&mut engine, &mut rope, " ff");
        assert_eq!(
            eff.last(),
            Some(&ModalEffect::TriggerLeader(LeaderAction::FindFiles))
        );
        assert_eq!(
            engine.handle_key(&mut rope, KeyChord::ctrl('l')),
            ModalEffect::SplitNavigate(Direction::Right)
        );
    }

    // ========================================================================
    // 5. Ex Command Parser & Live Preview Substitute Tests
    // ========================================================================

    #[test]
    fn ex_parser_and_substitute_preview_hunks() {
        let cmd = parse_ex_command(":%s/foo/bar/gi").unwrap();
        assert_eq!(cmd.range, ExRange::EntireFile);
        assert_eq!(
            cmd.kind,
            ExCommandKind::Substitute {
                pattern: "foo".to_owned(),
                replacement: "bar".to_owned(),
                flags: SubstituteFlags {
                    global: true,
                    confirm: false,
                    ignore_case: true,
                },
            }
        );

        let text = "Foo foo\nkeep me\nFOO!\r\n";
        let res = execute_substitute(
            text,
            0..3,
            "foo",
            "bar",
            SubstituteFlags {
                global: true,
                confirm: false,
                ignore_case: true,
            },
        )
        .unwrap();
        assert_eq!(res.output, "bar bar\nkeep me\nbar!\r\n");
        assert_eq!(res.total_replacements, 3);
        assert_eq!(res.lines_changed, 2);
        assert_eq!(res.preview_hunks.len(), 2);
        assert_eq!(res.preview_hunks[0].line_index, 0);
        assert_eq!(res.preview_hunks[0].before, "Foo foo");
        assert_eq!(res.preview_hunks[0].after, "bar bar");

        assert_eq!(
            parse_ex_command(":'<,'>sort irun").unwrap().kind,
            ExCommandKind::Sort(SortOptions {
                ignore_case: true,
                reverse: true,
                unique: true,
                numeric: true,
            })
        );
        assert_eq!(
            parse_ex_command(":checkhealth").unwrap().kind,
            ExCommandKind::CheckHealth
        );
        assert_eq!(
            parse_ex_command(":toolchains").unwrap().kind,
            ExCommandKind::Toolchains
        );
        assert_eq!(
            parse_ex_command(":g/TODO/d").unwrap().kind,
            ExCommandKind::Global {
                pattern: "TODO".to_owned(),
                command: "d".to_owned(),
                invert: false,
            }
        );
        assert_eq!(
            parse_ex_command(":v/keep/d").unwrap().kind,
            ExCommandKind::Global {
                pattern: "keep".to_owned(),
                command: "d".to_owned(),
                invert: true,
            }
        );
        assert_eq!(
            parse_ex_command(":set tabstop=4").unwrap().kind,
            ExCommandKind::Set {
                option: "tabstop".to_owned(),
                value: Some("4".to_owned()),
            }
        );
        assert_eq!(
            parse_ex_command(":earlier 5m").unwrap().kind,
            ExCommandKind::Earlier("5m".to_owned())
        );
        assert_eq!(
            parse_ex_command(":later 2").unwrap().kind,
            ExCommandKind::Later("2".to_owned())
        );
    }

    // ========================================================================
    // 6. Native Leader Preset Data Engines Tests
    // ========================================================================

    #[test]
    fn leader_tree_covers_all_default_root_groups() {
        let tree = WhichKeyTree::default_tree();
        let root = tree.lookup(&[]).unwrap();
        let root_keys: BTreeSet<&str> = root.iter().map(|e| e.key.as_str()).collect();
        for expected in [
            "b", "c", "d", "f", "g", "q", "s", "t", "u", "w", "x", "<tab>",
        ] {
            assert!(
                root_keys.contains(expected),
                "missing default leader root group `{expected}`"
            );
        }
        assert!(tree.lookup_str("gh").is_some());
        assert!(tree.lookup_str("<tab>").is_some());
    }

    #[test]
    fn flash_engine_avoids_next_char_collisions_and_is_prefix_free() {
        let engine = FlashEngine::new();
        let splits = vec![
            FlashSplit {
                split_id: 0,
                text: "fn alpha() { fn beta() {} }".to_owned(),
            },
            FlashSplit {
                split_id: 1,
                text: "fn gamma() { fn delta() {} }".to_owned(),
            },
        ];
        let targets = engine.compute_flash_targets(&splits, "fn ", FlashCaseMode::SmartCase);
        assert_eq!(targets.len(), 4);
        // Matches are followed by 'a', 'b', 'g', 'd', so none of those should start a label.
        for t in &targets {
            let first = t.label.chars().next().unwrap();
            assert!(
                !matches!(first, 'a' | 'b' | 'g' | 'd'),
                "label `{}` conflicts with match continuation char `{first}`",
                t.label
            );
        }
        // First non-conflicting home-row key after skipping 'a','d','g' is 's'.
        assert_eq!(targets[0].label, "s");
    }

    #[test]
    fn dir_buffer_diff_engine_plans_atomic_create_rename_delete() {
        let original = vec![
            DirBufferEntry::file(1, "old.rs"),
            DirBufferEntry::file(2, "remove_me.txt"),
            DirBufferEntry::dir(3, "sub"),
        ];
        let edited = "/001 renamed.rs\n/003 sub/\nbrand_new/\nbrand_new/mod.rs\n";
        let ops = DirBufferDiffEngine::diff(&original, edited).unwrap();

        assert_eq!(
            ops,
            vec![
                FsOp::Delete {
                    name: "remove_me.txt".to_owned(),
                    kind: DirBufferEntryKind::File,
                },
                FsOp::CreateDir {
                    name: "brand_new".to_owned(),
                },
                FsOp::Rename {
                    from: "old.rs".to_owned(),
                    to: "renamed.rs".to_owned(),
                },
                FsOp::CreateFile {
                    name: "brand_new/mod.rs".to_owned(),
                },
            ]
        );

        // Duplicate entry names fail cleanly.
        assert!(matches!(
            DirBufferDiffEngine::diff(&original, "/001 dup.rs\ndup.rs\n"),
            Err(DirBufferDiffError::DuplicateEntry(_))
        ));
    }

    #[test]
    fn pinned_slots_todo_scanner_and_toggle_registry() {
        // PinnedFileSlots
        let mut pinned = PinnedFileSlots::new();
        assert_eq!(pinned.add("src/lib.rs"), Some(1));
        assert_eq!(pinned.add("src/fsm.rs"), Some(2));
        assert_eq!(pinned.add("src/lib.rs"), Some(1));
        assert!(pinned.reorder(2, 1));
        assert_eq!(pinned.jump(1), Some(Path::new("src/fsm.rs")));
        assert!(pinned.remove(Path::new("src/fsm.rs")));
        assert_eq!(pinned.len(), 1);

        // TodoScanner across all 7 kinds
        let src = "// TODO: alpha\n// FIXME(core): beta\n// BUG: gamma\n// HACK: delta\n// WARN: eps\n// PERF: zeta\n// 🚀 NOTE: eta\n";
        let todos = TodoScanner::scan(src);
        assert_eq!(todos.len(), 7);
        assert_eq!(todos[0].kind, TodoKind::Todo);
        assert_eq!(todos[1].kind, TodoKind::Fixme);
        assert_eq!(todos[1].message, "beta");
        assert_eq!(todos[6].kind, TodoKind::Note);
        assert_eq!(todos[6].message, "eta");

        // ToggleRegistry covers all 16 UI toggles
        let mut reg = ToggleRegistry::new();
        assert_eq!(reg.snapshot().len(), 16);
        assert!(reg.is_enabled(UiToggle::Autoformat));
        assert_eq!(reg.toggle_by_key("autoformat"), Some(ToggleState::Disabled));
        assert!(!reg.is_enabled(UiToggle::Autoformat));
        assert_eq!(
            reg.toggle_by_leader_key('z'),
            Some((UiToggle::Zen, ToggleState::Enabled))
        );
    }

    // ========================================================================
    // 6b. Audit Regression Tests
    // ========================================================================

    #[test]
    fn dir_buffer_diff_handles_swaps_chains_new_dir_moves_kind_mismatch_and_traversal() {
        // 1. 2-cycle swap (`a.rs <-> b.rs`) uses a unique staging temp name without clobbering.
        let swap_orig = vec![
            DirBufferEntry::file(1, "a.rs"),
            DirBufferEntry::file(2, "b.rs"),
        ];
        let swap_ops = DirBufferDiffEngine::diff(&swap_orig, "/001 b.rs\n/002 a.rs\n").unwrap();
        let mut fs: BTreeMap<String, &'static str> = BTreeMap::from([
            ("a.rs".to_owned(), "content_a"),
            ("b.rs".to_owned(), "content_b"),
        ]);
        for op in &swap_ops {
            let FsOp::Rename { from, to } = op else {
                panic!("expected only Rename ops for swap, got {op:?}");
            };
            assert!(
                !fs.contains_key(to),
                "rename `{from} -> {to}` would clobber existing entry"
            );
            let val = fs.remove(from).expect("source must exist");
            fs.insert(to.clone(), val);
        }
        assert_eq!(fs.get("a.rs"), Some(&"content_b"));
        assert_eq!(fs.get("b.rs"), Some(&"content_a"));
        assert_eq!(fs.len(), 2);

        // 2. Rename chain (`a.rs -> b.rs`, `b.rs -> c.rs`) is topologically ordered without clobber.
        let chain_ops = DirBufferDiffEngine::diff(&swap_orig, "/001 b.rs\n/002 c.rs\n").unwrap();
        assert_eq!(
            chain_ops,
            vec![
                FsOp::Rename {
                    from: "b.rs".to_owned(),
                    to: "c.rs".to_owned(),
                },
                FsOp::Rename {
                    from: "a.rs".to_owned(),
                    to: "b.rs".to_owned(),
                },
            ]
        );

        // 3. Moving an existing file into a newly created directory emits CreateDir before Rename.
        let move_orig = vec![DirBufferEntry::file(1, "old.rs")];
        let move_ops = DirBufferDiffEngine::diff(&move_orig, "sub/\n/001 sub/old.rs\n").unwrap();
        assert_eq!(
            move_ops,
            vec![
                FsOp::CreateDir {
                    name: "sub".to_owned(),
                },
                FsOp::Rename {
                    from: "old.rs".to_owned(),
                    to: "sub/old.rs".to_owned(),
                },
            ]
        );

        // 4. Kind mismatch on `/NNN` ID line returns `DirBufferDiffError::KindMismatch`.
        let kind_orig = vec![
            DirBufferEntry::file(1, "file.rs"),
            DirBufferEntry::dir(2, "dir"),
        ];
        assert_eq!(
            DirBufferDiffEngine::diff(&kind_orig, "/001 file.rs/\n/002 dir/\n"),
            Err(DirBufferDiffError::KindMismatch {
                id: 1,
                expected: DirBufferEntryKind::File,
                actual: DirBufferEntryKind::Directory,
            })
        );
        assert_eq!(
            DirBufferDiffEngine::diff(&kind_orig, "/001 file.rs\n/002 dir\n"),
            Err(DirBufferDiffError::KindMismatch {
                id: 2,
                expected: DirBufferEntryKind::Directory,
                actual: DirBufferEntryKind::File,
            })
        );

        // 5. Rejects Windows backslashes, drive colons, parent traversal, and absolute paths.
        for bad in [
            "..\\evil.rs",
            "sub\\file.rs",
            "C:/Windows/System32",
            "C:foo.rs",
            "../escape.rs",
            "/etc/passwd",
        ] {
            assert!(
                matches!(
                    DirBufferDiffEngine::diff(&move_orig, bad),
                    Err(DirBufferDiffError::InvalidEntryName(_))
                ),
                "expected InvalidEntryName for `{bad}`"
            );
        }
    }

    #[test]
    fn flash_engine_expands_label_pool_and_matches_case_insensitively() {
        // Tiny alphabet where `available.len() * alphabet.len() < matches.len()` and even
        // `alphabet.len() * alphabet.len() < matches.len()`.
        let engine = FlashEngine::with_alphabet("ab");
        let text = "xaa xab xaa xab xaa xab xaa xab xaa xab";
        let targets = engine.compute_flash_targets(
            &[FlashSplit {
                split_id: 0,
                text: text.to_owned(),
            }],
            "XA",
            FlashCaseMode::IgnoreCase,
        );
        assert_eq!(targets.len(), 10);
        let labels: Vec<&str> = targets.iter().map(|t| t.label.as_str()).collect();
        let unique: BTreeSet<&str> = labels.iter().copied().collect();
        assert_eq!(unique.len(), 10);
        for (i, a) in labels.iter().enumerate() {
            for (j, b) in labels.iter().enumerate() {
                if i != j {
                    assert!(!b.starts_with(a), "label `{a}` is prefix of `{b}`");
                }
            }
        }
    }

    #[test]
    fn failed_find_char_and_matching_bracket_cancel_operators() {
        let mut rope = Rope::from_text("hello world");
        let mut engine = ModalEngine::new();

        // Failed `dfz` cancels operator without deleting `'h'`.
        type_chars(&mut engine, &mut rope, "dfz");
        assert_eq!(rope.to_string_owned(), "hello world");
        assert_eq!(engine.mode(), VimMode::Normal);

        // Failed `ctz` cancels operator without deleting `'h'` or entering Insert mode.
        type_chars(&mut engine, &mut rope, "ctz");
        assert_eq!(rope.to_string_owned(), "hello world");
        assert_eq!(engine.mode(), VimMode::Normal);

        // Failed `d%` and `c%` (no brackets on line) cancel cleanly.
        type_chars(&mut engine, &mut rope, "d%");
        assert_eq!(rope.to_string_owned(), "hello world");
        assert_eq!(engine.mode(), VimMode::Normal);
        type_chars(&mut engine, &mut rope, "c%");
        assert_eq!(rope.to_string_owned(), "hello world");
        assert_eq!(engine.mode(), VimMode::Normal);

        // Valid 0-delta forward till (`dte` on "hello", where `'e'` is right after `'h'`) still deletes `'h'`.
        type_chars(&mut engine, &mut rope, "dte");
        assert_eq!(rope.to_string_owned(), "ello world");
        assert_eq!(engine.mode(), VimMode::Normal);
    }

    #[test]
    fn dl_cl_s_and_dot_repeat_work_at_end_of_line() {
        // `dl` on last char of line deletes it.
        let mut rope = Rope::from_text("abc\ndef");
        let mut engine = ModalEngine::new();
        type_chars(&mut engine, &mut rope, "$dl");
        assert_eq!(rope.to_string_owned(), "ab\ndef");

        // `cl` on last char deletes it and inserts at EOL.
        type_chars(&mut engine, &mut rope, "$clZ");
        engine.handle_key(&mut rope, KeyChord::escape());
        assert_eq!(rope.to_string_owned(), "aZ\ndef");

        // `s` on last char of line + dot-repeat `.` at EOL on next line.
        let mut rope2 = Rope::from_text("abc\nxyz");
        let mut engine2 = ModalEngine::new();
        type_chars(&mut engine2, &mut rope2, "$s!");
        engine2.handle_key(&mut rope2, KeyChord::escape());
        assert_eq!(rope2.to_string_owned(), "ab!\nxyz");

        type_chars(&mut engine2, &mut rope2, "j$");
        let dot_eff = engine2.handle_key(&mut rope2, KeyChord::char('.'));
        assert_eq!(rope2.to_string_owned(), "ab!\nxy!");
        assert_eq!(
            dot_eff,
            ModalEffect::BufferEdited {
                cursor_byte: 6,
                range_start: 6,
                deleted_bytes: 1,
                inserted_bytes: 1,
            }
        );

        // `2s` on second-to-last char replaces both trailing chars.
        let mut rope3 = Rope::from_text("abc");
        let mut engine3 = ModalEngine::new();
        type_chars(&mut engine3, &mut rope3, "l2sW");
        engine3.handle_key(&mut rope3, KeyChord::escape());
        assert_eq!(rope3.to_string_owned(), "aW");
    }

    #[test]
    fn dot_repeat_emits_accurate_combined_buffer_edited_deltas() {
        // `ciw` dot-repeat: replaces 4-byte "beta" at byte 6 with 3-byte "one".
        let mut rope = Rope::from_text("alpha beta gamma");
        let mut engine = ModalEngine::new();
        type_chars(&mut engine, &mut rope, "ciwone");
        engine.handle_key(&mut rope, KeyChord::escape());
        engine.handle_key(&mut rope, KeyChord::char('w'));
        let eff = engine.handle_key(&mut rope, KeyChord::char('.'));
        assert_eq!(rope.to_string_owned(), "one one gamma");
        assert_eq!(
            eff,
            ModalEffect::BufferEdited {
                cursor_byte: 6,
                range_start: 4,
                deleted_bytes: 4,
                inserted_bytes: 3,
            }
        );

        // `cw` dot-repeat: replaces 5-byte "gamma" at byte 8 with 2-byte "hi".
        let mut rope_cw = Rope::from_text("alpha beta");
        let mut eng_cw = ModalEngine::new();
        type_chars(&mut eng_cw, &mut rope_cw, "cwhi");
        eng_cw.handle_key(&mut rope_cw, KeyChord::escape());
        eng_cw.handle_key(&mut rope_cw, KeyChord::char('w'));
        let eff_cw = eng_cw.handle_key(&mut rope_cw, KeyChord::char('.'));
        assert_eq!(rope_cw.to_string_owned(), "hi hi");
        assert_eq!(
            eff_cw,
            ModalEffect::BufferEdited {
                cursor_byte: 4,
                range_start: 3,
                deleted_bytes: 4,
                inserted_bytes: 2,
            }
        );

        // `cc` dot-repeat: replaces 4-byte "two!" on line 1 with 1-byte "x".
        let mut rope_cc = Rope::from_text("one\ntwo!\n");
        let mut eng_cc = ModalEngine::new();
        type_chars(&mut eng_cc, &mut rope_cc, "ccx");
        eng_cc.handle_key(&mut rope_cc, KeyChord::escape());
        eng_cc.handle_key(&mut rope_cc, KeyChord::char('j'));
        let eff_cc = eng_cc.handle_key(&mut rope_cc, KeyChord::char('.'));
        assert_eq!(rope_cc.to_string_owned(), "x\nx\n");
        assert_eq!(
            eff_cc,
            ModalEffect::BufferEdited {
                cursor_byte: 2,
                range_start: 2,
                deleted_bytes: 4,
                inserted_bytes: 1,
            }
        );

        // `o` dot-repeat: inserts `"\nmid"` (4 bytes) at end of line.
        let mut rope_o = Rope::from_text("top");
        let mut eng_o = ModalEngine::new();
        type_chars(&mut eng_o, &mut rope_o, "omid");
        eng_o.handle_key(&mut rope_o, KeyChord::escape());
        let eff_o = eng_o.handle_key(&mut rope_o, KeyChord::char('.'));
        assert_eq!(rope_o.to_string_owned(), "top\nmid\nmid");
        assert_eq!(
            eff_o,
            ModalEffect::BufferEdited {
                cursor_byte: 10,
                range_start: 7,
                deleted_bytes: 0,
                inserted_bytes: 4,
            }
        );

        // `O` dot-repeat: inserts `"pre\n"` (4 bytes) at start of line.
        let mut rope_big_o = Rope::from_text("bot");
        let mut eng_big_o = ModalEngine::new();
        type_chars(&mut eng_big_o, &mut rope_big_o, "Opre");
        eng_big_o.handle_key(&mut rope_big_o, KeyChord::escape());
        let eff_big_o = eng_big_o.handle_key(&mut rope_big_o, KeyChord::char('.'));
        assert_eq!(rope_big_o.to_string_owned(), "pre\npre\nbot");
        assert_eq!(
            eff_big_o,
            ModalEffect::BufferEdited {
                cursor_byte: 2,
                range_start: 0,
                deleted_bytes: 0,
                inserted_bytes: 4,
            }
        );
    }

    #[test]
    fn select_mode_visual_counts_prefix_ctrl_macro_count_and_paste() {
        // 1. Select mode printable key deletes selection, inserts char, enters Insert.
        let mut rope = Rope::from_text("hello world");
        let mut engine = ModalEngine::new();
        type_chars(&mut engine, &mut rope, "v4l");
        engine.handle_key(&mut rope, KeyChord::ctrl('g'));
        assert_eq!(engine.mode(), VimMode::Select);
        let eff = engine.handle_key(&mut rope, KeyChord::char('X'));
        assert_eq!(engine.mode(), VimMode::Insert);
        assert_eq!(rope.to_string_owned(), "X world");
        assert_eq!(
            eff,
            ModalEffect::BufferEdited {
                cursor_byte: 1,
                range_start: 0,
                deleted_bytes: 5,
                inserted_bytes: 1,
            }
        );

        // 2. Visual mode respects count digits (`v2w`, `V2j`).
        let mut rope_v = Rope::from_text("one two three four");
        let mut eng_v = ModalEngine::new();
        type_chars(&mut eng_v, &mut rope_v, "v2wd");
        assert_eq!(rope_v.to_string_owned(), "hree four");

        let mut rope_vl = Rope::from_text("l1\nl2\nl3\nl4\n");
        let mut eng_vl = ModalEngine::new();
        type_chars(&mut eng_vl, &mut rope_vl, "V2jd");
        assert_eq!(rope_vl.to_string_owned(), "l4\n");

        // 3. `r` + `Ctrl+a` does not replace character.
        let mut rope_r = Rope::from_text("hello");
        let mut eng_r = ModalEngine::new();
        eng_r.handle_key(&mut rope_r, KeyChord::char('r'));
        let r_eff = eng_r.handle_key(&mut rope_r, KeyChord::ctrl('a'));
        assert_eq!(r_eff, ModalEffect::Noop);
        assert_eq!(rope_r.to_string_owned(), "hello");

        // 4. `5@a` repeats recorded macro keys 5 times.
        let mut rope_m = Rope::from_text("abcdef");
        let mut eng_m = ModalEngine::new();
        type_chars(&mut eng_m, &mut rope_m, "qaxq");
        let play_eff = type_chars(&mut eng_m, &mut rope_m, "5@a").pop().unwrap();
        assert_eq!(
            play_eff,
            ModalEffect::MacroPlaybackRequested {
                register: 'a',
                keys: vec![KeyChord::char('x'); 5],
            }
        );

        // 5. Linewise paste preserves blank lines and normalizes missing trailing `\n` before repeating.
        let mut rope_p = Rope::from_text("base");
        let mut eng_p = ModalEngine::new();
        eng_p
            .registers_mut()
            .record_yank(None, RegisterEntry::new("row", RegisterKind::Linewise));
        type_chars(&mut eng_p, &mut rope_p, "2p");
        assert_eq!(rope_p.to_string_owned(), "base\nrow\nrow");

        let mut rope_blank = Rope::from_text("base");
        let mut eng_blank = ModalEngine::new();
        eng_blank
            .registers_mut()
            .record_yank(None, RegisterEntry::new("\n", RegisterKind::Linewise));
        type_chars(&mut eng_blank, &mut rope_blank, "2p");
        assert_eq!(rope_blank.to_string_owned(), "base\n\n");
    }

    #[test]
    fn motion_vertical_overflow_d1g_docend_and_ex_goto_line() {
        // 1. `Motion::Up`/`Down` with `usize::MAX` never overflows signed cast.
        let rope = Rope::from_text("a\nb\nc");
        assert_eq!(resolve_motion(&rope, 0, Motion::Down, usize::MAX), 4);
        assert_eq!(resolve_motion(&rope, 4, Motion::Up, usize::MAX), 0);

        // 2. `d1G` deletes up to line 1 instead of jumping to EOF.
        let mut rope_g = Rope::from_text("line1\nline2\nline3\n");
        let mut eng_g = ModalEngine::new();
        type_chars(&mut eng_g, &mut rope_g, "jd1G");
        assert_eq!(rope_g.to_string_owned(), "line3\n");

        // 3. `DocEnd` skips phantom empty trailing line after final `\n`.
        let trailing = Rope::from_text("first\n  second\n");
        let pos = resolve_motion(&trailing, 0, Motion::DocEnd, 1);
        assert_eq!(pos, trailing.to_string_owned().find("second").unwrap());

        // 4. Ex `:$` and `:.+5` parse as `ExCommandKind::GotoLine`.
        let last_cmd = parse_ex_command(":$").unwrap();
        assert_eq!(last_cmd.range, ExRange::Single(LineAddress::Last));
        assert_eq!(last_cmd.kind, ExCommandKind::GotoLine(LineAddress::Last));
        assert_eq!(last_cmd.range.resolve_lines(10, 2, None).unwrap(), 9..10);

        let rel_cmd = parse_ex_command(":.+5").unwrap();
        let expected_rel = LineAddress::Offset {
            base: Box::new(LineAddress::Current),
            delta: 5,
        };
        assert_eq!(rel_cmd.range, ExRange::Single(expected_rel.clone()));
        assert_eq!(rel_cmd.kind, ExCommandKind::GotoLine(expected_rel));
        assert_eq!(rel_cmd.range.resolve_lines(10, 2, None).unwrap(), 7..8);

        // 5. Backslash is disallowed as a `:s` delimiter.
        assert!(matches!(
            parse_ex_command(r":s\foo\bar\g"),
            Err(ExError::InvalidSubstitute(_))
        ));
    }

    // ========================================================================
    // 7. Proptest Fuzzing Suites
    // ========================================================================

    fn unicode_text_strategy() -> impl Strategy<Value = String> {
        let pool: Vec<&'static str> = vec![
            "a",
            "b",
            "Z",
            "0",
            "_",
            "-",
            " ",
            "\t",
            "\n",
            "\r\n",
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            "<",
            ">",
            "\"",
            "'",
            "`",
            ".",
            ",",
            "!",
            "🚀",
            "你好",
            "é",
            "Case",
            "snake_var",
        ];
        prop::collection::vec(prop::sample::select(pool), 0..80).prop_map(|parts| parts.concat())
    }

    fn motion_strategy() -> impl Strategy<Value = Motion> {
        prop::sample::select(vec![
            Motion::Left,
            Motion::Right,
            Motion::Up,
            Motion::Down,
            Motion::WordForward,
            Motion::WordEnd,
            Motion::WordBack,
            Motion::LineStart,
            Motion::FirstNonBlank,
            Motion::LineEnd,
            Motion::DocStart,
            Motion::DocEnd,
            Motion::GotoLine(2),
            Motion::find_forward('a'),
            Motion::find_backward('a'),
            Motion::till_forward('🚀'),
            Motion::till_backward('('),
            Motion::MatchingBracket,
        ])
    }

    fn text_object_strategy()
    -> impl Strategy<Value = (TextObjectKind, TextObjectScope, TextObjectDirection)> {
        let kinds = prop::sample::select(vec![
            TextObjectKind::Word,
            TextObjectKind::BigWord,
            TextObjectKind::Quote('"'),
            TextObjectKind::Quote('\''),
            TextObjectKind::Parens,
            TextObjectKind::Brackets,
            TextObjectKind::Braces,
            TextObjectKind::AngleBrackets,
            TextObjectKind::Paragraph,
            TextObjectKind::SubWord,
            TextObjectKind::EntireBuffer,
        ]);
        let scopes = prop::sample::select(vec![TextObjectScope::Inner, TextObjectScope::Around]);
        let dirs = prop::sample::select(vec![
            TextObjectDirection::Current,
            TextObjectDirection::Next,
            TextObjectDirection::Last,
        ]);
        (kinds, scopes, dirs)
    }

    proptest! {
        #[test]
        fn motions_always_return_valid_utf8_boundaries(
            text in unicode_text_strategy(),
            raw_cursor in 0usize..512,
            motion in motion_strategy(),
            count in 0usize..8,
        ) {
            let rope = Rope::from_text(&text);
            let out = resolve_motion(&rope, raw_cursor, motion, count);
            prop_assert!(out <= text.len());
            prop_assert!(text.is_char_boundary(out));
        }

        #[test]
        fn text_objects_always_return_valid_utf8_ranges(
            text in unicode_text_strategy(),
            raw_cursor in 0usize..512,
            (kind, scope, dir) in text_object_strategy(),
        ) {
            let rope = Rope::from_text(&text);
            if let Some(range) = resolve_text_object(&rope, raw_cursor, kind, scope, dir) {
                prop_assert!(range.start <= range.end);
                prop_assert!(range.end <= text.len());
                prop_assert!(text.is_char_boundary(range.start));
                prop_assert!(text.is_char_boundary(range.end));
            }
        }

        #[test]
        fn modal_engine_random_keystrokes_preserve_utf8_and_never_panic(
            text in unicode_text_strategy(),
            keys in prop::collection::vec(
                prop::sample::select(vec![
                    KeyChord::char('h'),
                    KeyChord::char('j'),
                    KeyChord::char('k'),
                    KeyChord::char('l'),
                    KeyChord::char('w'),
                    KeyChord::char('e'),
                    KeyChord::char('b'),
                    KeyChord::char('0'),
                    KeyChord::char('^'),
                    KeyChord::char('$'),
                    KeyChord::char('g'),
                    KeyChord::char('G'),
                    KeyChord::char('d'),
                    KeyChord::char('c'),
                    KeyChord::char('y'),
                    KeyChord::char('i'),
                    KeyChord::char('a'),
                    KeyChord::char('o'),
                    KeyChord::char('p'),
                    KeyChord::char('P'),
                    KeyChord::char('x'),
                    KeyChord::char('v'),
                    KeyChord::char('V'),
                    KeyChord::char('>'),
                    KeyChord::char('<'),
                    KeyChord::char('~'),
                    KeyChord::char('J'),
                    KeyChord::char('.'),
                    KeyChord::char('"'),
                    KeyChord::char('('),
                    KeyChord::char(' '),
                    KeyChord::char('🚀'),
                    KeyChord::escape(),
                    KeyChord::backspace(),
                    KeyChord::enter(),
                    KeyChord::ctrl('h'),
                ]),
                1..60,
            ),
        ) {
            let mut rope = Rope::from_text(&text);
            let mut engine = ModalEngine::new();
            for chord in keys {
                let _ = engine.handle_key(&mut rope, chord);
                let cur_text = rope.to_string_owned();
                let pos = engine.cursor_byte();
                prop_assert!(pos <= cur_text.len());
                prop_assert!(cur_text.is_char_boundary(pos));
            }
        }

        #[test]
        fn flash_labels_are_always_unique_and_prefix_free(
            chunks in prop::collection::vec(
                prop::sample::select(vec!["ab", "abc", "x ", "abx", "🚀ab", "\n"]),
                1..50,
            ),
        ) {
            let text = chunks.concat();
            let engine = FlashEngine::new();
            let targets = engine.compute_flash_targets(
                &[FlashSplit { split_id: 0, text: text.clone() }],
                "ab",
                FlashCaseMode::SmartCase,
            );
            let labels: Vec<&str> = targets.iter().map(|t| t.label.as_str()).collect();
            let unique: BTreeSet<&str> = labels.iter().copied().collect();
            prop_assert_eq!(unique.len(), labels.len());
            for (i, a) in labels.iter().enumerate() {
                prop_assert!(!a.is_empty());
                for (j, b) in labels.iter().enumerate() {
                    if i != j {
                        prop_assert!(!b.starts_with(a), "label `{a}` is prefix of `{b}`");
                    }
                }
            }
            for t in &targets {
                prop_assert!(t.byte_offset + t.match_len <= text.len());
                prop_assert!(text.is_char_boundary(t.byte_offset));
                prop_assert!(text.is_char_boundary(t.byte_offset + t.match_len));
            }
        }

        #[test]
        fn substitute_preview_hunks_match_changed_line_count(
            text in unicode_text_strategy(),
            global in any::<bool>(),
            ignore_case in any::<bool>(),
        ) {
            let line_count = text.split_inclusive('\n').count().max(1);
            let res = execute_substitute(
                &text,
                0..line_count,
                "a",
                "ZZ",
                SubstituteFlags {
                    global,
                    confirm: false,
                    ignore_case,
                },
            )
            .unwrap();
            prop_assert_eq!(res.lines_changed, res.preview_hunks.len());
        }

        #[test]
        fn dir_buffer_diff_unmodified_round_trip_is_noop_and_mutations_apply_cleanly(
            names in prop::collection::btree_set(
                prop::sample::select(vec!["alpha.rs", "beta.txt", "gamma", "delta.md", "eps"]),
                1..=5,
            ),
            drop_first in any::<bool>(),
            add_file in any::<bool>(),
        ) {
            let entries: Vec<DirBufferEntry> = names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    if n.contains('.') {
                        DirBufferEntry::file((i + 1) as u64, *n)
                    } else {
                        DirBufferEntry::dir((i + 1) as u64, *n)
                    }
                })
                .collect();

            // Unmodified render always diffs to empty ops.
            let rendered = DirBufferDiffEngine::render(&entries);
            let noop = DirBufferDiffEngine::diff(&entries, &rendered).unwrap();
            prop_assert!(noop.is_empty());

            // Simulate drop + add and verify applying FsOps matches expected directory state.
            let mut expected: BTreeMap<String, DirBufferEntryKind> = entries
                .iter()
                .map(|e| (e.name.clone(), e.kind))
                .collect();
            let mut edited_lines: Vec<String> = rendered.lines().map(ToOwned::to_owned).collect();
            if drop_first && !edited_lines.is_empty() {
                edited_lines.remove(0);
                expected.remove(&entries[0].name);
            }
            if add_file {
                edited_lines.push("created_file.rs".to_owned());
                expected.insert("created_file.rs".to_owned(), DirBufferEntryKind::File);
            }
            let edited = edited_lines.join("\n");
            let ops = DirBufferDiffEngine::diff(&entries, &edited).unwrap();

            let mut state: BTreeMap<String, DirBufferEntryKind> = entries
                .iter()
                .map(|e| (e.name.clone(), e.kind))
                .collect();
            for op in ops {
                match op {
                    FsOp::Delete { name, .. } => {
                        state.remove(&name);
                    }
                    FsOp::Rename { from, to } => {
                        if let Some(kind) = state.remove(&from) {
                            state.insert(to, kind);
                        }
                    }
                    FsOp::CreateDir { name } => {
                        state.insert(name, DirBufferEntryKind::Directory);
                    }
                    FsOp::CreateFile { name } => {
                        state.insert(name, DirBufferEntryKind::File);
                    }
                }
            }
            prop_assert_eq!(state, expected);
        }

        #[test]
        fn universal_shell_hotkeys_never_collide(
            profile_idx in 0usize..3,
            mode_idx in 0usize..11,
            focus_idx in 0usize..4,
            alt_digit in 1u8..=9,
        ) {
            let profiles = [
                InputProfile::Standard,
                InputProfile::Modal,
                InputProfile::Hybrid,
            ];
            let modes = [
                VimMode::Normal,
                VimMode::Insert,
                VimMode::VisualChar,
                VimMode::VisualLine,
                VimMode::VisualBlock,
                VimMode::Select,
                VimMode::Replace,
                VimMode::VirtualReplace,
                VimMode::OperatorPending,
                VimMode::CommandLine,
                VimMode::Terminal,
            ];
            let focuses = [
                FocusTarget::EditorPane,
                FocusTarget::WebPanel,
                FocusTarget::TerminalPane,
                FocusTarget::ChromeToolbar,
            ];
            let p = profiles[profile_idx];
            let m = modes[mode_idx];
            let f = focuses[focus_idx];

            prop_assert_eq!(arbitrate_key(p, m, f, KeyChord::function(2)), KeyRoute::ShellChrome);
            prop_assert_eq!(arbitrate_key(p, m, f, KeyChord::function(4)), KeyRoute::ShellChrome);
            prop_assert_eq!(
                arbitrate_key(p, m, f, KeyChord::alt((b'0' + alt_digit) as char)),
                KeyRoute::ShellChrome
            );
        }
    }
}
