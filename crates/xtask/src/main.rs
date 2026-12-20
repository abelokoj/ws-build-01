//! Workspace automation CLI (`cargo xtask <command>`).
//!
//! Keeps formatting, linting, unit/E2E verification, and Windows installer packaging behind a
//! single zero-dependency Rust entry point across Windows, macOS, and Linux.

#![forbid(unsafe_code)]

use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Network access mode for `cargo` invocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetworkMode {
    /// Pass `--offline` so builds never touch the network unexpectedly.
    Offline,
    /// Allow `cargo` to access crates.io when explicitly requested.
    Online,
}

/// Formatting mode for `cargo fmt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormatMode {
    /// Format workspace source files in place.
    Write,
    /// Verify formatting without mutating files (`--check`).
    Check,
}

/// Parsed `xtask` subcommand and options.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Task {
    /// Run `cargo fmt --check`, `cargo clippy -D warnings`, and workspace tests.
    Verify {
        network: NetworkMode,
        include_e2e: bool,
    },
    /// Format or check formatting across the entire workspace.
    Fmt { mode: FormatMode },
    /// Build release binaries (optional) and package the Windows installer.
    Dist {
        release: Option<u32>,
        out_dir: Option<PathBuf>,
        date: Option<String>,
        build_release: bool,
        network: NetworkMode,
    },
    /// Print CLI usage help.
    Help,
}

/// Error returned when parsing arguments or executing a workspace task fails.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TaskError {
    /// Invalid CLI arguments or unknown command.
    Usage(String),
    /// A task requires an operating system other than the host.
    UnsupportedHost(&'static str),
    /// Failed to locate the repository root.
    WorkspaceRootNotFound,
    /// Failed to spawn a child command.
    SpawnFailed { program: String, detail: String },
    /// A child command exited with a non-zero status.
    CommandFailed { program: String, status: String },
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(msg) => write!(f, "invalid arguments: {msg}\n\n{USAGE}"),
            Self::UnsupportedHost(msg) => write!(f, "unsupported host platform: {msg}"),
            Self::WorkspaceRootNotFound => {
                write!(f, "unable to locate workspace root containing Cargo.toml")
            }
            Self::SpawnFailed { program, detail } => {
                write!(f, "failed to launch `{program}`: {detail}")
            }
            Self::CommandFailed { program, status } => {
                write!(f, "`{program}` exited unsuccessfully ({status})")
            }
        }
    }
}

impl Error for TaskError {}

const USAGE: &str = "\
Usage: cargo xtask <command> [options]

Commands:
  verify [--online] [--e2e]                 Run fmt check, clippy (-D warnings), and workspace tests
  fmt [--check]                             Format (or check formatting of) the workspace
  dist [--release <N>] [--out-dir <DIR>] [--date <YY-MM-DD>] [--build] [--online]
                                            Package the versioned Windows installer
  help                                      Show this help message";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match parse_args(&args).and_then(run_task) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Parses CLI arguments after the program name into a strongly typed [`Task`].
fn parse_args(args: &[String]) -> Result<Task, TaskError> {
    let Some((cmd, rest)) = args.split_first() else {
        return Ok(Task::Help);
    };

    match cmd.as_str() {
        "help" | "-h" | "--help" => Ok(Task::Help),
        "verify" => parse_verify(rest),
        "fmt" => parse_fmt(rest),
        "dist" => parse_dist(rest),
        other => Err(TaskError::Usage(format!("unknown command `{other}`"))),
    }
}

fn parse_verify(args: &[String]) -> Result<Task, TaskError> {
    let mut network = NetworkMode::Offline;
    let mut include_e2e = false;
    for arg in args {
        match arg.as_str() {
            "--online" => network = NetworkMode::Online,
            "--offline" => network = NetworkMode::Offline,
            "--e2e" => include_e2e = true,
            other => {
                return Err(TaskError::Usage(format!(
                    "unexpected flag `{other}` for `verify`"
                )));
            }
        }
    }
    Ok(Task::Verify {
        network,
        include_e2e,
    })
}

fn parse_fmt(args: &[String]) -> Result<Task, TaskError> {
    let mut mode = FormatMode::Write;
    for arg in args {
        match arg.as_str() {
            "--check" => mode = FormatMode::Check,
            other => {
                return Err(TaskError::Usage(format!(
                    "unexpected flag `{other}` for `fmt`"
                )));
            }
        }
    }
    Ok(Task::Fmt { mode })
}

fn parse_dist(args: &[String]) -> Result<Task, TaskError> {
    let mut release: Option<u32> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut date: Option<String> = None;
    let mut build_release = false;
    let mut network = NetworkMode::Offline;

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--release" => {
                let raw = next_value(args, &mut idx, "--release")?;
                let parsed = raw.parse::<u32>().map_err(|_| {
                    TaskError::Usage(format!(
                        "`--release` expects a positive integer, got `{raw}`"
                    ))
                })?;
                if parsed == 0 {
                    return Err(TaskError::Usage(
                        "`--release` expects a positive integer (>= 1)".to_owned(),
                    ));
                }
                release = Some(parsed);
            }
            "--out-dir" => {
                let raw = next_value(args, &mut idx, "--out-dir")?;
                out_dir = Some(PathBuf::from(raw));
            }
            "--date" => {
                let raw = next_value(args, &mut idx, "--date")?;
                date = Some(raw.to_owned());
            }
            "--build" => build_release = true,
            "--online" => network = NetworkMode::Online,
            "--offline" => network = NetworkMode::Offline,
            other => {
                return Err(TaskError::Usage(format!(
                    "unexpected argument `{other}` for `dist`"
                )));
            }
        }
        idx += 1;
    }

    Ok(Task::Dist {
        release,
        out_dir,
        date,
        build_release,
        network,
    })
}

fn next_value<'a>(args: &'a [String], idx: &mut usize, flag: &str) -> Result<&'a str, TaskError> {
    *idx += 1;
    args.get(*idx)
        .map(String::as_str)
        .ok_or_else(|| TaskError::Usage(format!("`{flag}` requires a value")))
}

fn run_task(task: Task) -> Result<(), TaskError> {
    if matches!(task, Task::Help) {
        println!("{USAGE}");
        return Ok(());
    }

    let root = workspace_root()?;
    match task {
        Task::Verify {
            network,
            include_e2e,
        } => run_verify(&root, network, include_e2e),
        Task::Fmt { mode } => run_fmt(&root, mode),
        Task::Dist {
            release,
            out_dir,
            date,
            build_release,
            network,
        } => run_dist(
            &root,
            release,
            out_dir.as_deref(),
            date.as_deref(),
            build_release,
            network,
        ),
        Task::Help => Ok(()),
    }
}

/// Resolves the repository root from `CARGO_MANIFEST_DIR` (`crates/xtask` -> workspace root).
fn workspace_root() -> Result<PathBuf, TaskError> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or(TaskError::WorkspaceRootNotFound)?;
    if root.join("Cargo.toml").is_file() {
        Ok(root)
    } else {
        Err(TaskError::WorkspaceRootNotFound)
    }
}

fn cargo_program() -> String {
    env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

fn powershell_program() -> &'static str {
    if cfg!(windows) {
        "powershell.exe"
    } else {
        "pwsh"
    }
}

fn run_fmt(root: &Path, mode: FormatMode) -> Result<(), TaskError> {
    let cargo = cargo_program();
    let args: &[&str] = match mode {
        FormatMode::Write => &["fmt", "--all"],
        FormatMode::Check => &["fmt", "--all", "--", "--check"],
    };
    run_command(root, &cargo, args)
}

fn run_verify(root: &Path, network: NetworkMode, include_e2e: bool) -> Result<(), TaskError> {
    let cargo = cargo_program();

    run_fmt(root, FormatMode::Check)?;

    let mut clippy_args: Vec<&str> = vec!["clippy"];
    if matches!(network, NetworkMode::Offline) {
        clippy_args.push("--offline");
    }
    clippy_args.extend(["--workspace", "--all-targets", "--", "-D", "warnings"]);
    run_command(root, &cargo, &clippy_args)?;

    let mut test_args: Vec<&str> = vec!["test"];
    if matches!(network, NetworkMode::Offline) {
        test_args.push("--offline");
    }
    if include_e2e {
        test_args.extend(["--workspace", "--lib"]);
    } else {
        test_args.extend(["--workspace", "--exclude", "ecclesia-app", "--lib"]);
    }
    run_command(root, &cargo, &test_args)?;

    let mut xtask_args: Vec<&str> = vec!["test"];
    if matches!(network, NetworkMode::Offline) {
        xtask_args.push("--offline");
    }
    xtask_args.extend(["-p", "xtask"]);
    run_command(root, &cargo, &xtask_args)
}

fn run_dist(
    root: &Path,
    release: Option<u32>,
    out_dir: Option<&Path>,
    date: Option<&str>,
    build_release: bool,
    network: NetworkMode,
) -> Result<(), TaskError> {
    if !cfg!(windows) {
        return Err(TaskError::UnsupportedHost(
            "building the Windows installer requires Inno Setup 6 on Windows",
        ));
    }

    if build_release {
        let cargo = cargo_program();
        let mut build_args: Vec<&str> = vec!["build", "--release"];
        if matches!(network, NetworkMode::Offline) {
            build_args.push("--offline");
        }
        build_args.extend(["-p", "ecclesia-app", "-p", "ecclesia-cli"]);
        run_command(root, &cargo, &build_args)?;
    }

    let script = root
        .join("platforms")
        .join("windows")
        .join("build-installer.ps1");
    let mut args: Vec<String> = vec![
        "-NoProfile".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-File".to_owned(),
        script.display().to_string(),
    ];
    if let Some(rel) = release {
        args.push("-Release".to_owned());
        args.push(rel.to_string());
    }
    if let Some(dir) = out_dir {
        args.push("-OutDir".to_owned());
        args.push(dir.display().to_string());
    }
    if let Some(d) = date {
        args.push("-Date".to_owned());
        args.push(d.to_owned());
    }
    run_command(root, powershell_program(), &args)
}

fn run_command<S: AsRef<OsStr>>(cwd: &Path, program: &str, args: &[S]) -> Result<(), TaskError> {
    let status = Command::new(program)
        .current_dir(cwd)
        .args(args)
        .status()
        .map_err(|err| TaskError::SpawnFailed {
            program: program.to_owned(),
            detail: err.to_string(),
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(TaskError::CommandFailed {
            program: program.to_owned(),
            status: status.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|&v| v.to_owned()).collect()
    }

    #[test]
    fn defaults_to_help_when_no_args() {
        assert_eq!(parse_args(&[]), Ok(Task::Help));
        assert_eq!(parse_args(&s(&["--help"])), Ok(Task::Help));
    }

    #[test]
    fn parses_verify_flags() {
        assert_eq!(
            parse_args(&s(&["verify"])),
            Ok(Task::Verify {
                network: NetworkMode::Offline,
                include_e2e: false,
            })
        );
        assert_eq!(
            parse_args(&s(&["verify", "--online", "--e2e"])),
            Ok(Task::Verify {
                network: NetworkMode::Online,
                include_e2e: true,
            })
        );
        assert!(parse_args(&s(&["verify", "--bogus"])).is_err());
    }

    #[test]
    fn parses_fmt_flags() {
        assert_eq!(
            parse_args(&s(&["fmt"])),
            Ok(Task::Fmt {
                mode: FormatMode::Write
            })
        );
        assert_eq!(
            parse_args(&s(&["fmt", "--check"])),
            Ok(Task::Fmt {
                mode: FormatMode::Check
            })
        );
        assert!(parse_args(&s(&["fmt", "--unknown"])).is_err());
    }

    #[test]
    fn parses_dist_options() {
        assert_eq!(
            parse_args(&s(&[
                "dist",
                "--release",
                "19",
                "--out-dir",
                "dist",
                "--date",
                "26-12-20",
                "--build"
            ])),
            Ok(Task::Dist {
                release: Some(19),
                out_dir: Some(PathBuf::from("dist")),
                date: Some("26-12-20".to_owned()),
                build_release: true,
                network: NetworkMode::Offline,
            })
        );
        assert!(parse_args(&s(&["dist", "--release", "0"])).is_err());
        assert!(parse_args(&s(&["dist", "--release", "abc"])).is_err());
    }

    #[test]
    fn resolves_workspace_root() {
        let root = workspace_root().expect("workspace root exists");
        assert!(root.join("Cargo.toml").is_file());
    }
}
