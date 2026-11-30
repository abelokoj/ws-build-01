//! WASM / WASI Component Model capability sandbox and declarative UI tree IR.
//!
//! Extensions run under a strict default-deny capability model: every workspace read,
//! private storage access, environment variable lookup, outbound network request, LSP
//! process spawn, and declarative UI emission must be explicitly declared in the
//! [`ExtensionManifest`] and verified by [`SandboxEnforcer`].

use std::path::{Component, Path, PathBuf};

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum linear memory granted to a sandboxed WASM extension (64 MiB).
pub const DEFAULT_MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;

/// Default instruction fuel budget per extension invocation.
pub const DEFAULT_MAX_FUEL: u64 = 10_000_000;

/// Default epoch interruption timeout in milliseconds per extension call (200 ms).
pub const DEFAULT_EPOCH_TIMEOUT_MS: u64 = 200;

/// Hard host ceiling on WASM linear memory regardless of manifest request (256 MiB).
pub const HARD_MAX_MEMORY_BYTES: usize = 256 * 1024 * 1024;

/// Hard host ceiling on instruction fuel per invocation regardless of manifest request.
pub const HARD_MAX_FUEL: u64 = 100_000_000;

/// Hard host ceiling on epoch interruption timeout in milliseconds (5 s).
pub const HARD_MAX_EPOCH_TIMEOUT_MS: u64 = 5_000;

/// Maximum nesting depth permitted for an extension-emitted [`ExtUiNode`] tree.
pub const MAX_UI_TREE_DEPTH: usize = 32;

/// Maximum total number of nodes permitted in a single [`ExtUiNode`] tree.
pub const MAX_UI_TREE_NODES: usize = 4_096;

/// Sensitive environment variable prefixes that extensions are never allowed to read,
/// even if listed in [`ExtensionCapability::EnvAllowlist`].
const BLOCKED_ENV_PREFIXES: &[&str] = &[
    "AWS_",
    "AZURE_",
    "CARGO_REGISTRY_TOKEN",
    "DOCKER_",
    "GCP_",
    "GITHUB_",
    "GITLAB_",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GPG_",
    "KUBECONFIG",
    "NPM_TOKEN",
    "OPENAI_",
    "ANTHROPIC_",
    "PYPI_TOKEN",
    "SSH_",
    "STRIPE_",
];

/// Sensitive environment variable name fragments blocked unconditionally.
const BLOCKED_ENV_FRAGMENTS: &[&str] = &[
    "ACCESS_KEY",
    "APIKEY",
    "API_KEY",
    "ASKPASS",
    "AUTH_TOKEN",
    "CREDENTIAL",
    "CREDENTIALS",
    "DATABASE_URL",
    "DYLD_INSERT_LIBRARIES",
    "LD_PRELOAD",
    "NETRC",
    "PASSPHRASE",
    "PASSWD",
    "PASSWORD",
    "PRIVATEKEY",
    "PRIVATE_KEY",
    "PROXY",
    "SECRET",
    "_TOKEN",
];

/// Capabilities a WASM extension may request in its [`ExtensionManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ExtensionCapability {
    /// Read-only access confined to a path within the active workspace root.
    FsWorkspaceRead(PathBuf),
    /// Read/write access confined solely to the extension's isolated data directory.
    FsExtensionData,
    /// Outbound network access restricted to explicit hostnames or `*.domain` patterns.
    NetAllowlist(Vec<String>),
    /// Read-only access to explicitly named, non-sensitive environment variables.
    EnvAllowlist(Vec<String>),
    /// Permission to spawn a declared language server process.
    LspSpawn,
    /// Permission to emit declarative [`ExtUiNode`] UI trees for native NSH rendering.
    DeclarativeUi,
}

/// CPU, wall-clock epoch, and memory ceilings for a WASM extension instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceLimits {
    /// Hard upper bound on WASM linear memory in bytes (defaults to 64 MiB).
    pub max_memory_bytes: usize,
    /// Hard upper bound on instruction fuel per host call.
    pub max_fuel: u64,
    /// Epoch-based wall-clock timeout in milliseconds (defaults to 200 ms).
    pub epoch_timeout_ms: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
            max_fuel: DEFAULT_MAX_FUEL,
            epoch_timeout_ms: DEFAULT_EPOCH_TIMEOUT_MS,
        }
    }
}

impl ResourceLimits {
    /// Creates resource limits initialized to the safe defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
            max_fuel: DEFAULT_MAX_FUEL,
            epoch_timeout_ms: DEFAULT_EPOCH_TIMEOUT_MS,
        }
    }

    /// Clamps requested resource limits against hard host ceilings so an untrusted manifest
    /// cannot raise memory, fuel, or timeout bounds arbitrarily.
    #[must_use]
    pub const fn clamped_to_host_ceilings(self) -> Self {
        let max_memory_bytes = if self.max_memory_bytes > HARD_MAX_MEMORY_BYTES {
            HARD_MAX_MEMORY_BYTES
        } else {
            self.max_memory_bytes
        };
        let max_fuel = if self.max_fuel > HARD_MAX_FUEL {
            HARD_MAX_FUEL
        } else {
            self.max_fuel
        };
        let epoch_timeout_ms = if self.epoch_timeout_ms > HARD_MAX_EPOCH_TIMEOUT_MS {
            HARD_MAX_EPOCH_TIMEOUT_MS
        } else {
            self.epoch_timeout_ms
        };
        Self {
            max_memory_bytes,
            max_fuel,
            epoch_timeout_ms,
        }
    }
}

/// Declarative manifest describing a WASM / WASI Component Model extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionManifest {
    /// Unique reverse-DNS or publisher-scoped identifier (e.g., `"org.ecclesia.todo"`).
    pub id: String,
    /// Human-readable display name shown in the extension manager.
    pub name: String,
    /// Semver version string.
    pub version: String,
    /// Target WIT component world (e.g., `"ecclesia:ext/plugin@0.1.0"`).
    pub wit_world: String,
    /// Granted capabilities; empty by default (strict default-deny).
    #[serde(default)]
    pub capabilities: Vec<ExtensionCapability>,
    /// Memory, fuel, and epoch timeout bounds.
    #[serde(default)]
    pub limits: ResourceLimits,
}

impl ExtensionManifest {
    /// Constructs a minimal default-deny manifest with no granted capabilities.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            wit_world: "ecclesia:ext/plugin@0.1.0".to_owned(),
            capabilities: Vec::new(),
            limits: ResourceLimits::default(),
        }
    }

    /// Returns `true` if `capability` is explicitly present in this manifest.
    #[must_use]
    pub fn has_capability(&self, capability: &ExtensionCapability) -> bool {
        self.capabilities.contains(capability)
    }
}

/// Errors returned when a sandboxed extension violates its capability policy or resource limits.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SandboxError {
    /// The extension attempted an operation whose capability was not granted.
    #[error("extension `{extension_id}` lacks required capability `{capability}`")]
    CapabilityDenied {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Name of the missing capability.
        capability: String,
    },
    /// A filesystem path escaped its sandbox root or contained traversal components.
    #[error("extension `{extension_id}` path `{path}` denied: {reason}", path = requested.display())]
    PathTraversalDenied {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Raw path requested by the extension.
        requested: PathBuf,
        /// Human-readable explanation of why the path was rejected.
        reason: String,
    },
    /// Access to an environment variable was denied by allowlist or secret filter.
    #[error("extension `{extension_id}` env access to `{var_name}` denied: {reason}")]
    EnvDenied {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Requested environment variable name.
        var_name: String,
        /// Reason for denial.
        reason: String,
    },
    /// Outbound network request was rejected by [`NetGate`].
    #[error("extension `{extension_id}` network access denied: {source}")]
    NetDenied {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Underlying network gate error.
        #[source]
        source: NetGateError,
    },
    /// A memory, fuel, or epoch timeout limit was exceeded.
    #[error("extension `{extension_id}` exceeded `{resource}` limit ({requested} > {limit})")]
    ResourceLimitExceeded {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Resource name (`"memory_bytes"`, `"fuel"`, or `"epoch_timeout_ms"`).
        resource: String,
        /// Configured ceiling.
        limit: u64,
        /// Requested or observed consumption.
        requested: u64,
    },
    /// An emitted [`ExtUiNode`] tree exceeded safety depth or node-count limits.
    #[error("extension `{extension_id}` emitted invalid UI tree: {reason}")]
    InvalidUiTree {
        /// Identifier of the offending extension.
        extension_id: String,
        /// Validation failure description.
        reason: String,
    },
}

/// Default-deny runtime policy enforcer for a single WASM extension instance.
#[derive(Debug, Clone)]
pub struct SandboxEnforcer {
    manifest: ExtensionManifest,
    workspace_root: PathBuf,
    extension_data_root: PathBuf,
    net_gate: NetGate,
}

impl SandboxEnforcer {
    /// Creates a new enforcer bound to a manifest, filesystem roots, and shared [`NetGate`].
    ///
    /// Manifest [`ResourceLimits`] are clamped against the host's hard ceilings.
    #[must_use]
    pub fn new(
        mut manifest: ExtensionManifest,
        workspace_root: PathBuf,
        extension_data_root: PathBuf,
        net_gate: NetGate,
    ) -> Self {
        manifest.limits = manifest.limits.clamped_to_host_ceilings();
        Self {
            manifest,
            workspace_root,
            extension_data_root,
            net_gate,
        }
    }

    /// Returns the manifest enforced by this sandbox.
    #[must_use]
    pub fn manifest(&self) -> &ExtensionManifest {
        &self.manifest
    }

    /// Returns the configured [`ResourceLimits`].
    #[must_use]
    pub const fn limits(&self) -> ResourceLimits {
        self.manifest.limits
    }

    /// Returns the workspace root boundary.
    #[must_use]
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Returns the extension's private data directory boundary.
    #[must_use]
    pub fn extension_data_root(&self) -> &Path {
        &self.extension_data_root
    }

    /// Authorizes a read-only workspace path against granted [`ExtensionCapability::FsWorkspaceRead`] scopes.
    ///
    /// Rejects `..` parent traversal, null bytes, and any path outside both the workspace
    /// root and the extension's granted workspace sub-paths.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::CapabilityDenied`] if no workspace read capability is granted,
    /// or [`SandboxError::PathTraversalDenied`] if the path escapes containment.
    pub fn check_workspace_read(&self, requested: &Path) -> Result<PathBuf, SandboxError> {
        let scopes: Vec<&Path> = self
            .manifest
            .capabilities
            .iter()
            .filter_map(|cap| match cap {
                ExtensionCapability::FsWorkspaceRead(scope) => Some(scope.as_path()),
                _ => None,
            })
            .collect();

        if scopes.is_empty() {
            return Err(SandboxError::CapabilityDenied {
                extension_id: self.manifest.id.clone(),
                capability: "fs_workspace_read".to_owned(),
            });
        }

        let workspace_norm = normalize_lexical(&self.workspace_root).ok_or_else(|| {
            SandboxError::PathTraversalDenied {
                extension_id: self.manifest.id.clone(),
                requested: requested.to_path_buf(),
                reason: "workspace root contains invalid traversal components".to_owned(),
            }
        })?;

        let resolved = resolve_contained_path(&workspace_norm, requested).ok_or_else(|| {
            SandboxError::PathTraversalDenied {
                extension_id: self.manifest.id.clone(),
                requested: requested.to_path_buf(),
                reason: "path escapes workspace root or contains `..` traversal".to_owned(),
            }
        })?;

        for scope in scopes {
            if let Some(scope_norm) = resolve_contained_path(&workspace_norm, scope)
                && path_is_within(&resolved, &scope_norm)
            {
                return Ok(resolved);
            }
        }

        Err(SandboxError::PathTraversalDenied {
            extension_id: self.manifest.id.clone(),
            requested: requested.to_path_buf(),
            reason: "path is outside all granted fs_workspace_read scopes".to_owned(),
        })
    }

    /// Authorizes a read/write path confined to the extension's private data directory.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::CapabilityDenied`] if [`ExtensionCapability::FsExtensionData`]
    /// is not granted, or [`SandboxError::PathTraversalDenied`] if the path escapes the data root.
    pub fn check_extension_data_path(&self, requested: &Path) -> Result<PathBuf, SandboxError> {
        if !self
            .manifest
            .has_capability(&ExtensionCapability::FsExtensionData)
        {
            return Err(SandboxError::CapabilityDenied {
                extension_id: self.manifest.id.clone(),
                capability: "fs_extension_data".to_owned(),
            });
        }

        let data_norm = normalize_lexical(&self.extension_data_root).ok_or_else(|| {
            SandboxError::PathTraversalDenied {
                extension_id: self.manifest.id.clone(),
                requested: requested.to_path_buf(),
                reason: "extension data root contains invalid traversal components".to_owned(),
            }
        })?;

        resolve_contained_path(&data_norm, requested).ok_or_else(|| {
            SandboxError::PathTraversalDenied {
                extension_id: self.manifest.id.clone(),
                requested: requested.to_path_buf(),
                reason: "path escapes extension data directory or contains `..` traversal"
                    .to_owned(),
            }
        })
    }

    /// Authorizes reading an environment variable.
    ///
    /// Sensitive credential variables (`AWS_*`, `GITHUB_TOKEN`, `*_SECRET`, etc.) are always
    /// rejected regardless of manifest allowlists.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::EnvDenied`] if the variable is sensitive or not explicitly allowlisted.
    pub fn check_env_var(&self, var_name: &str) -> Result<(), SandboxError> {
        if var_name.is_empty() || var_name.contains(['\0', '=']) {
            return Err(SandboxError::EnvDenied {
                extension_id: self.manifest.id.clone(),
                var_name: var_name.to_owned(),
                reason: "environment variable name is empty or contains forbidden characters"
                    .to_owned(),
            });
        }

        if is_sensitive_env_var(var_name) {
            return Err(SandboxError::EnvDenied {
                extension_id: self.manifest.id.clone(),
                var_name: var_name.to_owned(),
                reason: "sensitive credential variable is unconditionally blocked".to_owned(),
            });
        }

        let allowed = self.manifest.capabilities.iter().any(|cap| match cap {
            ExtensionCapability::EnvAllowlist(vars) => vars.iter().any(|v| v == var_name),
            _ => false,
        });

        if !allowed {
            return Err(SandboxError::EnvDenied {
                extension_id: self.manifest.id.clone(),
                var_name: var_name.to_owned(),
                reason: "variable is not in extension env_allowlist".to_owned(),
            });
        }

        Ok(())
    }

    /// Authorizes an outbound network URL through [`NetGate`] using the extension's host allowlist.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::CapabilityDenied`] if no non-empty [`ExtensionCapability::NetAllowlist`]
    /// is granted, or [`SandboxError::NetDenied`] if [`NetGate`] rejects the target (for example,
    /// due to Offline Mode or host mismatch).
    pub fn check_network_url(&self, raw_url: &str) -> Result<String, SandboxError> {
        let allowlist: Vec<&str> = self
            .manifest
            .capabilities
            .iter()
            .filter_map(|cap| match cap {
                ExtensionCapability::NetAllowlist(hosts) => Some(hosts.as_slice()),
                _ => None,
            })
            .flatten()
            .map(String::as_str)
            .collect();

        if allowlist.is_empty() {
            return Err(SandboxError::CapabilityDenied {
                extension_id: self.manifest.id.clone(),
                capability: "net_allowlist".to_owned(),
            });
        }

        let purpose = format!("wasm:{}", self.manifest.id);
        let url = self
            .net_gate
            .check_url(raw_url, &purpose, Some(&allowlist))
            .map_err(|source| SandboxError::NetDenied {
                extension_id: self.manifest.id.clone(),
                source,
            })?;

        Ok(url.into())
    }

    /// Authorizes spawning a language server process.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::CapabilityDenied`] when [`ExtensionCapability::LspSpawn`] is absent.
    pub fn check_lsp_spawn(&self) -> Result<(), SandboxError> {
        if !self.manifest.has_capability(&ExtensionCapability::LspSpawn) {
            return Err(SandboxError::CapabilityDenied {
                extension_id: self.manifest.id.clone(),
                capability: "lsp_spawn".to_owned(),
            });
        }
        Ok(())
    }

    /// Authorizes and validates a declarative UI tree before forwarding it to NSH rendering.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::CapabilityDenied`] if [`ExtensionCapability::DeclarativeUi`] is
    /// absent, or [`SandboxError::InvalidUiTree`] if the tree exceeds [`MAX_UI_TREE_DEPTH`] or
    /// [`MAX_UI_TREE_NODES`].
    pub fn check_declarative_ui(&self, root: &ExtUiNode) -> Result<(), SandboxError> {
        if !self
            .manifest
            .has_capability(&ExtensionCapability::DeclarativeUi)
        {
            return Err(SandboxError::CapabilityDenied {
                extension_id: self.manifest.id.clone(),
                capability: "declarative_ui".to_owned(),
            });
        }

        validate_ui_tree_bounds(root, MAX_UI_TREE_DEPTH, MAX_UI_TREE_NODES).map_err(|reason| {
            SandboxError::InvalidUiTree {
                extension_id: self.manifest.id.clone(),
                reason,
            }
        })
    }

    /// Verifies that a linear memory allocation stays within [`ResourceLimits::max_memory_bytes`].
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::ResourceLimitExceeded`] if `requested_bytes` exceeds the ceiling.
    pub fn check_memory_allocation(&self, requested_bytes: usize) -> Result<(), SandboxError> {
        if requested_bytes > self.manifest.limits.max_memory_bytes {
            return Err(SandboxError::ResourceLimitExceeded {
                extension_id: self.manifest.id.clone(),
                resource: "memory_bytes".to_owned(),
                limit: u64::try_from(self.manifest.limits.max_memory_bytes).unwrap_or(u64::MAX),
                requested: u64::try_from(requested_bytes).unwrap_or(u64::MAX),
            });
        }
        Ok(())
    }

    /// Verifies that consumed fuel stays within [`ResourceLimits::max_fuel`].
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::ResourceLimitExceeded`] if `consumed_fuel` exceeds the ceiling.
    pub fn check_fuel_consumption(&self, consumed_fuel: u64) -> Result<(), SandboxError> {
        if consumed_fuel > self.manifest.limits.max_fuel {
            return Err(SandboxError::ResourceLimitExceeded {
                extension_id: self.manifest.id.clone(),
                resource: "fuel".to_owned(),
                limit: self.manifest.limits.max_fuel,
                requested: consumed_fuel,
            });
        }
        Ok(())
    }

    /// Verifies that elapsed execution time stays within [`ResourceLimits::epoch_timeout_ms`].
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::ResourceLimitExceeded`] if `elapsed_ms` exceeds the epoch timeout.
    pub fn check_epoch_elapsed(&self, elapsed_ms: u64) -> Result<(), SandboxError> {
        if elapsed_ms > self.manifest.limits.epoch_timeout_ms {
            return Err(SandboxError::ResourceLimitExceeded {
                extension_id: self.manifest.id.clone(),
                resource: "epoch_timeout_ms".to_owned(),
                limit: self.manifest.limits.epoch_timeout_ms,
                requested: elapsed_ms,
            });
        }
        Ok(())
    }
}

/// Returns `true` if `var_name` matches a sensitive credential or secret naming pattern.
#[must_use]
pub fn is_sensitive_env_var(var_name: &str) -> bool {
    let upper = var_name.to_ascii_uppercase();
    BLOCKED_ENV_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
        || BLOCKED_ENV_FRAGMENTS
            .iter()
            .any(|fragment| upper.contains(fragment))
}

fn contains_forbidden_path_syntax(path: &Path) -> bool {
    if path.to_string_lossy().contains('\0') {
        return true;
    }
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    if contains_forbidden_path_syntax(path) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => return None,
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

fn is_absolute_root(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    if path.is_absolute() {
        return true;
    }
    let raw = path.to_string_lossy();
    let bytes = raw.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn resolve_contained_path(root_norm: &Path, requested: &Path) -> Option<PathBuf> {
    if !is_absolute_root(root_norm)
        || contains_forbidden_path_syntax(root_norm)
        || contains_forbidden_path_syntax(requested)
    {
        return None;
    }

    let candidate = if requested.is_absolute() {
        normalize_lexical(requested)?
    } else {
        // Also guard against Windows-style drive-relative paths such as `C:foo` or `\foo`.
        if requested
            .components()
            .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        {
            return None;
        }
        let mut combined = root_norm.to_path_buf();
        for comp in requested.components() {
            if let Component::Normal(part) = comp {
                combined.push(part);
            }
        }
        combined
    };

    if path_is_within(&candidate, root_norm) {
        Some(candidate)
    } else {
        None
    }
}

fn path_is_within(candidate: &Path, root: &Path) -> bool {
    let mut root_iter = root.components().peekable();
    if root_iter.peek().is_none() {
        return false;
    }
    let mut cand_iter = candidate.components();
    for root_comp in root_iter {
        let Some(cand_comp) = cand_iter.next() else {
            return false;
        };
        if !components_equal(cand_comp, root_comp) {
            return false;
        }
    }
    true
}

fn components_equal(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

/// Flex-style layout axis for [`ExtUiNode::Container`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutDirection {
    /// Stack children top-to-bottom.
    #[default]
    Vertical,
    /// Arrange children left-to-right.
    Horizontal,
}

/// Semantic visual tone for badges and buttons in declarative extension UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTone {
    /// Default neutral chrome styling.
    #[default]
    Neutral,
    /// Primary theme accent styling.
    Accent,
    /// Positive / passing state.
    Success,
    /// Caution / warning state.
    Warning,
    /// Destructive / error state.
    Destructive,
    /// Informational accent.
    Info,
}

/// Typography variant for [`ExtUiNode::Text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    /// Standard body copy.
    #[default]
    Body,
    /// Section heading.
    Heading,
    /// Compact secondary caption.
    Caption,
    /// Monospace inline code text.
    Code,
    /// Subdued metadata text.
    Muted,
}

/// Editability state for [`ExtUiNode::Input`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputState {
    /// User can type and trigger input events.
    #[default]
    Editable,
    /// Value is selectable but immutable.
    ReadOnly,
    /// Control is non-interactive.
    Disabled,
}

/// Expansion state for a [`UiTreeItem`] node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeExpansion {
    /// Children are hidden until expanded.
    #[default]
    Collapsed,
    /// Children are visible.
    Expanded,
}

/// One row item inside [`ExtUiNode::List`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiListItem {
    /// Stable item identifier within the list.
    pub id: String,
    /// Primary display label.
    pub label: String,
    /// Optional secondary description or badge text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<String>,
    /// Optional action callback ID dispatched to the extension on activation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
}

/// One hierarchical item inside [`ExtUiNode::Tree`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiTreeItem {
    /// Stable node identifier within the tree.
    pub id: String,
    /// Primary display label.
    pub label: String,
    /// Optional secondary detail text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Whether child nodes start collapsed or expanded.
    #[serde(default)]
    pub expansion: TreeExpansion,
    /// Nested child items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<UiTreeItem>,
}

/// Serializable declarative UI tree IR passed across WIT boundaries for safe native NSH rendering.
///
/// Extensions never receive raw OS handles, GPU buffers, or UI pointers; they emit pure
/// [`ExtUiNode`] descriptions and handle high-level action IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExtUiNode {
    /// Layout container holding nested child nodes.
    Container {
        /// Optional stable container identifier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Stack direction of children.
        #[serde(default)]
        direction: LayoutDirection,
        /// Spacing between children in logical points.
        #[serde(default)]
        gap_px: u16,
        /// Child nodes in visual order.
        #[serde(default)]
        children: Vec<ExtUiNode>,
    },
    /// Styled static text label.
    Text {
        /// Plain text content.
        content: String,
        /// Visual typography style.
        #[serde(default)]
        style: TextStyle,
    },
    /// Compact status or category pill badge.
    Badge {
        /// Short badge label.
        label: String,
        /// Semantic badge tone.
        #[serde(default)]
        tone: UiTone,
    },
    /// Interactive button emitting `action_id` when activated.
    Button {
        /// Stable control identifier.
        id: String,
        /// Visible button caption.
        label: String,
        /// Action identifier dispatched back to the extension.
        action_id: String,
        /// Semantic button tone.
        #[serde(default)]
        tone: UiTone,
    },
    /// Single-line text input emitting `action_id` on edit or submit.
    Input {
        /// Stable control identifier.
        id: String,
        /// Placeholder hint shown when `value` is empty.
        #[serde(default)]
        placeholder: String,
        /// Current input value.
        #[serde(default)]
        value: String,
        /// Action identifier dispatched back to the extension.
        action_id: String,
        /// Input interactivity state.
        #[serde(default)]
        state: InputState,
    },
    /// Scrollable flat list of selectable rows.
    List {
        /// Stable list identifier.
        id: String,
        /// Ordered rows in the list.
        #[serde(default)]
        items: Vec<UiListItem>,
    },
    /// Hierarchical outline or explorer tree.
    Tree {
        /// Stable tree identifier.
        id: String,
        /// Top-level tree items.
        #[serde(default)]
        roots: Vec<UiTreeItem>,
    },
    /// Sanitized Markdown document block rendered natively.
    Markdown {
        /// CommonMark / GFM source content.
        content: String,
    },
}

enum UiTraversalItem<'a> {
    Node(&'a ExtUiNode),
    Tree(&'a UiTreeItem),
}

fn validate_ui_tree_bounds(
    root: &ExtUiNode,
    max_depth_limit: usize,
    max_nodes_limit: usize,
) -> Result<(), String> {
    let mut stack: Vec<(UiTraversalItem<'_>, usize)> = vec![(UiTraversalItem::Node(root), 1)];
    let mut total_nodes: usize = 0;

    while let Some((item, depth)) = stack.pop() {
        if depth > max_depth_limit {
            return Err(format!(
                "UI tree depth {depth} exceeds maximum {max_depth_limit}"
            ));
        }

        total_nodes = total_nodes.saturating_add(1);
        if total_nodes > max_nodes_limit {
            return Err(format!(
                "UI tree node count {total_nodes} exceeds maximum {max_nodes_limit}"
            ));
        }

        match item {
            UiTraversalItem::Node(ExtUiNode::Container { children, .. }) => {
                let next_depth = depth.saturating_add(1);
                for child in children {
                    stack.push((UiTraversalItem::Node(child), next_depth));
                }
            }
            UiTraversalItem::Node(ExtUiNode::List { items, .. }) => {
                total_nodes = total_nodes.saturating_add(items.len());
                if total_nodes > max_nodes_limit {
                    return Err(format!(
                        "UI tree node count {total_nodes} exceeds maximum {max_nodes_limit}"
                    ));
                }
            }
            UiTraversalItem::Node(ExtUiNode::Tree { roots, .. }) => {
                let next_depth = depth.saturating_add(1);
                for root_item in roots {
                    stack.push((UiTraversalItem::Tree(root_item), next_depth));
                }
            }
            UiTraversalItem::Node(
                ExtUiNode::Text { .. }
                | ExtUiNode::Badge { .. }
                | ExtUiNode::Button { .. }
                | ExtUiNode::Input { .. }
                | ExtUiNode::Markdown { .. },
            ) => {}
            UiTraversalItem::Tree(tree_item) => {
                let next_depth = depth.saturating_add(1);
                for child in &tree_item.children {
                    stack.push((UiTraversalItem::Tree(child), next_depth));
                }
            }
        }
    }

    Ok(())
}

impl ExtUiNode {
    /// Counts the total number of UI nodes and tree/list entries in this subtree iteratively.
    #[must_use]
    pub fn node_count(&self) -> usize {
        let mut stack = vec![UiTraversalItem::Node(self)];
        let mut count: usize = 0;

        while let Some(item) = stack.pop() {
            count = count.saturating_add(1);
            match item {
                UiTraversalItem::Node(Self::Container { children, .. }) => {
                    for child in children {
                        stack.push(UiTraversalItem::Node(child));
                    }
                }
                UiTraversalItem::Node(Self::List { items, .. }) => {
                    count = count.saturating_add(items.len());
                }
                UiTraversalItem::Node(Self::Tree { roots, .. }) => {
                    for root_item in roots {
                        stack.push(UiTraversalItem::Tree(root_item));
                    }
                }
                UiTraversalItem::Node(
                    Self::Text { .. }
                    | Self::Badge { .. }
                    | Self::Button { .. }
                    | Self::Input { .. }
                    | Self::Markdown { .. },
                ) => {}
                UiTraversalItem::Tree(tree_item) => {
                    for child in &tree_item.children {
                        stack.push(UiTraversalItem::Tree(child));
                    }
                }
            }
        }

        count
    }

    /// Computes the maximum nesting depth of this UI subtree iteratively (a leaf node has depth 1).
    #[must_use]
    pub fn max_depth(&self) -> usize {
        let mut stack = vec![(UiTraversalItem::Node(self), 1usize)];
        let mut max_seen: usize = 0;

        while let Some((item, depth)) = stack.pop() {
            if depth > max_seen {
                max_seen = depth;
            }
            let next_depth = depth.saturating_add(1);
            match item {
                UiTraversalItem::Node(Self::Container { children, .. }) => {
                    for child in children {
                        stack.push((UiTraversalItem::Node(child), next_depth));
                    }
                }
                UiTraversalItem::Node(Self::Tree { roots, .. }) => {
                    for root_item in roots {
                        stack.push((UiTraversalItem::Tree(root_item), next_depth));
                    }
                }
                UiTraversalItem::Node(
                    Self::Text { .. }
                    | Self::Badge { .. }
                    | Self::Button { .. }
                    | Self::Input { .. }
                    | Self::List { .. }
                    | Self::Markdown { .. },
                ) => {}
                UiTraversalItem::Tree(tree_item) => {
                    for child in &tree_item.children {
                        stack.push((UiTraversalItem::Tree(child), next_depth));
                    }
                }
            }
        }

        max_seen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::NetworkMode;

    fn test_workspace() -> PathBuf {
        PathBuf::from("C:/workspace/project")
    }

    fn test_ext_data() -> PathBuf {
        PathBuf::from("C:/appdata/ecclesia/ext-data/demo")
    }

    #[test]
    fn default_deny_blocks_all_capabilities() {
        let manifest = ExtensionManifest::new("org.test.minimal", "Minimal", "0.1.0");
        let enforcer = SandboxEnforcer::new(
            manifest,
            test_workspace(),
            test_ext_data(),
            NetGate::new(NetworkMode::Online),
        );

        assert!(matches!(
            enforcer.check_workspace_read(Path::new("src/main.rs")),
            Err(SandboxError::CapabilityDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_extension_data_path(Path::new("cache.json")),
            Err(SandboxError::CapabilityDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_env_var("RUST_LOG"),
            Err(SandboxError::EnvDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_network_url("https://api.github.com"),
            Err(SandboxError::CapabilityDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_lsp_spawn(),
            Err(SandboxError::CapabilityDenied { .. })
        ));
        let ui = ExtUiNode::Text {
            content: "hello".to_owned(),
            style: TextStyle::Body,
        };
        assert!(matches!(
            enforcer.check_declarative_ui(&ui),
            Err(SandboxError::CapabilityDenied { .. })
        ));
    }

    #[test]
    fn workspace_path_containment_blocks_traversal() {
        let mut manifest = ExtensionManifest::new("org.test.fs", "FS", "0.1.0");
        manifest
            .capabilities
            .push(ExtensionCapability::FsWorkspaceRead(PathBuf::from("src")));
        let enforcer = SandboxEnforcer::new(
            manifest,
            test_workspace(),
            test_ext_data(),
            NetGate::default(),
        );

        let ok = enforcer.check_workspace_read(Path::new("src/lib.rs"));
        assert!(ok.is_ok(), "src/lib.rs should be inside granted src scope");

        assert!(matches!(
            enforcer.check_workspace_read(Path::new("src/../Cargo.toml")),
            Err(SandboxError::PathTraversalDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_workspace_read(Path::new("../../etc/passwd")),
            Err(SandboxError::PathTraversalDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_workspace_read(Path::new("Cargo.toml")),
            Err(SandboxError::PathTraversalDenied { .. })
        ));
    }

    #[test]
    fn env_allowlist_blocks_sensitive_credentials_even_if_requested() {
        let mut manifest = ExtensionManifest::new("org.test.env", "Env", "0.1.0");
        manifest
            .capabilities
            .push(ExtensionCapability::EnvAllowlist(vec![
                "RUST_LOG".to_owned(),
                "AWS_SECRET_ACCESS_KEY".to_owned(),
                "GITHUB_TOKEN".to_owned(),
            ]));
        let enforcer = SandboxEnforcer::new(
            manifest,
            test_workspace(),
            test_ext_data(),
            NetGate::default(),
        );

        assert!(enforcer.check_env_var("RUST_LOG").is_ok());
        assert!(matches!(
            enforcer.check_env_var("AWS_SECRET_ACCESS_KEY"),
            Err(SandboxError::EnvDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_env_var("GITHUB_TOKEN"),
            Err(SandboxError::EnvDenied { .. })
        ));
        assert!(matches!(
            enforcer.check_env_var("HOME"),
            Err(SandboxError::EnvDenied { .. })
        ));
    }

    #[test]
    fn network_allowlist_routes_through_net_gate() {
        let mut manifest = ExtensionManifest::new("org.test.net", "Net", "0.1.0");
        manifest
            .capabilities
            .push(ExtensionCapability::NetAllowlist(vec![
                "api.example.com".to_owned(),
            ]));

        let gate = NetGate::new(NetworkMode::Online);
        let enforcer = SandboxEnforcer::new(
            manifest.clone(),
            test_workspace(),
            test_ext_data(),
            gate.clone(),
        );

        assert!(
            enforcer
                .check_network_url("https://api.example.com/v1/status")
                .is_ok()
        );
        assert!(matches!(
            enforcer.check_network_url("https://evil.example.org/steal"),
            Err(SandboxError::NetDenied {
                source: NetGateError::BlockedByAllowlist { .. },
                ..
            })
        ));

        gate.set_mode(NetworkMode::Offline);
        assert!(matches!(
            enforcer.check_network_url("https://api.example.com/v1/status"),
            Err(SandboxError::NetDenied {
                source: NetGateError::BlockedOffline { .. },
                ..
            })
        ));
    }

    #[test]
    fn resource_limits_and_declarative_ui_serialize_roundtrip() {
        let mut manifest = ExtensionManifest::new("org.test.ui", "UI", "1.0.0");
        manifest
            .capabilities
            .push(ExtensionCapability::DeclarativeUi);
        let enforcer = SandboxEnforcer::new(
            manifest,
            test_workspace(),
            test_ext_data(),
            NetGate::default(),
        );

        assert_eq!(enforcer.limits().max_memory_bytes, 64 * 1024 * 1024);
        assert_eq!(enforcer.limits().epoch_timeout_ms, 200);
        assert!(enforcer.check_memory_allocation(64 * 1024 * 1024).is_ok());
        assert!(
            enforcer
                .check_memory_allocation(64 * 1024 * 1024 + 1)
                .is_err()
        );
        assert!(enforcer.check_epoch_elapsed(200).is_ok());
        assert!(enforcer.check_epoch_elapsed(201).is_err());

        let tree = ExtUiNode::Container {
            id: Some("panel".to_owned()),
            direction: LayoutDirection::Vertical,
            gap_px: 8,
            children: vec![
                ExtUiNode::Badge {
                    label: "WASM".to_owned(),
                    tone: UiTone::Accent,
                },
                ExtUiNode::Button {
                    id: "run".to_owned(),
                    label: "Run".to_owned(),
                    action_id: "cmd.run".to_owned(),
                    tone: UiTone::Success,
                },
                ExtUiNode::Markdown {
                    content: "# Ready".to_owned(),
                },
            ],
        };

        assert!(enforcer.check_declarative_ui(&tree).is_ok());
        let json = serde_json::to_string(&tree).unwrap();
        let decoded: ExtUiNode = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, tree);
    }

    #[test]
    fn sandbox_hardening_clamps_limits_rejects_relative_roots_env_and_deep_ui() {
        // 1. Resource limits clamped against hard host ceilings.
        let mut manifest = ExtensionManifest::new("org.test.hard", "Hard", "0.1.0");
        manifest.limits = ResourceLimits {
            max_memory_bytes: usize::MAX,
            max_fuel: u64::MAX,
            epoch_timeout_ms: u64::MAX,
        };
        manifest.capabilities = vec![
            ExtensionCapability::FsWorkspaceRead(PathBuf::from("src")),
            ExtensionCapability::FsExtensionData,
            ExtensionCapability::EnvAllowlist(vec![
                "HTTP_PROXY".to_owned(),
                "LD_PRELOAD".to_owned(),
                "MY_PASSPHRASE".to_owned(),
                "SAFE=INJECT".to_owned(),
            ]),
            ExtensionCapability::DeclarativeUi,
        ];

        let relative_enforcer = SandboxEnforcer::new(
            manifest.clone(),
            PathBuf::from("relative/workspace"),
            PathBuf::new(),
            NetGate::default(),
        );
        assert_eq!(
            relative_enforcer.limits().max_memory_bytes,
            HARD_MAX_MEMORY_BYTES
        );
        assert_eq!(relative_enforcer.limits().max_fuel, HARD_MAX_FUEL);
        assert_eq!(
            relative_enforcer.limits().epoch_timeout_ms,
            HARD_MAX_EPOCH_TIMEOUT_MS
        );
        assert!(matches!(
            relative_enforcer.check_workspace_read(Path::new("src/lib.rs")),
            Err(SandboxError::PathTraversalDenied { .. })
        ));
        assert!(matches!(
            relative_enforcer.check_extension_data_path(Path::new("cache.json")),
            Err(SandboxError::PathTraversalDenied { .. })
        ));

        // 2. Expanded sensitive env blocklist + `=` / `\0` rejection.
        for var in [
            "HTTP_PROXY",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "MY_PASSPHRASE",
            "GIT_ASKPASS",
            "NETRC",
            "MY_APIKEY",
            "MY_PRIVATEKEY",
            "MY_CREDENTIAL",
            "SAFE=INJECT",
            "SAFE\0INJECT",
        ] {
            assert!(
                matches!(
                    relative_enforcer.check_env_var(var),
                    Err(SandboxError::EnvDenied { .. })
                ),
                "expected EnvDenied for {var:?}"
            );
        }

        // 3. Deep UI tree rejected iteratively without stack overflow.
        let mut deep = ExtUiNode::Text {
            content: "leaf".to_owned(),
            style: TextStyle::Body,
        };
        for _ in 0..(MAX_UI_TREE_DEPTH + 10) {
            deep = ExtUiNode::Container {
                id: None,
                direction: LayoutDirection::Vertical,
                gap_px: 0,
                children: vec![deep],
            };
        }
        assert!(matches!(
            relative_enforcer.check_declarative_ui(&deep),
            Err(SandboxError::InvalidUiTree { .. })
        ));
    }
}
