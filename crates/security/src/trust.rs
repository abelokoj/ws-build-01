//! Workspace Trust (Restricted Mode) persistence, inheritance, remote-drift detection, and risk auditing.
//!
//! New or untrusted workspaces default to [`TrustDecision::Restricted`] (fail closed) until
//! explicitly trusted by the user or inherited from a trusted parent directory. If a previously
//! trusted repository's Git remote URL fingerprint changes, trust is automatically invalidated
//! and downgraded to [`TrustDecision::Restricted`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Schema version for the persisted workspace trust JSON store.
pub const TRUST_STORE_SCHEMA_VERSION: u32 = 1;

/// Errors returned while loading or saving [`WorkspaceTrustStore`].
#[derive(Debug, Error)]
pub enum TrustError {
    /// Filesystem read or write failure.
    #[error("workspace trust I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization failure.
    #[error("workspace trust JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Persisted trust store declared an unsupported schema version.
    #[error("unsupported workspace trust store schema version {found} (expected {expected})")]
    UnsupportedVersion {
        /// Schema version found in the serialized JSON.
        found: u32,
        /// Expected schema version ([`TRUST_STORE_SCHEMA_VERSION`]).
        expected: u32,
    },
}

/// User trust decision for a workspace directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustDecision {
    /// Full workspace capabilities (tasks, local tool configs, project extensions, LSPs).
    Trusted,
    /// Restricted Mode: blocks automatic task execution, local tool overrides, and project plugins.
    #[default]
    Restricted,
}

/// Persisted trust decision record for a single canonical workspace path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustRecord {
    /// Normalized canonical path key.
    pub canonical_path: String,
    /// Optional BLAKE3 hex digest of the workspace's sorted Git remote URLs at decision time.
    pub remote_hash: Option<String>,
    /// Recorded trust state.
    pub decision: TrustDecision,
    /// Unix timestamp in milliseconds when this record was written.
    pub decided_at_ms: u64,
}

/// Outcome of evaluating a workspace path against [`WorkspaceTrustStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustResolution {
    /// Matched an exact record for the workspace path.
    Explicit(TrustDecision),
    /// Inherited a trust decision from the nearest matching ancestor directory.
    InheritedFromParent {
        /// Normalized path of the matching ancestor directory.
        parent_path: String,
        /// Inherited trust decision.
        decision: TrustDecision,
    },
    /// Exact workspace was previously trusted, but its Git remote fingerprint changed;
    /// downgraded to [`TrustDecision::Restricted`].
    ResetDueToRemoteDrift {
        /// Previously recorded remote fingerprint.
        previous_hash: Option<String>,
        /// Newly observed remote fingerprint.
        current_hash: Option<String>,
    },
    /// No matching record exists; defaults to [`TrustDecision::Restricted`].
    Unknown,
}

impl TrustResolution {
    /// Returns the effective [`TrustDecision`] for this resolution.
    #[must_use]
    pub fn decision(&self) -> TrustDecision {
        match self {
            Self::Explicit(d) | Self::InheritedFromParent { decision: d, .. } => *d,
            Self::ResetDueToRemoteDrift { .. } | Self::Unknown => TrustDecision::Restricted,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TrustStoreFile {
    version: u32,
    records: Vec<TrustRecord>,
}

/// Persistent JSON-backed store of workspace trust decisions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceTrustStore {
    records: BTreeMap<String, TrustRecord>,
}

impl WorkspaceTrustStore {
    /// Creates an empty trust store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Serializes the store as pretty-printed JSON.
    pub fn to_json_pretty(&self) -> Result<String, TrustError> {
        let payload = TrustStoreFile {
            version: TRUST_STORE_SCHEMA_VERSION,
            records: self.records.values().cloned().collect(),
        };
        Ok(serde_json::to_string_pretty(&payload)?)
    }

    /// Deserializes a trust store from JSON text.
    ///
    /// Validates the persisted schema version and normalizes stored path keys lexically without
    /// querying the filesystem (`fs::canonicalize`) so symlinks created after persistence cannot
    /// retarget previously recorded trust decisions on reload.
    pub fn from_json(json: &str) -> Result<Self, TrustError> {
        let parsed: TrustStoreFile = serde_json::from_str(json)?;
        if parsed.version != TRUST_STORE_SCHEMA_VERSION {
            return Err(TrustError::UnsupportedVersion {
                found: parsed.version,
                expected: TRUST_STORE_SCHEMA_VERSION,
            });
        }
        let mut records = BTreeMap::new();
        for mut record in parsed.records {
            let key = normalize_path_key_lexical(Path::new(&record.canonical_path));
            record.canonical_path = key.clone();
            records.insert(key, record);
        }
        Ok(Self { records })
    }

    /// Loads a trust store from `path`.
    pub fn load_from_file(path: &Path) -> Result<Self, TrustError> {
        let raw = fs::read_to_string(path)?;
        Self::from_json(&raw)
    }

    /// Loads a trust store from `path`, returning an empty store if the file does not yet exist.
    pub fn load_or_default(path: &Path) -> Result<Self, TrustError> {
        match fs::read_to_string(path) {
            Ok(raw) => Self::from_json(&raw),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::new()),
            Err(err) => Err(TrustError::Io(err)),
        }
    }

    /// Atomically saves the trust store to `path`, creating missing parent directories if needed
    /// and setting owner-only permissions (`0o600`) on Unix.
    pub fn save_to_file(&self, path: &Path) -> Result<(), TrustError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = self.to_json_pretty()?;
        atomic_write_trust_file(path, json.as_bytes())?;
        Ok(())
    }

    /// Records or updates a trust decision for `path`.
    pub fn set_decision(
        &mut self,
        path: &Path,
        remote_hash: Option<String>,
        decision: TrustDecision,
        decided_at_ms: u64,
    ) -> TrustRecord {
        let canonical_path = normalize_path_key(path);
        let record = TrustRecord {
            canonical_path: canonical_path.clone(),
            remote_hash,
            decision,
            decided_at_ms,
        };
        self.records.insert(canonical_path, record.clone());
        record
    }

    /// Removes any exact trust record stored for `path`.
    pub fn remove(&mut self, path: &Path) -> Option<TrustRecord> {
        let key = normalize_path_key(path);
        self.records.remove(&key)
    }

    /// Evaluates the effective trust state for `path`, checking exact records, remote-hash drift,
    /// and nearest-ancestor parent-folder inheritance.
    #[must_use]
    pub fn evaluate(&self, path: &Path, current_remote_hash: Option<&str>) -> TrustResolution {
        let key = normalize_path_key(path);

        if let Some(record) = self.records.get(&key) {
            if record.decision == TrustDecision::Trusted
                && record.remote_hash.as_deref() != current_remote_hash
            {
                return TrustResolution::ResetDueToRemoteDrift {
                    previous_hash: record.remote_hash.clone(),
                    current_hash: current_remote_hash.map(str::to_owned),
                };
            }
            return TrustResolution::Explicit(record.decision);
        }

        for ancestor in parent_keys(&key) {
            if let Some(record) = self.records.get(&ancestor) {
                match record.decision {
                    TrustDecision::Trusted => {
                        // A parent folder without a remote hash grants broad folder-tree trust.
                        // A parent repository bound to a specific remote hash only inherits when
                        // the child shares that same remote hash.
                        if record.remote_hash.is_none()
                            || record.remote_hash.as_deref() == current_remote_hash
                        {
                            return TrustResolution::InheritedFromParent {
                                parent_path: record.canonical_path.clone(),
                                decision: TrustDecision::Trusted,
                            };
                        }
                        return TrustResolution::ResetDueToRemoteDrift {
                            previous_hash: record.remote_hash.clone(),
                            current_hash: current_remote_hash.map(str::to_owned),
                        };
                    }
                    TrustDecision::Restricted => {
                        return TrustResolution::InheritedFromParent {
                            parent_path: record.canonical_path.clone(),
                            decision: TrustDecision::Restricted,
                        };
                    }
                }
            }
        }

        TrustResolution::Unknown
    }

    /// Convenience predicate returning `true` only when [`Self::evaluate`] resolves to [`TrustDecision::Trusted`].
    #[must_use]
    pub fn is_trusted(&self, path: &Path, current_remote_hash: Option<&str>) -> bool {
        self.evaluate(path, current_remote_hash).decision() == TrustDecision::Trusted
    }

    /// Iterates over all stored [`TrustRecord`] entries in deterministic path order.
    pub fn records(&self) -> impl Iterator<Item = &TrustRecord> {
        self.records.values()
    }

    /// Returns the number of stored trust records.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Returns `true` when no trust records are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Computes a deterministic BLAKE3 fingerprint over a set of Git remote URLs.
///
/// Returns `None` if no non-empty URLs are provided.
#[must_use]
pub fn compute_remote_hash(remote_urls: &[&str]) -> Option<String> {
    let mut normalized: Vec<&str> = remote_urls
        .iter()
        .map(|u| u.trim())
        .filter(|u| !u.is_empty())
        .collect();
    if normalized.is_empty() {
        return None;
    }
    normalized.sort_unstable();
    normalized.dedup();

    let mut hasher = blake3::Hasher::new();
    for url in normalized {
        hasher.update(url.as_bytes());
        hasher.update(b"\n");
    }
    Some(hasher.finalize().to_hex().to_string())
}

/// Categories of workspace files that can execute code or alter tool behavior upon opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskItemKind {
    /// Task runner or build automation definition (for example, `.ecclesia/tasks.json`, `Makefile`).
    TasksConfig,
    /// Git hook scripts or custom `core.hooksPath` overrides.
    GitHooks,
    /// Workspace-local toolchain, compiler, or editor settings that override global binaries.
    LocalToolOverride,
    /// Environment variable files containing secrets or runtime overrides (`.env`, `.env.local`).
    DotEnvFile,
    /// Workspace-bundled extensions or extension recommendation manifests.
    ProjectExtension,
}

/// Relative severity assigned to a [`RiskFinding`] in [`TrustAuditReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskSeverity {
    /// Informational or configuration-level risk.
    Low,
    /// Can alter tool behavior or expose local environment configuration.
    Medium,
    /// Can directly execute arbitrary commands on the host machine.
    High,
}

/// One potentially risky workspace artifact discovered prior to showing the Trust Dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskFinding {
    /// Risk category.
    pub kind: RiskItemKind,
    /// Severity classification.
    pub severity: RiskSeverity,
    /// Workspace-relative POSIX-style path to the discovered file or directory.
    pub relative_path: String,
    /// Short user-facing explanation shown inside the Workspace Trust Dialog.
    pub summary: String,
}

/// Audit summary produced by [`scan_workspace_risks`] before opening a workspace in Trusted Mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustAuditReport {
    /// Workspace root directory that was inspected.
    pub root_dir: PathBuf,
    /// Discovered risk items ordered deterministically.
    pub findings: Vec<RiskFinding>,
    /// BLAKE3 fingerprint of Git remotes detected in `.git/config`, if present.
    pub detected_remote_hash: Option<String>,
}

impl TrustAuditReport {
    /// Returns `true` if any potentially risky artifacts were detected.
    #[must_use]
    pub fn has_risks(&self) -> bool {
        !self.findings.is_empty()
    }

    /// Returns the number of findings matching `kind`.
    #[must_use]
    pub fn count_by_kind(&self, kind: RiskItemKind) -> usize {
        self.findings.iter().filter(|f| f.kind == kind).count()
    }

    /// Returns the highest [`RiskSeverity`] across all findings, or `None` if clean.
    #[must_use]
    pub fn highest_severity(&self) -> Option<RiskSeverity> {
        self.findings.iter().map(|f| f.severity).max()
    }
}

/// Inspects `root_dir` for tasks, Git hooks, local tool overrides, `.env` files, and project
/// extensions without executing any workspace code.
#[must_use]
pub fn scan_workspace_risks(root_dir: &Path) -> TrustAuditReport {
    let mut findings = Vec::new();

    // 1. Task runner and launch definitions.
    let task_candidates = [
        (
            ".ecclesia/tasks.json",
            RiskSeverity::High,
            "Ecclesia workspace tasks",
        ),
        (
            ".vscode/tasks.json",
            RiskSeverity::High,
            "Workspace automated task definitions",
        ),
        (
            ".vscode/launch.json",
            RiskSeverity::High,
            "Workspace debugger launch configuration",
        ),
        ("Makefile", RiskSeverity::Medium, "Makefile build recipes"),
        ("justfile", RiskSeverity::Medium, "Justfile task recipes"),
        (
            "Taskfile.yml",
            RiskSeverity::Medium,
            "Taskfile automation definitions",
        ),
        (
            "Taskfile.yaml",
            RiskSeverity::Medium,
            "Taskfile automation definitions",
        ),
        (
            ".devcontainer/devcontainer.json",
            RiskSeverity::High,
            "DevContainer configuration can execute lifecycle commands",
        ),
        (
            ".devcontainer.json",
            RiskSeverity::High,
            "DevContainer configuration can execute lifecycle commands",
        ),
    ];
    for (rel, severity, summary) in task_candidates {
        if root_dir.join(rel).is_file() {
            findings.push(RiskFinding {
                kind: RiskItemKind::TasksConfig,
                severity,
                relative_path: rel.to_owned(),
                summary: summary.to_owned(),
            });
        }
    }

    // 2. Git hooks and `.git/config` remote fingerprint / `hooksPath` / dangerous directives.
    let mut detected_remote_hash = None;
    let git_config_path = root_dir.join(".git/config");
    if let Ok(config_text) = fs::read_to_string(&git_config_path) {
        let inspection = inspect_git_config(&config_text);
        let url_refs: Vec<&str> = inspection.remote_urls.iter().map(String::as_str).collect();
        detected_remote_hash = compute_remote_hash(&url_refs);
        if inspection.has_hooks_path {
            findings.push(RiskFinding {
                kind: RiskItemKind::GitHooks,
                severity: RiskSeverity::High,
                relative_path: ".git/config".to_owned(),
                summary: "Custom Git core.hooksPath configured in repository".to_owned(),
            });
        }
        for directive in inspection.dangerous_directives {
            findings.push(RiskFinding {
                kind: RiskItemKind::LocalToolOverride,
                severity: RiskSeverity::High,
                relative_path: ".git/config".to_owned(),
                summary: format!(
                    "Dangerous Git config directive `{directive}` can execute arbitrary commands"
                ),
            });
        }
    }

    scan_git_hooks_dir(root_dir, ".git/hooks", true, &mut findings);
    scan_git_hooks_dir(root_dir, ".husky", false, &mut findings);
    scan_git_hooks_dir(root_dir, ".githooks", false, &mut findings);

    // 3. Local toolchain & editor overrides.
    let tool_override_candidates = [
        (
            ".ecclesia/settings.json",
            RiskSeverity::Medium,
            "Workspace-scoped Ecclesia settings override",
        ),
        (
            ".vscode/settings.json",
            RiskSeverity::Medium,
            "Workspace-scoped editor settings override",
        ),
        (
            ".cargo/config.toml",
            RiskSeverity::High,
            "Workspace Cargo toolchain/linker override",
        ),
        (
            ".cargo/config",
            RiskSeverity::High,
            "Workspace Cargo toolchain/linker override",
        ),
        (
            "rust-toolchain.toml",
            RiskSeverity::Medium,
            "Workspace Rust toolchain override",
        ),
        (
            "rust-toolchain",
            RiskSeverity::Medium,
            "Workspace Rust toolchain override",
        ),
        (
            ".npmrc",
            RiskSeverity::High,
            "Workspace npm registry/script override",
        ),
        (
            ".envrc",
            RiskSeverity::High,
            "direnv shell script executed on directory entry",
        ),
    ];
    for (rel, severity, summary) in tool_override_candidates {
        if root_dir.join(rel).is_file() {
            findings.push(RiskFinding {
                kind: RiskItemKind::LocalToolOverride,
                severity,
                relative_path: rel.to_owned(),
                summary: summary.to_owned(),
            });
        }
    }

    // 4. `.env` files at workspace root (excluding `.envrc` and template/example files).
    if let Ok(entries) = fs::read_dir(root_dir) {
        let mut env_files = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if is_risky_dotenv_name(name) && entry.path().is_file() {
                env_files.push(name.to_owned());
            }
        }
        env_files.sort();
        for name in env_files {
            findings.push(RiskFinding {
                kind: RiskItemKind::DotEnvFile,
                severity: RiskSeverity::Medium,
                relative_path: name,
                summary: "Workspace environment variable file may contain secrets or runtime flags"
                    .to_owned(),
            });
        }
    }

    // 5. Project-local extensions and extension manifests.
    for (dir_rel, summary) in [
        (
            ".ecclesia/extensions",
            "Project-bundled Ecclesia WASM/LSP extensions directory",
        ),
        (
            ".ecclesia/plugins",
            "Project-bundled Ecclesia plugins directory",
        ),
    ] {
        let dir_path = root_dir.join(dir_rel);
        if dir_path.is_dir() && dir_has_entries(&dir_path) {
            findings.push(RiskFinding {
                kind: RiskItemKind::ProjectExtension,
                severity: RiskSeverity::High,
                relative_path: dir_rel.to_owned(),
                summary: summary.to_owned(),
            });
        }
    }
    if root_dir.join(".vscode/extensions.json").is_file() {
        findings.push(RiskFinding {
            kind: RiskItemKind::ProjectExtension,
            severity: RiskSeverity::Low,
            relative_path: ".vscode/extensions.json".to_owned(),
            summary: "Workspace extension recommendations manifest".to_owned(),
        });
    }

    TrustAuditReport {
        root_dir: root_dir.to_path_buf(),
        findings,
        detected_remote_hash,
    }
}

fn scan_git_hooks_dir(
    root_dir: &Path,
    rel_dir: &str,
    skip_samples: bool,
    findings: &mut Vec<RiskFinding>,
) {
    let dir = root_dir.join(rel_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if skip_samples && name.ends_with(".sample") {
            continue;
        }
        names.push(name);
    }
    names.sort();
    for name in names {
        findings.push(RiskFinding {
            kind: RiskItemKind::GitHooks,
            severity: RiskSeverity::High,
            relative_path: format!("{rel_dir}/{name}"),
            summary: "Active Git hook script runs automatically during Git operations".to_owned(),
        });
    }
}

struct GitConfigInspection {
    remote_urls: Vec<String>,
    has_hooks_path: bool,
    dangerous_directives: Vec<&'static str>,
}

fn push_unique_directive(list: &mut Vec<&'static str>, directive: &'static str) {
    if !list.contains(&directive) {
        list.push(directive);
    }
}

fn inspect_git_config(text: &str) -> GitConfigInspection {
    let mut in_remote_section = false;
    let mut in_core_section = false;
    let mut in_credential_section = false;
    let mut in_diff_section = false;
    let mut remote_urls = Vec::new();
    let mut has_hooks_path = false;
    let mut dangerous_directives = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let header = line[1..line.len() - 1].trim();
            let lower = header.to_ascii_lowercase();
            in_remote_section = lower.starts_with("remote ");
            in_core_section = lower == "core";
            in_credential_section = lower == "credential" || lower.starts_with("credential ");
            in_diff_section = lower == "diff" || lower.starts_with("diff ");
            if lower == "include" || lower.starts_with("includeif ") {
                push_unique_directive(&mut dangerous_directives, "[include]");
            }
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key_trim = key.trim();
            let val_trim = value.trim();
            if val_trim.is_empty() {
                continue;
            }
            if in_remote_section && key_trim.eq_ignore_ascii_case("url") {
                remote_urls.push(val_trim.to_owned());
            } else if in_core_section {
                if key_trim.eq_ignore_ascii_case("hookspath") {
                    has_hooks_path = true;
                } else if key_trim.eq_ignore_ascii_case("fsmonitor")
                    && !val_trim.eq_ignore_ascii_case("false")
                {
                    push_unique_directive(&mut dangerous_directives, "core.fsmonitor");
                } else if key_trim.eq_ignore_ascii_case("sshcommand")
                    && !val_trim.eq_ignore_ascii_case("false")
                {
                    push_unique_directive(&mut dangerous_directives, "core.sshCommand");
                } else if key_trim.eq_ignore_ascii_case("pager") {
                    push_unique_directive(&mut dangerous_directives, "core.pager");
                } else if key_trim.eq_ignore_ascii_case("editor")
                    && !val_trim.eq_ignore_ascii_case("false")
                {
                    push_unique_directive(&mut dangerous_directives, "core.editor");
                } else if key_trim.eq_ignore_ascii_case("askpass") {
                    push_unique_directive(&mut dangerous_directives, "core.askPass");
                }
            } else if in_credential_section && key_trim.eq_ignore_ascii_case("helper") {
                push_unique_directive(&mut dangerous_directives, "credential.helper");
            } else if in_diff_section && key_trim.eq_ignore_ascii_case("external") {
                push_unique_directive(&mut dangerous_directives, "diff.external");
            }
        }
    }

    GitConfigInspection {
        remote_urls,
        has_hooks_path,
        dangerous_directives,
    }
}

fn is_risky_dotenv_name(name: &str) -> bool {
    if name == ".env" {
        return true;
    }
    if let Some(suffix) = name.strip_prefix(".env.") {
        let lower = suffix.to_ascii_lowercase();
        return !matches!(lower.as_str(), "example" | "sample" | "template" | "dist");
    }
    false
}

fn dir_has_entries(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .and_then(|mut iter| iter.next())
        .is_some()
}

/// Normalizes a filesystem path into a deterministic cross-platform trust store key.
#[must_use]
pub fn normalize_path_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_path_key_lexical(&resolved)
}

fn normalize_path_key_lexical(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let (is_unc, stripped) = if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        (false, rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\").or_else(|| raw.strip_prefix("//")) {
        (true, rest)
    } else {
        (false, raw.as_ref())
    };
    let forward = stripped.replace('\\', "/");

    let mut is_absolute_posix = !is_unc && forward.starts_with('/');
    let mut drive_prefix: Option<String> = None;
    let mut body = forward.as_str();

    if !is_unc {
        let bytes = body.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let drive = (bytes[0] as char).to_ascii_lowercase();
            drive_prefix = Some(format!("{drive}:"));
            body = &body[2..];
            is_absolute_posix = false;
        }
    }

    let mut stack: Vec<&str> = Vec::new();
    for component in Path::new(body).components() {
        match component {
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str()
                    && !s.is_empty()
                {
                    stack.push(s);
                }
            }
            Component::ParentDir => {
                if !stack.is_empty() {
                    stack.pop();
                }
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }

    let mut out = if is_unc {
        format!("//{}", stack.join("/"))
    } else if let Some(drive) = drive_prefix {
        if stack.is_empty() {
            format!("{drive}/")
        } else {
            format!("{drive}/{}", stack.join("/"))
        }
    } else if is_absolute_posix {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    };

    if cfg!(windows) {
        out.make_ascii_lowercase();
    }
    out
}

fn atomic_write_trust_file(path: &Path, data: &[u8]) -> Result<(), TrustError> {
    let mut suffix_bytes = [0u8; 8];
    getrandom::fill(&mut suffix_bytes)
        .map_err(|e| TrustError::Io(std::io::Error::other(e.to_string())))?;
    let mut hex_suffix = String::with_capacity(16);
    for byte in suffix_bytes {
        let _ = write!(hex_suffix, "{byte:02x}");
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("trust");
    let tmp_path = path.with_file_name(format!(".{file_name}.{hex_suffix}.tmp"));

    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }

    let write_result = (|| -> std::io::Result<()> {
        let mut file = opts.open(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(TrustError::Io(err));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(TrustError::Io(err));
    }
    Ok(())
}

fn parent_keys(normalized: &str) -> Vec<String> {
    let mut parents = Vec::new();
    let mut current = normalized.to_owned();

    loop {
        // Root check: `/` or `c:/`
        if current == "/" || (current.len() == 3 && current.ends_with(":/")) {
            break;
        }
        let Some(idx) = current.rfind('/') else {
            break;
        };
        if current.starts_with("//") && idx <= 1 {
            break;
        }
        if idx == 0 {
            current = "/".to_owned();
        } else if idx == 2 && current.as_bytes().get(1) == Some(&b':') {
            current = format!("{}/", &current[..2]);
        } else {
            current.truncate(idx);
        }
        parents.push(current.clone());
    }

    parents
}
