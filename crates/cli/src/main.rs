//! Thin entry point for the `ecclesia-editor-cli` command-line launcher.

use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ecclesia_cli::{DispatchAction, parse_args, plan_dispatch};

fn editor_binary_name() -> &'static str {
    if cfg!(windows) {
        "ecclesia-editor.exe"
    } else {
        "ecclesia-editor"
    }
}

fn resolve_editor_binary_from(current_exe: Option<&Path>) -> PathBuf {
    let bin_name = editor_binary_name();
    if let Some(dir) = current_exe.and_then(Path::parent) {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return sibling;
        }
        // Installed Windows layouts place `ecclesia-editor-cli.exe` in `{app}\bin` and
        // `ecclesia-editor.exe` in `{app}`.
        if let Some(parent) = dir.parent() {
            let parent_candidate = parent.join(bin_name);
            if parent_candidate.is_file() {
                return parent_candidate;
            }
        }
    }
    PathBuf::from(bin_name)
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let command = match parse_args(&raw_args) {
        Ok(cmd) => cmd,
        Err(err) => {
            let _ = writeln!(
                io::stderr(),
                "ecclesia-editor-cli: {err}\nRun `ecclesia-editor-cli --help` for usage."
            );
            return ExitCode::from(2);
        }
    };

    let action = match plan_dispatch(&command) {
        Ok(action) => action,
        Err(err) => {
            let _ = writeln!(
                io::stderr(),
                "ecclesia-editor-cli: failed to serialize launch request: {err}"
            );
            return ExitCode::FAILURE;
        }
    };

    match action {
        DispatchAction::PrintStdout(text) => {
            let _ = writeln!(io::stdout(), "{text}");
            ExitCode::SUCCESS
        }
        DispatchAction::Launch { payload_json, wait } => {
            if env::var("ECCLESIA_CLI_DRY_RUN").as_deref() == Ok("1") {
                let _ = writeln!(io::stdout(), "{payload_json}");
                return ExitCode::SUCCESS;
            }

            let current_exe = env::current_exe().ok();
            let editor_bin = resolve_editor_binary_from(current_exe.as_deref());
            let mut cmd = Command::new(&editor_bin);
            cmd.args(&raw_args);

            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(err) => {
                    let _ = writeln!(
                        io::stderr(),
                        "ecclesia-editor-cli: failed to launch `{}`: {err}",
                        editor_bin.display()
                    );
                    return ExitCode::FAILURE;
                }
            };

            if wait {
                match child.wait() {
                    Ok(status) => {
                        if status.success() {
                            ExitCode::SUCCESS
                        } else {
                            let code = status
                                .code()
                                .and_then(|c| u8::try_from(c).ok())
                                .filter(|&c| c != 0)
                                .unwrap_or(1);
                            ExitCode::from(code)
                        }
                    }
                    Err(err) => {
                        let _ = writeln!(
                            io::stderr(),
                            "ecclesia-editor-cli: failed while waiting for `{}`: {err}",
                            editor_bin.display()
                        );
                        ExitCode::FAILURE
                    }
                }
            } else {
                ExitCode::SUCCESS
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sibling_and_parent_editor_binary() {
        let base =
            std::env::temp_dir().join(format!("ecclesia_cli_resolve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let bin_dir = base.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        let cli_in_bin = bin_dir.join(if cfg!(windows) {
            "ecclesia-editor-cli.exe"
        } else {
            "ecclesia-editor-cli"
        });
        let editor_in_parent = base.join(editor_binary_name());
        std::fs::write(&editor_in_parent, b"").unwrap();
        assert_eq!(
            resolve_editor_binary_from(Some(&cli_in_bin)),
            editor_in_parent
        );

        let editor_sibling = bin_dir.join(editor_binary_name());
        std::fs::write(&editor_sibling, b"").unwrap();
        assert_eq!(
            resolve_editor_binary_from(Some(&cli_in_bin)),
            editor_sibling
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
