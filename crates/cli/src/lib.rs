//! Fast, zero-dependency-bloat CLI parser and command dispatcher for Ecclesia Editor.
//!
//! Parses invocation arguments deterministically in microseconds with full Windows path
//! awareness (`C:\Projects\main.rs:42:10`, `\\?\C:\...`, drive letters), stdin piping (`-`),
//! diff/merge workflows, live log tailing (`--tail`), hex inspection (`--hex`), quick notes
//! (`--note`), remote/WSL sessions (`--remote`, `--wsl`), and isolation/profile switches
//! (`--wait`, `--offline`, `--portable`, `--profile`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Target file or directory path with optional 1-based line and column coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTarget {
    /// Filesystem path to open.
    pub path: PathBuf,
    /// Optional 1-based line number parsed from a `:line` suffix.
    pub line: Option<usize>,
    /// Optional 1-based column number parsed from a `:line:col` suffix.
    pub col: Option<usize>,
}

/// Specialized viewing mode applied when opening targets in [`CliCommand::Open`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OpenViewMode {
    /// Standard code and prose editor.
    #[default]
    Standard,
    /// Live append-following log tail viewer (`--tail`).
    Tail,
    /// Binary hexadecimal inspector and editor (`--hex`).
    Hex,
}

/// Shared session, transport, and isolation flags applicable across CLI commands.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LaunchOptions {
    /// Wait until the opened editor window, tab, diff, or merge closes (`--wait`, `-w`).
    pub wait: bool,
    /// Enforce strict air-gapped offline execution (`--offline`).
    pub offline: bool,
    /// Store configuration, state, and caches adjacent to the executable (`--portable`).
    pub portable: bool,
    /// Named settings/workspace profile (`--profile <name>`).
    pub profile: Option<String>,
    /// Remote host or workspace URI (`--remote <uri>`).
    pub remote: Option<String>,
    /// Windows Subsystem for Linux distribution name (`--wsl <distro>`).
    pub wsl_distro: Option<String>,
}

/// Parsed Ecclesia Editor CLI command ready for IPC or process dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CliCommand {
    /// Print CLI usage documentation and exit cleanly.
    Help,
    /// Print the Ecclesia version string and exit cleanly.
    Version,
    /// Open zero or more files/directories and/or piped stdin content.
    Open {
        /// Positional file or directory targets.
        targets: Vec<FileTarget>,
        /// Whether to ingest standard input (`-`) into an untitled buffer.
        read_stdin: bool,
        /// Active viewer/editor mode (`Standard`, `Tail`, or `Hex`).
        view_mode: OpenViewMode,
        /// Shared launch options.
        options: LaunchOptions,
    },
    /// Open a two-way side-by-side diff (`--diff <left> <right>`).
    Diff {
        /// Left (original) file path.
        left: PathBuf,
        /// Right (modified) file path.
        right: PathBuf,
        /// Shared launch options.
        options: LaunchOptions,
    },
    /// Open a three-way merge tool (`--merge <local> <remote> <base> [output]`).
    Merge {
        /// Local/ours file path.
        local: PathBuf,
        /// Remote/theirs file path.
        remote: PathBuf,
        /// Common ancestor/base file path.
        base: PathBuf,
        /// Optional explicit output file path.
        output: Option<PathBuf>,
        /// Shared launch options.
        options: LaunchOptions,
    },
    /// Open or capture an Ecclesia Note (`--note [title-or-path]`).
    Note {
        /// Optional note title, slug, or file path.
        target: Option<String>,
        /// Shared launch options.
        options: LaunchOptions,
    },
}

/// Outcome produced by [`plan_dispatch`] describing how the CLI binary should execute a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchAction {
    /// Print text directly to standard output and exit with code 0.
    PrintStdout(String),
    /// Dispatch a serialized JSON launch envelope to Ecclesia Editor.
    Launch {
        /// Serialized JSON payload representing the [`CliCommand`].
        payload_json: String,
        /// Whether the launcher should block until the editor closes the session.
        wait: bool,
    },
}

/// Deterministic CLI argument parsing error.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CliParseError {
    /// Encountered an unrecognized option flag.
    #[error("unknown option: {0}")]
    UnknownFlag(String),
    /// Flag requiring an argument was not followed by a non-empty value.
    #[error("missing required value for {flag}")]
    MissingValue {
        /// Canonical flag name whose value was missing.
        flag: &'static str,
    },
    /// Two mutually exclusive flags were specified together.
    #[error("conflicting flags: {first} cannot be combined with {second}")]
    ConflictingFlags {
        /// First flag encountered.
        first: &'static str,
        /// Second conflicting flag.
        second: &'static str,
    },
    /// Positional argument count did not satisfy the active command mode.
    #[error("{mode} requires {expected}, found {found}")]
    InvalidArgumentCount {
        /// Active mode flag (for example, `--diff` or `--merge`).
        mode: &'static str,
        /// Human-readable expected count description.
        expected: &'static str,
        /// Actual number of positional arguments provided.
        found: usize,
    },
    /// Stdin marker (`-`) was supplied with a mode that requires concrete file paths.
    #[error("stdin ('-') cannot be used with {mode}")]
    StdinNotSupportedInMode {
        /// Active mode flag rejecting stdin.
        mode: &'static str,
    },
}

/// Internal mode discriminator while parsing flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandMode {
    Open,
    Diff,
    Merge,
    Note,
}

impl CommandMode {
    const fn flag_name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Diff => "--diff",
            Self::Merge => "--merge",
            Self::Note => "--note",
        }
    }
}

/// Parses a path specification with optional trailing `:line` or `:line:col` coordinates.
///
/// Correctly preserves Windows drive prefixes (`C:\Projects\main.rs`, `C:42`), Windows device and
/// extended-length prefixes (`\\?\C:...`, `\\.\C:...`, `//?/C:...`, `//./C:...`), IPv6 literals
/// (`::1`, `[::1]:8080`), and validates `:line[:col]` atomically so invalid zero coordinates
/// (such as `file.rs:0:5`) never promote the column to a line number.
#[must_use]
pub fn parse_file_location(raw: &str) -> FileTarget {
    if is_ipv6_literal(raw) {
        return FileTarget {
            path: PathBuf::from(raw),
            line: None,
            col: None,
        };
    }

    if let Some((prefix1, num1_str)) = split_trailing_digits(raw) {
        if let Some((prefix2, num2_str)) = split_trailing_digits(prefix1) {
            if let (Ok(line), Ok(col)) = (num2_str.parse::<usize>(), num1_str.parse::<usize>())
                && line > 0
                && col > 0
            {
                return FileTarget {
                    path: PathBuf::from(prefix2),
                    line: Some(line),
                    col: Some(col),
                };
            }
            return FileTarget {
                path: PathBuf::from(raw),
                line: None,
                col: None,
            };
        }

        if let Ok(line) = num1_str.parse::<usize>()
            && line > 0
        {
            return FileTarget {
                path: PathBuf::from(prefix1),
                line: Some(line),
                col: None,
            };
        }
    }

    FileTarget {
        path: PathBuf::from(raw),
        line: None,
        col: None,
    }
}

/// Parses command-line arguments (excluding `argv[0]`) into a [`CliCommand`].
///
/// # Errors
///
/// Returns [`CliParseError`] when unknown flags, missing flag values, conflicting mode switches,
/// or invalid positional argument counts are encountered.
pub fn parse_args(args: &[String]) -> Result<CliCommand, CliParseError> {
    let mut mode = CommandMode::Open;
    let mut view_mode = OpenViewMode::Standard;
    let mut options = LaunchOptions::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut read_stdin = false;
    let mut end_of_options = false;

    let mut idx = 0_usize;
    while idx < args.len() {
        let arg = &args[idx];
        idx += 1;

        if end_of_options {
            positionals.push(arg.clone());
            continue;
        }

        if arg == "--" {
            end_of_options = true;
            continue;
        }

        if arg == "-" {
            read_stdin = true;
            continue;
        }

        match arg.as_str() {
            "-h" | "--help" => return Ok(CliCommand::Help),
            "-V" | "--version" => return Ok(CliCommand::Version),
            "-w" | "--wait" => options.wait = true,
            "--offline" => options.offline = true,
            "--portable" => options.portable = true,
            "-d" | "--diff" => set_command_mode(&mut mode, CommandMode::Diff)?,
            "--merge" => set_command_mode(&mut mode, CommandMode::Merge)?,
            "--note" => set_command_mode(&mut mode, CommandMode::Note)?,
            "--tail" => set_view_mode(&mut view_mode, OpenViewMode::Tail)?,
            "--hex" => set_view_mode(&mut view_mode, OpenViewMode::Hex)?,
            "--profile" => {
                let value = take_flag_value(args, &mut idx, "--profile")?;
                options.profile = Some(value);
            }
            "--remote" => {
                if options.wsl_distro.is_some() {
                    return Err(CliParseError::ConflictingFlags {
                        first: "--wsl",
                        second: "--remote",
                    });
                }
                let value = take_flag_value(args, &mut idx, "--remote")?;
                options.remote = Some(value);
            }
            "--wsl" => {
                if options.remote.is_some() {
                    return Err(CliParseError::ConflictingFlags {
                        first: "--remote",
                        second: "--wsl",
                    });
                }
                let value = take_flag_value(args, &mut idx, "--wsl")?;
                options.wsl_distro = Some(value);
            }
            _ if arg.starts_with("--profile=") => {
                let value = split_inline_value(arg, "--profile")?;
                options.profile = Some(value);
            }
            _ if arg.starts_with("--remote=") => {
                if options.wsl_distro.is_some() {
                    return Err(CliParseError::ConflictingFlags {
                        first: "--wsl",
                        second: "--remote",
                    });
                }
                let value = split_inline_value(arg, "--remote")?;
                options.remote = Some(value);
            }
            _ if arg.starts_with("--wsl=") => {
                if options.remote.is_some() {
                    return Err(CliParseError::ConflictingFlags {
                        first: "--remote",
                        second: "--wsl",
                    });
                }
                let value = split_inline_value(arg, "--wsl")?;
                options.wsl_distro = Some(value);
            }
            _ if arg.starts_with('-') => {
                return Err(CliParseError::UnknownFlag(arg.clone()));
            }
            _ => {
                positionals.push(arg.clone());
            }
        }
    }

    // Specialized open modes (`--tail`, `--hex`) are incompatible with `--diff`, `--merge`, `--note`.
    if mode != CommandMode::Open && view_mode != OpenViewMode::Standard {
        let view_flag = match view_mode {
            OpenViewMode::Tail => "--tail",
            OpenViewMode::Hex => "--hex",
            OpenViewMode::Standard => unreachable!("checked view_mode != Standard"),
        };
        return Err(CliParseError::ConflictingFlags {
            first: mode.flag_name(),
            second: view_flag,
        });
    }

    match mode {
        CommandMode::Open => {
            let targets = positionals
                .iter()
                .map(|raw| parse_file_location(raw))
                .collect();
            Ok(CliCommand::Open {
                targets,
                read_stdin,
                view_mode,
                options,
            })
        }
        CommandMode::Diff => {
            if read_stdin {
                return Err(CliParseError::StdinNotSupportedInMode { mode: "--diff" });
            }
            if positionals.len() != 2 {
                return Err(CliParseError::InvalidArgumentCount {
                    mode: "--diff",
                    expected: "exactly 2 file paths (<left> <right>)",
                    found: positionals.len(),
                });
            }
            let mut iter = positionals.into_iter();
            let left = PathBuf::from(iter.next().expect("checked len == 2"));
            let right = PathBuf::from(iter.next().expect("checked len == 2"));
            Ok(CliCommand::Diff {
                left,
                right,
                options,
            })
        }
        CommandMode::Merge => {
            if read_stdin {
                return Err(CliParseError::StdinNotSupportedInMode { mode: "--merge" });
            }
            if !(3..=4).contains(&positionals.len()) {
                return Err(CliParseError::InvalidArgumentCount {
                    mode: "--merge",
                    expected: "3 or 4 file paths (<local> <remote> <base> [output])",
                    found: positionals.len(),
                });
            }
            let mut iter = positionals.into_iter();
            let local = PathBuf::from(iter.next().expect("checked len >= 3"));
            let remote = PathBuf::from(iter.next().expect("checked len >= 3"));
            let base = PathBuf::from(iter.next().expect("checked len >= 3"));
            let output = iter.next().map(PathBuf::from);
            Ok(CliCommand::Merge {
                local,
                remote,
                base,
                output,
                options,
            })
        }
        CommandMode::Note => {
            if read_stdin {
                return Err(CliParseError::StdinNotSupportedInMode { mode: "--note" });
            }
            if positionals.len() > 1 {
                return Err(CliParseError::InvalidArgumentCount {
                    mode: "--note",
                    expected: "at most 1 note title or path",
                    found: positionals.len(),
                });
            }
            Ok(CliCommand::Note {
                target: positionals.into_iter().next(),
                options,
            })
        }
    }
}

/// Converts a parsed [`CliCommand`] into a concrete [`DispatchAction`].
///
/// # Errors
///
/// Returns `serde_json::Error` only if JSON serialization of the command payload fails.
pub fn plan_dispatch(command: &CliCommand) -> Result<DispatchAction, serde_json::Error> {
    match command {
        CliCommand::Help => Ok(DispatchAction::PrintStdout(help_text().to_owned())),
        CliCommand::Version => Ok(DispatchAction::PrintStdout(version_text())),
        CliCommand::Open { options, .. }
        | CliCommand::Diff { options, .. }
        | CliCommand::Merge { options, .. }
        | CliCommand::Note { options, .. } => {
            let payload_json = serde_json::to_string(command)?;
            Ok(DispatchAction::Launch {
                payload_json,
                wait: options.wait,
            })
        }
    }
}

/// Returns the formatted CLI help text displayed for `--help` / `-h`.
#[must_use]
pub const fn help_text() -> &'static str {
    concat!(
        "Ecclesia Editor CLI\n\n",
        "USAGE:\n",
        "    ecclesia [OPTIONS] [PATH[:LINE[:COL]] ...]\n",
        "    ecclesia -                           Read initial buffer from stdin\n",
        "    ecclesia -d, --diff <LEFT> <RIGHT>   Compare two files side by side\n",
        "    ecclesia --merge <LOCAL> <REMOTE> <BASE> [OUTPUT]\n",
        "    ecclesia --note [TITLE|PATH]         Open or capture a quick note\n\n",
        "OPTIONS:\n",
        "    -d, --diff              Compare two files side by side\n",
        "    -w, --wait              Wait until the opened session closes\n",
        "        --tail              Open target(s) in live log-tailing mode\n",
        "        --hex               Open target(s) in binary hexadecimal mode\n",
        "        --remote <URI>      Connect to a remote Ecclesia workspace\n",
        "        --wsl <DISTRO>      Open inside a Windows Subsystem for Linux distro\n",
        "        --offline           Disable all outbound network connections\n",
        "        --portable          Store config and cache next to the executable\n",
        "        --profile <NAME>    Launch with a named settings profile\n",
        "    -h, --help              Print this help message\n",
        "    -V, --version           Print version information\n",
    )
}

/// Returns the version banner displayed for `--version` / `-V`.
#[must_use]
pub fn version_text() -> String {
    format!("ecclesia {}", env!("CARGO_PKG_VERSION"))
}

fn set_command_mode(current: &mut CommandMode, next: CommandMode) -> Result<(), CliParseError> {
    if *current != CommandMode::Open && *current != next {
        return Err(CliParseError::ConflictingFlags {
            first: current.flag_name(),
            second: next.flag_name(),
        });
    }
    *current = next;
    Ok(())
}

fn set_view_mode(current: &mut OpenViewMode, next: OpenViewMode) -> Result<(), CliParseError> {
    if *current != OpenViewMode::Standard && *current != next {
        let first = match *current {
            OpenViewMode::Tail => "--tail",
            OpenViewMode::Hex => "--hex",
            OpenViewMode::Standard => "standard",
        };
        let second = match next {
            OpenViewMode::Tail => "--tail",
            OpenViewMode::Hex => "--hex",
            OpenViewMode::Standard => "standard",
        };
        return Err(CliParseError::ConflictingFlags { first, second });
    }
    *current = next;
    Ok(())
}

fn take_flag_value(
    args: &[String],
    idx: &mut usize,
    flag: &'static str,
) -> Result<String, CliParseError> {
    let Some(value) = args.get(*idx) else {
        return Err(CliParseError::MissingValue { flag });
    };
    if value.is_empty() || value.starts_with('-') {
        return Err(CliParseError::MissingValue { flag });
    }
    *idx += 1;
    Ok(value.clone())
}

fn split_inline_value(arg: &str, flag: &'static str) -> Result<String, CliParseError> {
    let prefix_len = flag.len() + 1;
    let value = &arg[prefix_len..];
    if value.is_empty() {
        return Err(CliParseError::MissingValue { flag });
    }
    Ok(value.to_owned())
}

fn split_trailing_digits(input: &str) -> Option<(&str, &str)> {
    let colon_idx = input.rfind(':')?;
    let head = &input[..colon_idx];
    let tail = &input[colon_idx + 1..];

    if head.is_empty() || is_windows_drive_prefix(head) {
        return None;
    }
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((head, tail))
}

fn is_ipv6_literal(raw: &str) -> bool {
    if raw.contains("::") {
        return true;
    }
    if let Some(rest) = raw.strip_prefix('[')
        && let Some((inside, after)) = rest.split_once(']')
        && inside.contains(':')
        && (after.is_empty() || after.starts_with(':'))
    {
        return true;
    }
    raw.parse::<std::net::Ipv6Addr>().is_ok()
}

fn is_windows_drive_prefix(head: &str) -> bool {
    let bytes = head.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        return true;
    }
    // Protect Windows extended-length and device prefixes (`\\?\C`, `\\.\C`, `//?/C`, `//./C`).
    bytes.len() == 5
        && (head.starts_with(r"\\?\")
            || head.starts_with(r"\\.\")
            || head.starts_with("//?/")
            || head.starts_with("//./"))
        && bytes[4].is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_posix_and_windows_file_locations() {
        assert_eq!(
            parse_file_location("src/main.rs:42:10"),
            FileTarget {
                path: PathBuf::from("src/main.rs"),
                line: Some(42),
                col: Some(10),
            }
        );

        assert_eq!(
            parse_file_location(r"C:\Projects\main.rs:42:10"),
            FileTarget {
                path: PathBuf::from(r"C:\Projects\main.rs"),
                line: Some(42),
                col: Some(10),
            }
        );

        assert_eq!(
            parse_file_location(r"C:\Projects\main.rs:42"),
            FileTarget {
                path: PathBuf::from(r"C:\Projects\main.rs"),
                line: Some(42),
                col: None,
            }
        );

        assert_eq!(
            parse_file_location(r"C:\Projects\main.rs"),
            FileTarget {
                path: PathBuf::from(r"C:\Projects\main.rs"),
                line: None,
                col: None,
            }
        );

        assert_eq!(
            parse_file_location(r"\\?\C:\Projects\deep\file.rs:100:5"),
            FileTarget {
                path: PathBuf::from(r"\\?\C:\Projects\deep\file.rs"),
                line: Some(100),
                col: Some(5),
            }
        );

        // Drive-relative path `C:42` must never be split into drive letter `C` + line 42
        assert_eq!(
            parse_file_location("C:42"),
            FileTarget {
                path: PathBuf::from("C:42"),
                line: None,
                col: None,
            }
        );
    }

    #[test]
    fn parses_open_workspace_stdin_tail_and_hex() {
        let dot = parse_args(&vec_s(&["."])).unwrap();
        assert_eq!(
            dot,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from("."),
                    line: None,
                    col: None,
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Standard,
                options: LaunchOptions::default(),
            }
        );

        let stdin_cmd = parse_args(&vec_s(&["-", "--wait"])).unwrap();
        assert_eq!(
            stdin_cmd,
            CliCommand::Open {
                targets: Vec::new(),
                read_stdin: true,
                view_mode: OpenViewMode::Standard,
                options: LaunchOptions {
                    wait: true,
                    ..LaunchOptions::default()
                },
            }
        );

        let tail_cmd = parse_args(&vec_s(&["--tail", r"C:\logs\server.log"])).unwrap();
        assert_eq!(
            tail_cmd,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from(r"C:\logs\server.log"),
                    line: None,
                    col: None,
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Tail,
                options: LaunchOptions::default(),
            }
        );

        let hex_cmd = parse_args(&vec_s(&["--hex", "firmware.bin"])).unwrap();
        assert_eq!(
            hex_cmd,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from("firmware.bin"),
                    line: None,
                    col: None,
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Hex,
                options: LaunchOptions::default(),
            }
        );
    }

    #[test]
    fn parses_diff_merge_and_note_modes() {
        let diff_cmd = parse_args(&vec_s(&["--diff", "old.rs", "new.rs", "--wait"])).unwrap();
        assert_eq!(
            diff_cmd,
            CliCommand::Diff {
                left: PathBuf::from("old.rs"),
                right: PathBuf::from("new.rs"),
                options: LaunchOptions {
                    wait: true,
                    ..LaunchOptions::default()
                },
            }
        );

        let merge_cmd = parse_args(&vec_s(&[
            "--merge",
            "local.rs",
            "remote.rs",
            "base.rs",
            "merged.rs",
        ]))
        .unwrap();
        assert_eq!(
            merge_cmd,
            CliCommand::Merge {
                local: PathBuf::from("local.rs"),
                remote: PathBuf::from("remote.rs"),
                base: PathBuf::from("base.rs"),
                output: Some(PathBuf::from("merged.rs")),
                options: LaunchOptions::default(),
            }
        );

        let note_cmd = parse_args(&vec_s(&["--note", "Sermon Outline"])).unwrap();
        assert_eq!(
            note_cmd,
            CliCommand::Note {
                target: Some("Sermon Outline".to_owned()),
                options: LaunchOptions::default(),
            }
        );

        let quick_note = parse_args(&vec_s(&["--note"])).unwrap();
        assert_eq!(
            quick_note,
            CliCommand::Note {
                target: None,
                options: LaunchOptions::default(),
            }
        );
    }

    #[test]
    fn parses_remote_wsl_offline_portable_and_profile_flags() {
        let remote_cmd = parse_args(&vec_s(&[
            "--remote",
            "ssh://dev@buildbox/repo",
            "--offline",
            "--portable",
            "--profile",
            "academic",
            "thesis.typ:12:4",
        ]))
        .unwrap();
        assert_eq!(
            remote_cmd,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from("thesis.typ"),
                    line: Some(12),
                    col: Some(4),
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Standard,
                options: LaunchOptions {
                    wait: false,
                    offline: true,
                    portable: true,
                    profile: Some("academic".to_owned()),
                    remote: Some("ssh://dev@buildbox/repo".to_owned()),
                    wsl_distro: None,
                },
            }
        );

        let wsl_cmd = parse_args(&vec_s(&[
            "--wsl=Ubuntu-24.04",
            "--profile=rust",
            "/home/example/project",
        ]))
        .unwrap();
        assert_eq!(
            wsl_cmd,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from("/home/example/project"),
                    line: None,
                    col: None,
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Standard,
                options: LaunchOptions {
                    wait: false,
                    offline: false,
                    portable: false,
                    profile: Some("rust".to_owned()),
                    remote: None,
                    wsl_distro: Some("Ubuntu-24.04".to_owned()),
                },
            }
        );
    }

    #[test]
    fn rejects_conflicting_and_invalid_invocations() {
        assert_eq!(
            parse_args(&vec_s(&["--tail", "--hex", "a.bin"])).unwrap_err(),
            CliParseError::ConflictingFlags {
                first: "--tail",
                second: "--hex",
            }
        );

        assert_eq!(
            parse_args(&vec_s(&["--remote", "ssh://a", "--wsl", "Ubuntu"])).unwrap_err(),
            CliParseError::ConflictingFlags {
                first: "--remote",
                second: "--wsl",
            }
        );

        assert_eq!(
            parse_args(&vec_s(&["--diff", "only-one.rs"])).unwrap_err(),
            CliParseError::InvalidArgumentCount {
                mode: "--diff",
                expected: "exactly 2 file paths (<left> <right>)",
                found: 1,
            }
        );

        assert_eq!(
            parse_args(&vec_s(&["--profile"])).unwrap_err(),
            CliParseError::MissingValue { flag: "--profile" }
        );

        assert_eq!(
            parse_args(&vec_s(&["--bogus"])).unwrap_err(),
            CliParseError::UnknownFlag("--bogus".to_owned())
        );

        // End-of-options `--` allows dash-prefixed filenames
        let dashed = parse_args(&vec_s(&["--", "-weird.txt:3"])).unwrap();
        assert_eq!(
            dashed,
            CliCommand::Open {
                targets: vec![FileTarget {
                    path: PathBuf::from("-weird.txt"),
                    line: Some(3),
                    col: None,
                }],
                read_stdin: false,
                view_mode: OpenViewMode::Standard,
                options: LaunchOptions::default(),
            }
        );
    }

    #[test]
    fn plans_dispatch_for_help_version_and_launch() {
        assert!(matches!(
            plan_dispatch(&CliCommand::Help).unwrap(),
            DispatchAction::PrintStdout(text) if text.contains("--merge")
        ));
        assert!(matches!(
            plan_dispatch(&CliCommand::Version).unwrap(),
            DispatchAction::PrintStdout(text) if text.starts_with("ecclesia ")
        ));
        let cmd = parse_args(&vec_s(&["--wait", "README.md:5"])).unwrap();
        let action = plan_dispatch(&cmd).unwrap();
        match action {
            DispatchAction::Launch { payload_json, wait } => {
                assert!(wait);
                let round_tripped: CliCommand = serde_json::from_str(&payload_json).unwrap();
                assert_eq!(round_tripped, cmd);
            }
            DispatchAction::PrintStdout(_) => panic!("expected Launch dispatch"),
        }
    }

    #[test]
    fn parse_file_location_guards_device_prefixes_ipv6_and_atomic_zero_coords() {
        // Device / forward-slash extended prefixes with drive-relative numeric suffix must stay intact.
        for verbatim in [
            r"\\.\C:42",
            "//?/C:42",
            "//./C:42",
            "::1",
            "fe80::1:8080",
            "[::1]:8080",
            "[2001:db8:85a3:0:0:8a2e:370:7334]:443",
            "2001:0db8:0000:0000:0000:0000:0000:0001",
            "file.rs:0:5",
            "file.rs:5:0",
            "file.rs:0",
        ] {
            assert_eq!(
                parse_file_location(verbatim),
                FileTarget {
                    path: PathBuf::from(verbatim),
                    line: None,
                    col: None,
                },
                "expected `{verbatim}` not to split into line/col"
            );
        }

        // Valid coordinates after device/forward-slash extended prefixes still parse cleanly.
        assert_eq!(
            parse_file_location(r"\\.\C:\Projects\a.rs:12:3"),
            FileTarget {
                path: PathBuf::from(r"\\.\C:\Projects\a.rs"),
                line: Some(12),
                col: Some(3),
            }
        );
        assert_eq!(
            parse_file_location("//?/C:/Projects/a.rs:12:3"),
            FileTarget {
                path: PathBuf::from("//?/C:/Projects/a.rs"),
                line: Some(12),
                col: Some(3),
            }
        );

        // Help text documents `-d, --diff`.
        assert!(help_text().contains("-d, --diff"));
    }
}
