//! Windows Subsystem for Linux (WSL2) distribution discovery, path translation, and bridge CLI args.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned during WSL path translation or bridge command construction.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WslError {
    /// A WSL distribution name was empty or contained unsafe characters.
    #[error("invalid WSL distribution name `{0}`")]
    InvalidDistro(String),
    /// A Windows filesystem path could not be translated into a WSL POSIX path.
    #[error("invalid Windows path `{0}`")]
    InvalidWindowsPath(String),
    /// A WSL POSIX path did not begin with `/` or contained invalid characters.
    #[error("invalid WSL path `{0}`")]
    InvalidWslPath(String),
}

/// Execution state reported by `wsl -l -v`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WslState {
    /// Distribution VM is actively running.
    Running,
    /// Distribution is installed and stopped.
    Stopped,
    /// Distribution is currently being installed or imported.
    Installing,
    /// Any other state string emitted by `wsl.exe`.
    Unknown(String),
}

impl WslState {
    fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("running") {
            Self::Running
        } else if raw.eq_ignore_ascii_case("stopped") {
            Self::Stopped
        } else if raw.eq_ignore_ascii_case("installing") {
            Self::Installing
        } else {
            Self::Unknown(raw.to_owned())
        }
    }
}

/// Metadata for an installed WSL distribution parsed from `wsl -l -v`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WslDistro {
    /// Distribution name (for example, `"Ubuntu-24.04"`).
    pub name: String,
    /// Current runtime state.
    pub state: WslState,
    /// WSL architecture version (`1` or `2`).
    pub version: u8,
    /// Whether this distribution is the default (`*` marker in `wsl -l -v`).
    pub is_default: bool,
}

/// Decodes raw stdout bytes from `wsl.exe -l -v`, supporting UTF-16LE (with or without BOM) and UTF-8.
#[must_use]
pub fn decode_wsl_output(raw: &[u8]) -> String {
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_le(rest);
    }
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).replace('\0', "");
    }
    // Heuristic: Windows `wsl.exe` commonly emits UTF-16LE without BOM when `WSL_UTF8` is unset.
    if raw.len() >= 2
        && raw.len().is_multiple_of(2)
        && raw.iter().skip(1).step_by(2).any(|&b| b == 0)
    {
        return decode_utf16_le(raw);
    }
    String::from_utf8_lossy(raw).replace('\0', "")
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16_lossy(&units).replace('\0', "")
}

/// Parses decoded UTF-8 text from `wsl -l -v` into a list of [`WslDistro`] entries.
///
/// Tolerates stray NUL characters, `\r\n` line endings, header rows, and the leading `*`
/// default-distribution marker.
#[must_use]
pub fn parse_wsl_list_verbose(output: &str) -> Vec<WslDistro> {
    let cleaned = output.replace('\0', "");
    let mut distros = Vec::new();

    for raw_line in cleaned.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let (is_default, without_marker) = match trimmed.strip_prefix('*') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, trimmed),
        };

        let tokens: Vec<&str> = without_marker.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }

        // Skip header row such as `NAME   STATE   VERSION`.
        if tokens[0].eq_ignore_ascii_case("name")
            && tokens[tokens.len() - 2].eq_ignore_ascii_case("state")
            && tokens[tokens.len() - 1].eq_ignore_ascii_case("version")
        {
            continue;
        }

        let Ok(version) = tokens[tokens.len() - 1].parse::<u8>() else {
            continue;
        };
        let state = WslState::parse(tokens[tokens.len() - 2]);
        let name = tokens[..tokens.len() - 2].join(" ");
        if name.is_empty() {
            continue;
        }

        distros.push(WslDistro {
            name,
            state,
            version,
            is_default,
        });
    }

    distros
}

/// Decodes raw `wsl -l -v` stdout bytes (UTF-16LE or UTF-8) and parses them into [`WslDistro`] entries.
#[must_use]
pub fn parse_wsl_list_verbose_bytes(raw: &[u8]) -> Vec<WslDistro> {
    let decoded = decode_wsl_output(raw);
    parse_wsl_list_verbose(&decoded)
}

/// Converts a Windows drive or `\\wsl.localhost\<distro>` / `\\wsl$\<distro>` path into a WSL POSIX path.
///
/// Examples:
/// - `C:\Projects\demo\proj` -> `/mnt/c/Projects/demo/proj`
/// - `D:\` -> `/mnt/d`
/// - `\\wsl.localhost\Ubuntu\home\dev` -> `/home/dev`
pub fn windows_to_wsl_path(windows_path: &str) -> Result<String, WslError> {
    let trimmed = windows_path.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(WslError::InvalidWindowsPath(windows_path.to_owned()));
    }

    // Handle WSL UNC paths: `\\wsl.localhost\<distro>\...` or `\\wsl$\<distro>\...`.
    let normalized_slashes = trimmed.replace('/', "\\");
    for prefix in ["\\\\wsl.localhost\\", "\\\\wsl$\\"] {
        if let Some(rest) = strip_prefix_ignore_ascii_case(&normalized_slashes, prefix) {
            let mut parts = rest.splitn(2, '\\');
            let distro = parts.next().unwrap_or("");
            if distro.is_empty() {
                return Err(WslError::InvalidWindowsPath(windows_path.to_owned()));
            }
            let subpath = parts.next().unwrap_or("").trim_matches('\\');
            if subpath.is_empty() {
                return Ok("/".to_owned());
            }
            return Ok(format!("/{}", subpath.replace('\\', "/")));
        }
    }

    // Strip optional Win32 verbatim prefix `\\?\`.
    let bare = normalized_slashes
        .strip_prefix("\\\\?\\")
        .unwrap_or(&normalized_slashes);

    let bytes = bare.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let remainder = &bare[2..];
        if !remainder.is_empty() && !remainder.starts_with('\\') {
            return Err(WslError::InvalidWindowsPath(windows_path.to_owned()));
        }
        let sub = remainder.trim_matches('\\');
        if sub.is_empty() {
            return Ok(format!("/mnt/{drive}"));
        }
        let posix_sub = sub
            .split('\\')
            .filter(|seg| !seg.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        return Ok(format!("/mnt/{drive}/{posix_sub}"));
    }

    Err(WslError::InvalidWindowsPath(windows_path.to_owned()))
}

/// Converts a WSL POSIX path inside `distro` into a Windows drive path or `\\wsl.localhost` UNC path.
///
/// Examples:
/// - `("/mnt/c/Projects/demo", "Ubuntu")` -> `C:\Projects\demo`
/// - `("/home/dev/proj", "Ubuntu")` -> `\\wsl.localhost\Ubuntu\home\dev\proj`
pub fn wsl_to_windows_path(distro: &str, wsl_path: &str) -> Result<String, WslError> {
    validate_distro(distro)?;
    let trimmed = wsl_path.trim();
    if !trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
        || trimmed.split('/').any(|seg| seg == "..")
    {
        return Err(WslError::InvalidWslPath(wsl_path.to_owned()));
    }

    if let Some(after_mnt) = trimmed.strip_prefix("/mnt/") {
        let bytes = after_mnt.as_bytes();
        if !bytes.is_empty()
            && bytes[0].is_ascii_alphabetic()
            && (bytes.len() == 1 || bytes[1] == b'/')
        {
            let drive = (bytes[0] as char).to_ascii_uppercase();
            let sub = after_mnt[1..].trim_matches('/');
            if sub.is_empty() {
                return Ok(format!("{drive}:\\"));
            }
            let win_sub = sub
                .split('/')
                .filter(|seg| !seg.is_empty())
                .collect::<Vec<_>>()
                .join("\\");
            return Ok(format!("{drive}:\\{win_sub}"));
        }
    }

    let sub = trimmed.trim_matches('/');
    if sub.is_empty() {
        return Ok(format!("\\\\wsl.localhost\\{distro}\\"));
    }
    let win_sub = sub
        .split('/')
        .filter(|seg| !seg.is_empty())
        .collect::<Vec<_>>()
        .join("\\");
    Ok(format!("\\\\wsl.localhost\\{distro}\\{win_sub}"))
}

/// Builds `wsl.exe` arguments to launch the Ecclesia remote agent stdio bridge inside `distro`.
pub fn build_wsl_bridge_args(distro: &str, cwd: Option<&str>) -> Result<Vec<String>, WslError> {
    validate_distro(distro)?;
    let mut args = vec!["-d".to_owned(), distro.to_owned()];

    if let Some(dir) = cwd {
        if dir.is_empty() || dir.chars().any(char::is_control) {
            return Err(WslError::InvalidWslPath(dir.to_owned()));
        }
        args.push("--cd".to_owned());
        args.push(dir.to_owned());
    }

    args.push("--".to_owned());
    args.push("ecclesia-remote-agent".to_owned());
    args.push("--stdio".to_owned());
    Ok(args)
}

fn validate_distro(distro: &str) -> Result<(), WslError> {
    if distro.is_empty()
        || distro == "."
        || distro == ".."
        || distro.starts_with('-')
        || distro.contains('\\')
        || distro.contains('/')
        || distro.chars().any(char::is_control)
    {
        return Err(WslError::InvalidDistro(distro.to_owned()));
    }
    Ok(())
}

fn strip_prefix_ignore_ascii_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    if input.len() < prefix.len() || !input.is_char_boundary(prefix.len()) {
        return None;
    }
    let head = &input[..prefix.len()];
    if head.eq_ignore_ascii_case(prefix) {
        Some(&input[prefix.len()..])
    } else {
        None
    }
}
