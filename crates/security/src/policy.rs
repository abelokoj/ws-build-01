//! Enterprise & privacy policy enforcement for Air-Gapped deployments and managed workstations.

use std::fs;
use std::path::{Path, PathBuf};

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned while loading or enforcing [`EnterprisePolicy`].
#[derive(Debug, Error)]
pub enum PolicyError {
    /// Failed to read a policy file from disk.
    #[error("enterprise policy I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Failed to parse a policy JSON document.
    #[error("enterprise policy JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Network request violated [`EnterprisePolicy`] or [`NetGate`] constraints.
    #[error(transparent)]
    Gate(#[from] NetGateError),
}

/// Organization-wide security and privacy policy enforced across Ecclesia Editor subsystems.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EnterprisePolicy {
    /// Forces Air-Gapped Offline Mode on [`NetGate`], hard-blocking all non-loopback traffic.
    pub force_offline: bool,
    /// Disables loading and running third-party WASM or LSP extensions.
    pub disable_extensions: bool,
    /// Completely disables the optional BYOK AI slot.
    pub disable_ai_slot: bool,
    /// Permitted Git forge host rules (exact hosts or `*.domain` wildcards).
    /// When empty and unrestricted, no extra forge allowlist restriction is applied beyond `force_offline`.
    pub allowed_forge_hosts: Vec<String>,
    /// Custom enterprise CA certificate paths (PEM/CRT) registered onto [`NetGate`].
    pub custom_ca_paths: Vec<PathBuf>,
    /// Tracks whether a forge host allowlist restriction is active even when
    /// `allowed_forge_hosts` becomes empty (for example after intersecting two disjoint policies).
    #[serde(skip)]
    allowlist_restricted: bool,
}

impl EnterprisePolicy {
    /// Returns a strict Air-Gapped preset: offline forced, extensions disabled, and AI slot disabled.
    #[must_use]
    pub fn air_gapped() -> Self {
        Self {
            force_offline: true,
            disable_extensions: true,
            disable_ai_slot: true,
            allowed_forge_hosts: Vec::new(),
            custom_ca_paths: Vec::new(),
            allowlist_restricted: false,
        }
    }

    /// Parses an [`EnterprisePolicy`] from a JSON string.
    pub fn from_json(raw: &str) -> Result<Self, PolicyError> {
        Ok(serde_json::from_str(raw)?)
    }

    /// Reads and parses an [`EnterprisePolicy`] from a JSON file on disk.
    pub fn load_from_file(path: &Path) -> Result<Self, PolicyError> {
        let raw = fs::read_to_string(path)?;
        Self::from_json(&raw)
    }

    /// Returns `true` when extension loading is permitted under this policy.
    #[must_use]
    pub fn is_extension_loading_permitted(&self) -> bool {
        !self.disable_extensions
    }

    /// Returns `true` when the optional BYOK AI slot is permitted under this policy.
    #[must_use]
    pub fn is_ai_slot_permitted(&self) -> bool {
        !self.disable_ai_slot
    }

    /// Validates a Git forge endpoint URL against both `gate` and `allowed_forge_hosts`.
    pub fn validate_forge_url(&self, raw_url: &str, gate: &NetGate) -> Result<(), PolicyError> {
        let host_refs: Vec<&str> = self
            .allowed_forge_hosts
            .iter()
            .map(String::as_str)
            .collect();
        let allowlist = if self.allowlist_restricted || !host_refs.is_empty() {
            Some(host_refs.as_slice())
        } else {
            None
        };
        let _ = gate.check_url(raw_url, "policy:forge", allowlist)?;
        Ok(())
    }

    /// Merges two policies monotonically so stricter restrictions always win (for example,
    /// combining a machine-level IT policy with a user-level policy).
    ///
    /// When both policies restrict `allowed_forge_hosts` and their intersection is empty,
    /// the merged policy fails closed and blocks all forge hosts.
    #[must_use]
    pub fn merge_enforcing(&self, other: &Self) -> Self {
        let mut custom_ca_paths = self.custom_ca_paths.clone();
        for ca in &other.custom_ca_paths {
            if !custom_ca_paths.contains(ca) {
                custom_ca_paths.push(ca.clone());
            }
        }

        let self_restricted = self.allowlist_restricted || !self.allowed_forge_hosts.is_empty();
        let other_restricted = other.allowlist_restricted || !other.allowed_forge_hosts.is_empty();

        let (allowed_forge_hosts, allowlist_restricted) = match (self_restricted, other_restricted)
        {
            (false, false) => (Vec::new(), false),
            (true, false) => (self.allowed_forge_hosts.clone(), true),
            (false, true) => (other.allowed_forge_hosts.clone(), true),
            (true, true) => {
                let intersection = self
                    .allowed_forge_hosts
                    .iter()
                    .filter(|host| {
                        other
                            .allowed_forge_hosts
                            .iter()
                            .any(|rhs| host.eq_ignore_ascii_case(rhs))
                    })
                    .cloned()
                    .collect();
                (intersection, true)
            }
        };

        Self {
            force_offline: self.force_offline || other.force_offline,
            disable_extensions: self.disable_extensions || other.disable_extensions,
            disable_ai_slot: self.disable_ai_slot || other.disable_ai_slot,
            allowed_forge_hosts,
            custom_ca_paths,
            allowlist_restricted,
        }
    }
}

/// Applies `policy` to a live [`NetGate`] instance, permanently latching Air-Gapped Offline Mode
/// when `force_offline` is set and registering all custom enterprise CA certificate paths.
pub fn apply_policy_to_gate(policy: &EnterprisePolicy, gate: &NetGate) {
    if policy.force_offline {
        gate.lock_offline();
    }
    for ca_path in &policy.custom_ca_paths {
        gate.add_custom_ca(ca_path.clone());
    }
}
