//! Cross-platform shell profile auto-detection and OSC 133 shell integration
//! initialization script snippets.

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Supported interactive shell families across Windows, macOS, and Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShellKind {
    /// Cross-platform PowerShell 7+ (`pwsh`).
    PowerShell7,
    /// Legacy Windows PowerShell 5.1 (`powershell.exe`).
    WindowsPowerShell,
    /// Windows Command Prompt (`cmd.exe`).
    Cmd,
    /// Git for Windows Bash (`Git\bin\bash.exe`).
    GitBash,
    /// Windows Subsystem for Linux (`wsl.exe`).
    Wsl,
    /// GNU Bourne-Again Shell (`bash`).
    Bash,
    /// Z Shell (`zsh`).
    Zsh,
    /// Friendly Interactive Shell (`fish`).
    Fish,
    /// Structured-data Nushell (`nu`).
    Nushell,
}

/// Target operating system family used for profile discovery rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetPlatform {
    /// Microsoft Windows.
    Windows,
    /// Apple macOS.
    MacOs,
    /// Linux and other Unix-like systems.
    Linux,
}

impl TargetPlatform {
    /// Returns the compile-time target platform for the current host binary.
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Linux
        }
    }
}

/// Launch configuration for a detected or user-configured terminal shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellProfile {
    /// Stable profile identifier (for example `"pwsh"`, `"bash"`, `"zsh"`).
    pub id: String,
    /// Human-friendly display name shown in the terminal profile picker.
    pub name: String,
    /// Shell family.
    pub kind: ShellKind,
    /// Resolved absolute path to the shell executable.
    pub executable: PathBuf,
    /// Default command-line arguments passed when spawning the shell.
    pub args: Vec<String>,
    /// Extra environment variables `(KEY, VALUE)` applied to the shell process.
    pub env: Vec<(String, String)>,
    /// Semantic icon identifier for the UI layer.
    pub icon: String,
}

/// Auto-detects available interactive shells on the current machine by inspecting
/// `PATH` and standard installation directories without spawning any processes.
#[must_use]
pub fn detect_available_profiles() -> Vec<ShellProfile> {
    let platform = TargetPlatform::current();
    let path_dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|val| env::split_paths(&val).collect())
        .unwrap_or_default();
    let standard_candidates = standard_install_candidates(platform);
    detect_profiles_with_paths(platform, &path_dirs, &standard_candidates)
}

/// Deterministic shell profile detector accepting explicit `PATH` directories
/// and fallback install locations.
///
/// Never spawns external processes; only checks whether candidate executable
/// paths exist as regular files.
#[must_use]
pub fn detect_profiles_with_paths(
    platform: TargetPlatform,
    path_dirs: &[PathBuf],
    fallback_candidates: &[(ShellKind, PathBuf)],
) -> Vec<ShellProfile> {
    let mut found = Vec::new();
    let mut seen_kinds: HashSet<ShellKind> = HashSet::new();

    for &(kind, bin_name) in path_specs(platform) {
        if seen_kinds.contains(&kind) {
            continue;
        }
        if let Some(exe) = find_in_dirs(path_dirs, bin_name) {
            seen_kinds.insert(kind);
            found.push(build_profile(kind, exe));
        } else if let Some(exe) = find_fallback(kind, fallback_candidates) {
            seen_kinds.insert(kind);
            found.push(build_profile(kind, exe));
        }
    }

    // Check any fallback-only kinds (such as GitBash on Windows whose `bash.exe`
    // lives outside default PATH or shouldn't collide with WSL's System32 bash).
    for (kind, path) in fallback_candidates {
        if seen_kinds.contains(kind) {
            continue;
        }
        if path.is_file() {
            seen_kinds.insert(*kind);
            found.push(build_profile(*kind, path.clone()));
        }
    }

    found
}

fn path_specs(platform: TargetPlatform) -> &'static [(ShellKind, &'static str)] {
    match platform {
        TargetPlatform::Windows => &[
            (ShellKind::PowerShell7, "pwsh.exe"),
            (ShellKind::WindowsPowerShell, "powershell.exe"),
            (ShellKind::Cmd, "cmd.exe"),
            (ShellKind::Wsl, "wsl.exe"),
            (ShellKind::Nushell, "nu.exe"),
        ],
        TargetPlatform::MacOs => &[
            (ShellKind::Zsh, "zsh"),
            (ShellKind::Bash, "bash"),
            (ShellKind::Fish, "fish"),
            (ShellKind::PowerShell7, "pwsh"),
            (ShellKind::Nushell, "nu"),
        ],
        TargetPlatform::Linux => &[
            (ShellKind::Bash, "bash"),
            (ShellKind::Zsh, "zsh"),
            (ShellKind::Fish, "fish"),
            (ShellKind::PowerShell7, "pwsh"),
            (ShellKind::Nushell, "nu"),
        ],
    }
}

fn standard_install_candidates(platform: TargetPlatform) -> Vec<(ShellKind, PathBuf)> {
    match platform {
        TargetPlatform::Windows => {
            let mut out = Vec::new();
            let program_files = env::var_os("ProgramFiles")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
            let program_files_x86 = env::var_os("ProgramFiles(x86)")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
            let system_root = env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let local_app_data = env::var_os("LOCALAPPDATA").map(PathBuf::from);

            out.push((
                ShellKind::PowerShell7,
                program_files.join("PowerShell").join("7").join("pwsh.exe"),
            ));
            out.push((
                ShellKind::PowerShell7,
                program_files
                    .join("PowerShell")
                    .join("7-preview")
                    .join("pwsh.exe"),
            ));
            if let Some(ref local) = local_app_data {
                out.push((
                    ShellKind::PowerShell7,
                    local.join("Microsoft").join("WindowsApps").join("pwsh.exe"),
                ));
            }
            out.push((
                ShellKind::WindowsPowerShell,
                system_root
                    .join("System32")
                    .join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe"),
            ));
            out.push((ShellKind::Cmd, system_root.join("System32").join("cmd.exe")));
            out.push((
                ShellKind::GitBash,
                program_files.join("Git").join("bin").join("bash.exe"),
            ));
            out.push((
                ShellKind::GitBash,
                program_files
                    .join("Git")
                    .join("usr")
                    .join("bin")
                    .join("bash.exe"),
            ));
            out.push((
                ShellKind::GitBash,
                program_files_x86.join("Git").join("bin").join("bash.exe"),
            ));
            if let Some(ref local) = local_app_data {
                out.push((
                    ShellKind::GitBash,
                    local
                        .join("Programs")
                        .join("Git")
                        .join("bin")
                        .join("bash.exe"),
                ));
            }
            out.push((ShellKind::Wsl, system_root.join("System32").join("wsl.exe")));
            out.push((
                ShellKind::Nushell,
                program_files.join("nu").join("bin").join("nu.exe"),
            ));
            if let Some(ref local) = local_app_data {
                out.push((
                    ShellKind::Nushell,
                    local.join("Programs").join("nu").join("bin").join("nu.exe"),
                ));
            }
            out
        }
        TargetPlatform::MacOs => vec![
            (ShellKind::Zsh, PathBuf::from("/bin/zsh")),
            (ShellKind::Zsh, PathBuf::from("/opt/homebrew/bin/zsh")),
            (ShellKind::Zsh, PathBuf::from("/usr/local/bin/zsh")),
            (ShellKind::Bash, PathBuf::from("/bin/bash")),
            (ShellKind::Bash, PathBuf::from("/opt/homebrew/bin/bash")),
            (ShellKind::Bash, PathBuf::from("/usr/local/bin/bash")),
            (ShellKind::Fish, PathBuf::from("/opt/homebrew/bin/fish")),
            (ShellKind::Fish, PathBuf::from("/usr/local/bin/fish")),
            (ShellKind::PowerShell7, PathBuf::from("/usr/local/bin/pwsh")),
            (
                ShellKind::PowerShell7,
                PathBuf::from("/opt/homebrew/bin/pwsh"),
            ),
            (ShellKind::Nushell, PathBuf::from("/opt/homebrew/bin/nu")),
            (ShellKind::Nushell, PathBuf::from("/usr/local/bin/nu")),
        ],
        TargetPlatform::Linux => vec![
            (ShellKind::Bash, PathBuf::from("/bin/bash")),
            (ShellKind::Bash, PathBuf::from("/usr/bin/bash")),
            (ShellKind::Zsh, PathBuf::from("/bin/zsh")),
            (ShellKind::Zsh, PathBuf::from("/usr/bin/zsh")),
            (ShellKind::Fish, PathBuf::from("/usr/bin/fish")),
            (ShellKind::Fish, PathBuf::from("/usr/local/bin/fish")),
            (ShellKind::PowerShell7, PathBuf::from("/usr/bin/pwsh")),
            (ShellKind::PowerShell7, PathBuf::from("/usr/local/bin/pwsh")),
            (ShellKind::Nushell, PathBuf::from("/usr/bin/nu")),
            (ShellKind::Nushell, PathBuf::from("/usr/local/bin/nu")),
        ],
    }
}

fn find_in_dirs(dirs: &[PathBuf], binary: &str) -> Option<PathBuf> {
    for dir in dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_fallback(kind: ShellKind, candidates: &[(ShellKind, PathBuf)]) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|(k, p)| *k == kind && Path::is_file(p))
        .map(|(_, p)| p.clone())
}

fn build_profile(kind: ShellKind, executable: PathBuf) -> ShellProfile {
    let base_env = vec![
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
        ("TERM_PROGRAM".to_string(), "EcclesiaEditor".to_string()),
    ];

    match kind {
        ShellKind::PowerShell7 => ShellProfile {
            id: "pwsh".to_string(),
            name: "PowerShell 7".to_string(),
            kind,
            executable,
            args: vec!["-NoLogo".to_string()],
            env: base_env,
            icon: "terminal-powershell".to_string(),
        },
        ShellKind::WindowsPowerShell => ShellProfile {
            id: "windows-powershell".to_string(),
            name: "Windows PowerShell".to_string(),
            kind,
            executable,
            args: vec!["-NoLogo".to_string()],
            env: base_env,
            icon: "terminal-powershell".to_string(),
        },
        ShellKind::Cmd => ShellProfile {
            id: "cmd".to_string(),
            name: "Command Prompt".to_string(),
            kind,
            executable,
            args: Vec::new(),
            env: base_env,
            icon: "terminal-cmd".to_string(),
        },
        ShellKind::GitBash => ShellProfile {
            id: "git-bash".to_string(),
            name: "Git Bash".to_string(),
            kind,
            executable,
            args: vec!["--login".to_string(), "-i".to_string()],
            env: base_env,
            icon: "terminal-bash".to_string(),
        },
        ShellKind::Wsl => ShellProfile {
            id: "wsl".to_string(),
            name: "WSL".to_string(),
            kind,
            executable,
            args: Vec::new(),
            env: base_env,
            icon: "terminal-linux".to_string(),
        },
        ShellKind::Bash => ShellProfile {
            id: "bash".to_string(),
            name: "Bash".to_string(),
            kind,
            executable,
            args: vec!["-i".to_string()],
            env: base_env,
            icon: "terminal-bash".to_string(),
        },
        ShellKind::Zsh => ShellProfile {
            id: "zsh".to_string(),
            name: "Zsh".to_string(),
            kind,
            executable,
            args: vec!["-i".to_string()],
            env: base_env,
            icon: "terminal-zsh".to_string(),
        },
        ShellKind::Fish => ShellProfile {
            id: "fish".to_string(),
            name: "Fish".to_string(),
            kind,
            executable,
            args: vec!["-i".to_string()],
            env: base_env,
            icon: "terminal-fish".to_string(),
        },
        ShellKind::Nushell => ShellProfile {
            id: "nushell".to_string(),
            name: "Nushell".to_string(),
            kind,
            executable,
            args: Vec::new(),
            env: base_env,
            icon: "terminal-nushell".to_string(),
        },
    }
}

/// PowerShell (7 and Windows PowerShell) OSC 133 / OSC 633 shell integration snippet.
const POWERSHELL_OSC133_INIT: &str = r#"# Ecclesia Editor OSC 133 / OSC 633 Shell Integration (PowerShell)
$Global:__EcclesiaOriginalPrompt = $function:prompt
$Global:__EcclesiaHasExecuted = $false

function Global:prompt {
    $lastSuccess = $?
    $exitCode = if ($lastSuccess) { 0 } elseif ($null -ne $LASTEXITCODE) { $LASTEXITCODE } else { 1 }
    $esc = [char]27
    $bel = [char]7
    $out = ""
    if ($Global:__EcclesiaHasExecuted) {
        $out += "${esc}]133;D;${exitCode}${bel}"
    }
    $Global:__EcclesiaHasExecuted = $true
    $cwd = $executionContext.SessionState.Path.CurrentLocation.ProviderPath
    $escapedCwd = $cwd.Replace('\', '\\').Replace(';', '\x3b')
    $out += "${esc}]633;P;Cwd=${escapedCwd}${bel}"
    $out += "${esc}]133;A${bel}"
    $out += (& $Global:__EcclesiaOriginalPrompt)
    $out += "${esc}]133;B${bel}"
    return $out
}

if (Get-Module -Name PSReadLine) {
    Set-PSReadLineKeyHandler -Key Enter -ScriptBlock {
        [Console]::Write("$([char]27)]133;C$([char]7)")
        [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
    }
}
"#;

/// Bash / Git Bash OSC 133 / OSC 7 shell integration snippet.
const BASH_OSC133_INIT: &str = r#"# Ecclesia Editor OSC 133 / OSC 7 Shell Integration (Bash)
__ecclesia_has_executed=0

__ecclesia_precmd() {
    local exit_code=$?
    if [ "$__ecclesia_has_executed" -eq 1 ]; then
        printf '\033]133;D;%d\007' "$exit_code"
    fi
    __ecclesia_has_executed=1
    printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "$PWD"
    printf '\033]133;A\007'
}

__ecclesia_preexec() {
    printf '\033]133;C\007'
}

PS0='\[\033]133;C\007\]'"${PS0:-}"
PS1="${PS1:-\\u@\\h:\\w\\$ }"'\[\033]133;B\007\]'
PROMPT_COMMAND="__ecclesia_precmd${PROMPT_COMMAND:+; $PROMPT_COMMAND}"
"#;

/// Zsh OSC 133 / OSC 7 shell integration snippet.
const ZSH_OSC133_INIT: &str = r#"# Ecclesia Editor OSC 133 / OSC 7 Shell Integration (Zsh)
autoload -Uz add-zsh-hook
__ecclesia_has_executed=0

__ecclesia_precmd() {
    local exit_code=$?
    if (( __ecclesia_has_executed )); then
        print -rn -- $'\e]133;D;'"${exit_code}"$'\a'
    fi
    __ecclesia_has_executed=1
    print -rn -- $'\e]7;file://'"${HOST}${PWD}"$'\a'
    print -rn -- $'\e]133;A\a'
}

__ecclesia_preexec() {
    print -rn -- $'\e]133;C\a'
}

PROMPT="${PROMPT}%{\e]133;B\a%}"
add-zsh-hook precmd __ecclesia_precmd
add-zsh-hook preexec __ecclesia_preexec
"#;

/// Fish OSC 133 / OSC 7 shell integration snippet.
const FISH_OSC133_INIT: &str = r#"# Ecclesia Editor OSC 133 / OSC 7 Shell Integration (Fish)
function __ecclesia_prompt_start --on-event fish_prompt
    printf '\033]7;file://%s%s\007' (hostname) "$PWD"
    printf '\033]133;A\007'
end

function __ecclesia_preexec --on-event fish_preexec
    printf '\033]133;B\007'
    printf '\033]133;C\007'
end

function __ecclesia_postexec --on-event fish_postexec
    printf '\033]133;D;%d\007' $status
end
"#;

/// Returns an OSC 133 / CWD shell integration initialization snippet for
/// PowerShell, Bash (including Git Bash), Zsh, and Fish, or `None` for shells
/// without a built-in init script.
#[must_use]
pub const fn osc133_init_script(kind: ShellKind) -> Option<&'static str> {
    match kind {
        ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => Some(POWERSHELL_OSC133_INIT),
        ShellKind::Bash | ShellKind::GitBash => Some(BASH_OSC133_INIT),
        ShellKind::Zsh => Some(ZSH_OSC133_INIT),
        ShellKind::Fish => Some(FISH_OSC133_INIT),
        ShellKind::Cmd | ShellKind::Wsl | ShellKind::Nushell => None,
    }
}
