//! Notepad++ editing powerhouse and ripgrep-backed project search for Ecclesia Editor.
//!
//! Provides line manipulation, a column editor with live preview, 5-color
//! independent style tokens, bookmarks, text transforms/encoders/hashes, an
//! offline JWT inspector, a zero-dependency JSON formatter/minifier, a hex data
//! inspector, a structured macro recorder, ripgrep-powered project search,
//! fuzzy file/grep picking, workspace search-and-replace previews, TODO comment
//! scanning, and big-file/indent-scope/focus-dimming guards.

#![forbid(unsafe_code)]

pub mod column_editor;
pub mod completion_engine;
pub mod find_replace;
pub mod fuzzy_picker;
pub mod hex_inspector;
pub mod line_ops;
pub mod macro_rec;
pub mod mark_style;
pub mod snacks_guard;
pub mod spellcheck;
pub mod text_tools;
pub mod todo_comments;
pub mod transforms;
pub mod workspace_replace;

pub use column_editor::{ColumnSpec, Padding, Radix, apply_column_edit, preview_column_values};
pub use completion_engine::{
    BufferTokenIndex, CompletionCandidate, CompletionRecencyCache, CompletionSourceKind,
    LocalCompletionQuery, PathCompletionContext, WorkspaceTokenPool, builtin_language_snippets,
    collect_local_completions, complete_filesystem_paths, ensemble_completion_score,
    extract_path_context_at_cursor, language_completion_keywords,
};
pub use find_replace::{
    CaseSensitivity, DotMatchesNewline, FileSearchMatches, MatchSpan, ProjectLineMatch,
    SearchError, SearchMode, SearchOptions, WordBoundary, find_matches, replace_all,
    search_project, unescape_extended,
};
pub use fuzzy_picker::{
    LiveGrepHit, PickerCategory, ScoredFileHit, WorkspaceFileEntry,
    extract_buffer_word_completions, fuzzy_filter_files, fuzzy_score_match, index_workspace_files,
    live_grep_workspace, read_file_preview_excerpt,
};
pub use hex_inspector::{
    ByteArrayLang, BytesPerRow, DataInspection, Endianness, HexRow, format_as_byte_array,
    format_hex_dump, format_hex_rows, inspect_bytes,
};
pub use line_ops::{
    DuplicateMode, EmptyMode, FilterKeep, LineOpError, SortKind, SortOrder, TrimSide,
    filter_lines_regex, join_lines, remove_duplicate_lines, remove_empty_lines, reverse_lines,
    sort_lines, spaces_to_tabs, split_lines_at_width, strip_control_chars, tabs_to_spaces,
    trim_whitespace,
};
pub use macro_rec::{
    MacroPlayCount, MacroRecorder, MacroStep, RecordedMacro, RecorderState, replay_steps,
};
pub use mark_style::{BookmarkSet, StyleSlot, StyleTokenManager, StyleTokenRule, StyleTokenSpan};
pub use snacks_guard::{
    BIG_FILE_BYTES_THRESHOLD, BIG_FILE_LINES_THRESHOLD, BigFileStatus, IndentScope,
    classify_big_file, compute_active_indent_scope, compute_focus_paragraph_range,
};
pub use spellcheck::{SpellChecker, SpellIssue, WordSpanAtCursor};
pub use text_tools::{
    TextStats, collapse_whitespace, compute_text_stats, extract_emails, extract_urls, number_lines,
    reverse_characters, rot13, slugify, smart_quotes, smart_title_case, straighten_quotes,
    toggle_bullet_lines, toggle_quote_lines,
};
pub use todo_comments::{TodoCommentMatch, TodoKind, scan_buffer_todos, scan_workspace_todos};
pub use transforms::{
    Base64Variant, CaseKind, HashAlgo, HexCase, JwtInspection, TransformError, base64_decode,
    base64_encode, compute_hash, format_json, hex_decode, hex_encode, html_escape, html_unescape,
    inspect_jwt_offline, minify_json, transform_case, url_decode, url_encode,
};
pub use workspace_replace::{
    FileReplacePreview, ReplaceLinePreview, WorkspaceReplaceQuery, WorkspaceReplaceSummary,
    apply_workspace_replace, matches_glob_pattern, preview_workspace_replace,
};

#[cfg(test)]
mod tests {
    use super::*;

    // ---- line_ops ----

    #[test]
    fn line_ops_sort_variants() {
        let natural = "file10\nfile2\nfile1\nfile20\n";
        assert_eq!(
            sort_lines(natural, SortKind::Natural, SortOrder::Ascending),
            "file1\nfile2\nfile10\nfile20\n"
        );
        assert_eq!(
            sort_lines(natural, SortKind::Natural, SortOrder::Descending),
            "file20\nfile10\nfile2\nfile1\n"
        );

        let ints = "10 items\n-5 items\n2 items\nalpha\n";
        assert_eq!(
            sort_lines(ints, SortKind::Integer, SortOrder::Ascending),
            "-5 items\n2 items\n10 items\nalpha\n"
        );

        let decs = "3.14\n-0.5\n1.2e2\n2.5\n";
        assert_eq!(
            sort_lines(decs, SortKind::Decimal, SortOrder::Ascending),
            "-0.5\n2.5\n3.14\n1.2e2\n"
        );

        let lens = "aaaa\nb\ncc\n";
        assert_eq!(
            sort_lines(lens, SortKind::LineLength, SortOrder::Ascending),
            "b\ncc\naaaa\n"
        );

        let cols = "aa99\nbb11\ncc55\n";
        assert_eq!(
            sort_lines(cols, SortKind::ColumnRange(2, 4), SortOrder::Ascending),
            "bb11\ncc55\naa99\n"
        );

        let ci = "banana\nApple\ncherry\n";
        assert_eq!(
            sort_lines(ci, SortKind::CaseInsensitive, SortOrder::Ascending),
            "Apple\nbanana\ncherry\n"
        );
    }

    #[test]
    fn line_ops_dedup_empty_reverse_join_wrap_trim_tabs_strip_filter() {
        let dup = "a\nb\na\na\nc\nb\n";
        assert_eq!(
            remove_duplicate_lines(dup, DuplicateMode::AllPreservingOrder),
            "a\nb\nc\n"
        );
        assert_eq!(
            remove_duplicate_lines(dup, DuplicateMode::ConsecutiveOnly),
            "a\nb\na\nc\nb\n"
        );
        assert_eq!(
            remove_duplicate_lines(dup, DuplicateMode::KeepOnlyDuplicates),
            "a\nb\n"
        );

        let empties = "a\n\n   \nb\n";
        assert_eq!(
            remove_empty_lines(empties, EmptyMode::StrictlyEmpty),
            "a\n   \nb\n"
        );
        assert_eq!(
            remove_empty_lines(empties, EmptyMode::WhitespaceOnly),
            "a\nb\n"
        );

        assert_eq!(reverse_lines("1\r\n2\r\n3\r\n"), "3\r\n2\r\n1\r\n");
        assert_eq!(join_lines("one\ntwo\nthree\n", ", "), "one, two, three");

        assert_eq!(
            split_lines_at_width("hello world rustacean", 11),
            "hello world\nrustacean"
        );
        assert_eq!(split_lines_at_width("abcdefgh", 3), "abc\ndef\ngh");

        assert_eq!(
            trim_whitespace("  hi  \n\tlo\t", TrimSide::Leading),
            "hi  \nlo\t"
        );
        assert_eq!(
            trim_whitespace("  hi  \n\tlo\t", TrimSide::Trailing),
            "  hi\n\tlo"
        );
        assert_eq!(trim_whitespace("  hi  \n\tlo\t", TrimSide::Both), "hi\nlo");

        assert_eq!(tabs_to_spaces("a\tb\n\tc", 4), "a   b\n    c");
        assert_eq!(spaces_to_tabs("a   b\n    c", 4), "a\tb\n\tc");
        assert_eq!(spaces_to_tabs("abc d", 4), "abc d");

        assert_eq!(strip_control_chars("ok\x00\x07\t\n\r\x1F!"), "ok\t\n\r!");

        let filtered = filter_lines_regex("err: 1\nok: 2\nerr: 3\n", "^err:", FilterKeep::Matching)
            .expect("valid regex");
        assert_eq!(filtered, "err: 1\nerr: 3\n");

        let inverted =
            filter_lines_regex("err: 1\nok: 2\nerr: 3\n", "^err:", FilterKeep::NonMatching)
                .expect("valid regex");
        assert_eq!(inverted, "ok: 2\n");
    }

    // ---- column_editor ----

    #[test]
    fn column_editor_preview_and_apply_with_virtual_spaces() {
        let spec = ColumnSpec::Number {
            initial: 10,
            step: -3,
            repeat: 2,
            radix: Radix::Decimal,
            padding: Padding::LeadingZeros(3),
        };
        assert_eq!(
            preview_column_values(5, &spec),
            vec!["010", "010", "007", "007", "004"]
        );

        let repeat_zero = ColumnSpec::Number {
            initial: 0,
            step: 1,
            repeat: 0,
            radix: Radix::HexUpper,
            padding: Padding::LeadingSpaces(2),
        };
        assert_eq!(
            preview_column_values(3, &repeat_zero),
            vec![" 0", " 1", " 2"]
        );

        let saturating = ColumnSpec::Number {
            initial: i128::MAX - 1,
            step: 10,
            repeat: 1,
            radix: Radix::Decimal,
            padding: Padding::None,
        };
        let sat_vals = preview_column_values(3, &saturating);
        assert_eq!(sat_vals[1], i128::MAX.to_string());
        assert_eq!(sat_vals[2], i128::MAX.to_string());

        let doc = "ab\ncdefg\nh\n";
        let edited = apply_column_edit(doc, 0..=2, 4, &ColumnSpec::Text("X".to_owned()));
        assert_eq!(edited, "ab  X\ncdefXg\nh   X\n");
    }

    // ---- transforms ----

    #[test]
    fn transforms_cases_encoders_hashes_jwt_and_json() {
        assert_eq!(
            transform_case("XMLHttpRequest", CaseKind::Snake),
            "xml_http_request"
        );
        assert_eq!(
            transform_case("hello_world_test", CaseKind::Camel),
            "helloWorldTest"
        );
        assert_eq!(
            transform_case("hello-world-test", CaseKind::Pascal),
            "HelloWorldTest"
        );
        assert_eq!(
            transform_case("helloWorld", CaseKind::ScreamingSnake),
            "HELLO_WORLD"
        );
        assert_eq!(transform_case("helloWorld", CaseKind::Kebab), "hello-world");
        assert_eq!(
            transform_case("hELLo wORLd", CaseKind::Title),
            "Hello World"
        );
        assert_eq!(
            transform_case("HELLO WORLD. second SENTENCE!", CaseKind::Sentence),
            "Hello world. Second sentence!"
        );
        assert_eq!(transform_case("AbC12", CaseKind::Invert), "aBc12");

        let b64 = base64_encode(b"ecclesia?/>", Base64Variant::UrlSafeNoPad);
        assert_eq!(
            base64_decode(&b64, Base64Variant::UrlSafe).expect("valid b64"),
            b"ecclesia?/>"
        );

        let enc_url = url_encode("a+b c/d~e");
        assert_eq!(enc_url, "a%2Bb%20c%2Fd~e");
        assert_eq!(url_decode(&enc_url).expect("valid url"), "a+b c/d~e");

        let escaped = html_escape("<div title=\"a&b\">'x'</div>");
        assert_eq!(
            escaped,
            "&lt;div title=&quot;a&amp;b&quot;&gt;&#39;x&#39;&lt;/div&gt;"
        );
        assert_eq!(html_unescape(&escaped), "<div title=\"a&b\">'x'</div>");
        assert_eq!(html_unescape("&#x41;&#66;"), "AB");

        let hex_s = hex_encode(&[0xDE, 0xAD, 0xBE, 0xEF], HexCase::Upper);
        assert_eq!(hex_s, "DEADBEEF");
        assert_eq!(
            hex_decode("de ad\nbe ef").expect("valid hex"),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );

        // Known test vectors for empty input & "abc"
        assert_eq!(
            compute_hash(b"abc", HashAlgo::Sha256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            compute_hash(b"abc", HashAlgo::Sha1),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            compute_hash(b"abc", HashAlgo::Md5),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(compute_hash(b"123456789", HashAlgo::Crc32), "cbf43926");
        assert_eq!(compute_hash(b"", HashAlgo::Blake3).len(), 64);
        assert_eq!(compute_hash(b"", HashAlgo::Sha512).len(), 128);

        // Offline JWT inspection
        let h = base64_encode(
            br#"{"alg":"HS256","typ":"JWT"}"#,
            Base64Variant::UrlSafeNoPad,
        );
        let p = base64_encode(
            br#"{"sub":"user42","iss":"ecclesia","iat":1700000000,"exp":1700003600}"#,
            Base64Variant::UrlSafeNoPad,
        );
        let jwt = inspect_jwt_offline(&format!("Bearer {h}.{p}.sig_part")).expect("valid jwt");
        assert_eq!(jwt.algorithm.as_deref(), Some("HS256"));
        assert_eq!(jwt.subject.as_deref(), Some("user42"));
        assert_eq!(jwt.issuer.as_deref(), Some("ecclesia"));
        assert_eq!(jwt.expires_at, Some(1_700_003_600));
        assert_eq!(jwt.signature_b64, "sig_part");

        // Zero-dep JSON formatter preserves key order and exact numbers
        let raw_json = r#"{"z":1.00,"a":[true,null,{}],"empty":[]}"#;
        let pretty = format_json(raw_json, 2).expect("valid json");
        assert_eq!(
            pretty,
            "{\n  \"z\": 1.00,\n  \"a\": [\n    true,\n    null,\n    {}\n  ],\n  \"empty\": []\n}"
        );
        assert_eq!(minify_json(&pretty).expect("valid json"), raw_json);
        assert!(format_json("{invalid}", 2).is_err());
    }

    // ---- mark_style ----

    #[test]
    fn style_tokens_and_bookmarks() {
        let text = "alpha beta ALPHA gamma beta";
        let mut mgr = StyleTokenManager::new();
        mgr.mark_slot(
            StyleSlot::One,
            "alpha",
            CaseSensitivity::Insensitive,
            WordBoundary::WholeWord,
        );
        mgr.mark_slot(
            StyleSlot::Three,
            "beta",
            CaseSensitivity::Sensitive,
            WordBoundary::WholeWord,
        );
        assert_eq!(mgr.active_slot_count(), 2);
        assert_eq!(
            mgr.extract_styled_tokens(text, Some(StyleSlot::One)),
            vec!["alpha", "ALPHA"]
        );
        assert_eq!(
            mgr.extract_styled_tokens(text, None),
            vec!["alpha", "beta", "ALPHA", "beta"]
        );

        let next = mgr.next_occurrence(text, StyleSlot::One, 0).expect("hit");
        assert_eq!(next.start, 11);
        let wrapped = mgr.next_occurrence(text, StyleSlot::One, 11).expect("wrap");
        assert_eq!(wrapped.start, 0);
        let prev_wrap = mgr.prev_occurrence(text, StyleSlot::One, 0).expect("wrap");
        assert_eq!(prev_wrap.start, 11);

        mgr.clear_slot(StyleSlot::One);
        assert_eq!(mgr.active_slot_count(), 1);
        mgr.clear_all();
        assert_eq!(mgr.active_slot_count(), 0);

        let doc = "line0\nWARN: a\nline2\nWARN: b\n";
        let mut bm = BookmarkSet::new();
        assert_eq!(bm.mark_regex_lines(doc, "^WARN:").expect("regex"), 2);
        assert_eq!(bm.next(0), Some(1));
        assert_eq!(bm.next(1), Some(3));
        assert_eq!(bm.next(3), Some(1));
        assert_eq!(bm.prev(1), Some(3));

        assert_eq!(bm.copy_bookmarked(doc), "WARN: a\nWARN: b\n");
        assert_eq!(bm.delete_bookmarked(doc), "line0\nline2\n");
        assert_eq!(bm.delete_unmarked(doc), "WARN: a\nWARN: b\n");

        bm.inverse_bookmarks(4);
        assert_eq!(bm.iter().copied().collect::<Vec<_>>(), vec![0, 2]);
    }

    // ---- find_replace ----

    #[test]
    fn find_replace_modes_and_project_search() {
        assert_eq!(
            unescape_extended(r"a\nb\tc\\d\x41\0").expect("valid escape"),
            "a\nb\tc\\dA\0"
        );
        assert!(unescape_extended(r"bad\").is_err());
        assert!(unescape_extended(r"bad\x4").is_err());

        let text = "foo\nbar foo\nFOO";
        let hits = find_matches(
            text,
            "foo",
            SearchOptions {
                mode: SearchMode::Literal,
                case_sensitivity: CaseSensitivity::Insensitive,
                word_boundary: WordBoundary::WholeWord,
                dot_matches_newline: DotMatchesNewline::No,
            },
        )
        .expect("matches");
        assert_eq!(hits.len(), 3);
        assert_eq!((hits[1].line, hits[1].column), (1, 4));

        let (replaced, count) = replace_all(
            "a=1 b=2",
            r"(\w+)=(\d+)",
            "$2:$1",
            SearchOptions {
                mode: SearchMode::Regex,
                ..SearchOptions::default()
            },
        )
        .expect("replace");
        assert_eq!(count, 2);
        assert_eq!(replaced, "1:a 2:b");

        // Project search with ripgrep respecting .gitignore
        let tmp = std::env::temp_dir().join(format!("ecclesia_search_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join(".git")).expect("create .git");
        std::fs::write(tmp.join(".gitignore"), "ignored.txt\n").expect("write gitignore");
        std::fs::write(tmp.join("keep.rs"), "fn hello_ecclesia() {}\n").expect("write keep");
        std::fs::write(tmp.join("ignored.txt"), "hello_ecclesia ignored\n").expect("write ignored");

        let found = search_project(&tmp, "hello_ecclesia", SearchOptions::default(), 10)
            .expect("project search");
        assert_eq!(found.len(), 1);
        assert!(found[0].path.ends_with("keep.rs"));
        assert_eq!(found[0].matches[0].line_number, 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    // ---- hex_inspector ----

    #[test]
    fn hex_inspector_dump_primitives_timestamp_guid_and_export() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&1_700_000_000_i64.to_le_bytes());
        buf.extend_from_slice(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);

        let rows = format_hex_rows(&buf, 0, BytesPerRow::Sixteen);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].byte_count, 16);
        assert!(rows[0].format_line().starts_with("00000000  "));

        let info = inspect_bytes(&buf, 0, Endianness::Little);
        assert_eq!(info.i64_val, Some(1_700_000_000));
        assert_eq!(info.unix_timestamp.as_deref(), Some("2023-11-14T22:13:20Z"));
        assert!(info.guid.is_some());

        let utf8_info = inspect_bytes("🦀".as_bytes(), 0, Endianness::Big);
        assert_eq!(utf8_info.utf8_char, Some('🦀'));

        assert_eq!(
            format_as_byte_array(&[0x48, 0x69], "GREET", ByteArrayLang::Rust),
            "const GREET: &[u8] = &[0x48, 0x69];"
        );
        assert_eq!(
            format_as_byte_array(&[0x48, 0x69], "GREET", ByteArrayLang::C),
            "const unsigned char GREET[] = { 0x48, 0x69 };"
        );
        assert_eq!(
            format_as_byte_array(&[0x48, 0x69], "GREET", ByteArrayLang::Python),
            "GREET = bytes([0x48, 0x69])"
        );
    }

    // ---- macro_rec ----

    #[test]
    fn macro_recorder_record_save_and_replay() {
        let mut rec = MacroRecorder::new();
        assert!(!rec.is_recording());
        rec.record_step(MacroStep::MoveLineStart); // ignored while idle
        rec.start();
        assert!(rec.is_recording());
        rec.record_step(MacroStep::MoveLineStart);
        rec.record_step(MacroStep::InsertText("// ".to_owned()));
        rec.record_step(MacroStep::MoveLineEnd);
        let captured = rec.stop();
        assert_eq!(captured.len(), 3);
        assert!(!rec.is_recording());

        assert!(rec.save_named("comment_line").is_some());
        let saved = rec.get("comment_line").expect("macro exists");
        assert_eq!(saved.steps.len(), 3);

        let mut executed = 0usize;
        let iters = replay_steps(&saved.steps, MacroPlayCount::Times(4), 100, |_| {
            executed += 1;
            true
        });
        assert_eq!(iters, 4);
        assert_eq!(executed, 12);

        let mut ticks = 0usize;
        let eof_iters = replay_steps(&saved.steps, MacroPlayCount::UntilEof, 50, |_| {
            ticks += 1;
            ticks <= 7
        });
        assert_eq!(eof_iters, 2);
    }

    #[test]
    fn audit_regression_tests_for_search_line_ops_and_transforms() {
        // 1. HTML unescape rejects signed numeric refs and stays linear on many '&'.
        assert_eq!(html_unescape("&#+65;&#x+41;&amp;"), "&#+65;&#x+41;&");
        let many_amps = "&".repeat(20_000);
        assert_eq!(html_unescape(&many_amps).len(), 20_000);

        // 2. JWT inspection accepts case-insensitive BEARER prefix and requires JSON objects.
        let h = base64_encode(br#"{"alg":"HS256"}"#, Base64Variant::UrlSafeNoPad);
        let p = base64_encode(br#"{"sub":"u1"}"#, Base64Variant::UrlSafeNoPad);
        let jwt = inspect_jwt_offline(&format!("BEARER {h}.{p}.sig")).expect("BEARER jwt");
        assert_eq!(jwt.subject.as_deref(), Some("u1"));

        let arr = base64_encode(br#"[1,2,3]"#, Base64Variant::UrlSafeNoPad);
        assert!(inspect_jwt_offline(&format!("{arr}.{p}.sig")).is_err());
        assert!(inspect_jwt_offline(&format!("{h}.{arr}.sig")).is_err());

        // 3. Incremental column counting with Unicode & multiple matches on the same line.
        let hits =
            find_matches("αβ foo γδ foo\nfoo", "foo", SearchOptions::default()).expect("matches");
        assert_eq!(hits.len(), 3);
        assert_eq!((hits[0].line, hits[0].column), (0, 3));
        assert_eq!((hits[1].line, hits[1].column), (0, 10));
        assert_eq!((hits[2].line, hits[2].column), (1, 0));

        // 4. Single-pass literal & extended replace_all counts and output.
        let (lit_out, lit_cnt) =
            replace_all("a b a", "a", "$1", SearchOptions::default()).expect("literal replace");
        assert_eq!((lit_out.as_str(), lit_cnt), ("$1 b $1", 2));
        let (ext_out, ext_cnt) = replace_all(
            "x\ty\tx",
            r"\t",
            r"\n",
            SearchOptions {
                mode: SearchMode::Extended,
                ..SearchOptions::default()
            },
        )
        .expect("extended replace");
        assert_eq!((ext_out.as_str(), ext_cnt), ("x\ny\nx", 2));

        // 5. Linear split_lines_at_width on long line.
        let long_line = "word ".repeat(4000);
        let wrapped = split_lines_at_width(&long_line, 20);
        assert!(wrapped.lines().all(|l| l.chars().count() <= 20));

        // 6. Project search aligns match_ranges with lossy UTF-8 line_text
        // (avoid leading 0xFF 0xFE which grep-searcher sniffs as a UTF-16LE BOM).
        let tmp =
            std::env::temp_dir().join(format!("ecclesia_search_lossy_utf8_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create tmp");
        std::fs::write(tmp.join("lossy.txt"), b"prefix \xFF\x80 needle suffix\n")
            .expect("write lossy");
        let found =
            search_project(&tmp, "needle", SearchOptions::default(), 10).expect("project search");
        assert_eq!(found.len(), 1);
        let lm = &found[0].matches[0];
        assert_eq!(lm.match_ranges.len(), 1);
        let (s, e) = lm.match_ranges[0];
        assert_eq!(&lm.line_text[s..e], "needle");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
