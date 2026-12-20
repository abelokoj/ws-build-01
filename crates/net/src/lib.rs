//! Centralized network gate (`NetGate`) for Ecclesia Editor.
//!
//! Every outbound network request in Ecclesia Editor passes through [`NetGate`] so that
//! zero-telemetry invariants, Air-Gapped Offline Mode, domain allowlists, and custom
//! enterprise CA certificates are enforced in a single auditable place.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

/// Maximum number of recent network activity records retained in memory for the inspector.
const MAX_ACTIVITY_ENTRIES: usize = 512;

/// Global network operating mode enforced by [`NetGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NetworkMode {
    /// Normal operation: user-initiated forge/package/LSP requests are permitted.
    #[default]
    Online,
    /// Air-Gapped Offline Mode: every non-loopback address is hard-rejected before DNS or connect.
    Offline,
}

/// Reason a request was permitted or rejected by [`NetGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateDecision {
    /// Request satisfied all active policies.
    Allowed,
    /// Request was blocked by Offline Mode or a capability allowlist.
    Blocked,
}

/// One auditable entry in the Network Activity Inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    /// Unix timestamp in milliseconds when the check occurred.
    pub timestamp_ms: u64,
    /// Target host or socket address.
    pub target: String,
    /// Subsystem / user purpose label (e.g., `"forge:github"`, `"typst:universe"`).
    pub purpose: String,
    /// Whether the gate allowed or blocked the request.
    pub decision: GateDecision,
    /// Optional detail or block reason.
    pub detail: Option<String>,
}

/// Errors returned when [`NetGate`] blocks or rejects an outbound target.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum NetGateError {
    /// The URL could not be parsed or lacked a host.
    #[error("invalid target URL: {0}")]
    InvalidUrl(String),
    /// Air-Gapped Offline Mode is enabled and the destination is not loopback.
    #[error("blocked by Offline Mode: non-loopback target `{target}` ({purpose})")]
    BlockedOffline {
        /// The rejected target host or address.
        target: String,
        /// The requesting subsystem's purpose label.
        purpose: String,
    },
    /// The caller's domain allowlist does not permit this host.
    #[error("blocked by domain allowlist: `{host}` is not allowed for `{purpose}`")]
    BlockedByAllowlist {
        /// The rejected host name.
        host: String,
        /// The requesting subsystem's purpose label.
        purpose: String,
    },
}

#[derive(Debug)]
struct Inner {
    mode: RwLock<NetworkMode>,
    offline_locked: AtomicBool,
    custom_ca_paths: RwLock<Vec<PathBuf>>,
    activity: Mutex<VecDeque<ActivityEntry>>,
}

/// Process-wide centralized network gate.
///
/// Cheap to clone (`Arc`-backed internally) so background workers and UI inspectors share one
/// authoritative state.
#[derive(Debug, Clone)]
pub struct NetGate {
    inner: Arc<Inner>,
}

impl Default for NetGate {
    fn default() -> Self {
        Self::new(NetworkMode::Online)
    }
}

impl NetGate {
    /// Creates a new gate initialized to `mode`.
    #[must_use]
    pub fn new(mode: NetworkMode) -> Self {
        Self {
            inner: Arc::new(Inner {
                mode: RwLock::new(mode),
                offline_locked: AtomicBool::new(false),
                custom_ca_paths: RwLock::new(Vec::new()),
                activity: Mutex::new(VecDeque::with_capacity(64)),
            }),
        }
    }

    /// Returns the currently active [`NetworkMode`].
    ///
    /// Fails closed to [`NetworkMode::Offline`] if Offline Mode has been permanently latched
    /// via [`Self::lock_offline`] or if the internal mode lock was poisoned.
    #[must_use]
    pub fn mode(&self) -> NetworkMode {
        if self.inner.offline_locked.load(Ordering::Acquire) {
            return NetworkMode::Offline;
        }
        self.inner
            .mode
            .read()
            .map(|guard| *guard)
            .unwrap_or(NetworkMode::Offline)
    }

    /// Updates the active [`NetworkMode`].
    ///
    /// Once [`Self::lock_offline`] has been engaged, attempts to switch back to
    /// [`NetworkMode::Online`] are ignored.
    pub fn set_mode(&self, mode: NetworkMode) {
        if self.inner.offline_locked.load(Ordering::Acquire) && mode != NetworkMode::Offline {
            return;
        }
        let mut guard = self
            .inner
            .mode
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *guard = mode;
    }

    /// Permanently latches Air-Gapped Offline Mode on this gate so subsequent calls to
    /// [`Self::set_mode`] cannot re-enable [`NetworkMode::Online`].
    pub fn lock_offline(&self) {
        self.inner.offline_locked.store(true, Ordering::Release);
        let mut guard = self
            .inner
            .mode
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *guard = NetworkMode::Offline;
    }

    /// Returns `true` if Air-Gapped Offline Mode has been permanently latched via
    /// [`Self::lock_offline`].
    #[must_use]
    pub fn is_offline_locked(&self) -> bool {
        self.inner.offline_locked.load(Ordering::Acquire)
    }

    /// Registers a custom PEM/CRT certificate authority file for enterprise self-hosted forges.
    pub fn add_custom_ca(&self, path: PathBuf) {
        let mut guard = self
            .inner
            .custom_ca_paths
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if !guard.contains(&path) {
            guard.push(path);
        }
    }

    /// Returns a snapshot of registered custom CA certificate paths.
    #[must_use]
    pub fn custom_ca_paths(&self) -> Vec<PathBuf> {
        self.inner
            .custom_ca_paths
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Validates a direct socket address against [`NetworkMode`].
    ///
    /// In [`NetworkMode::Offline`], only loopback IP addresses (`127.0.0.0/8`, `::1`) pass.
    pub fn check_socket_addr(&self, addr: SocketAddr, purpose: &str) -> Result<(), NetGateError> {
        let target = addr.to_string();
        if self.mode() == NetworkMode::Offline && !addr.ip().is_loopback() {
            self.record(
                &target,
                purpose,
                GateDecision::Blocked,
                Some("offline mode".to_owned()),
            );
            return Err(NetGateError::BlockedOffline {
                target,
                purpose: purpose.to_owned(),
            });
        }
        self.record(&target, purpose, GateDecision::Allowed, None);
        Ok(())
    }

    /// Validates an outbound URL against [`NetworkMode`] and an optional host allowlist.
    ///
    /// Pass `allowlist = Some(&["api.github.com"])` for sandboxed WASM extensions; pass `None`
    /// for trusted user-initiated forge/package operations.
    pub fn check_url(
        &self,
        raw_url: &str,
        purpose: &str,
        allowlist: Option<&[&str]>,
    ) -> Result<Url, NetGateError> {
        let parsed = Url::parse(raw_url).map_err(|e| NetGateError::InvalidUrl(e.to_string()))?;
        if !is_allowed_scheme(parsed.scheme()) {
            return Err(NetGateError::InvalidUrl(format!(
                "disallowed URL scheme `{}` in `{}`",
                parsed.scheme(),
                redact_parsed_url(&parsed)
            )));
        }
        let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
            return Err(NetGateError::InvalidUrl(format!(
                "URL `{}` has no host",
                redact_parsed_url(&parsed)
            )));
        };

        let is_loopback = is_loopback_host(host);
        if self.mode() == NetworkMode::Offline && !is_loopback {
            self.record(
                host,
                purpose,
                GateDecision::Blocked,
                Some("offline mode".to_owned()),
            );
            return Err(NetGateError::BlockedOffline {
                target: host.to_owned(),
                purpose: purpose.to_owned(),
            });
        }

        if let Some(allowed_hosts) = allowlist
            && !allowed_hosts
                .iter()
                .any(|allowed| host_matches_allowlist(host, allowed))
        {
            self.record(
                host,
                purpose,
                GateDecision::Blocked,
                Some("not in domain allowlist".to_owned()),
            );
            return Err(NetGateError::BlockedByAllowlist {
                host: host.to_owned(),
                purpose: purpose.to_owned(),
            });
        }

        self.record(host, purpose, GateDecision::Allowed, None);
        Ok(parsed)
    }

    /// Returns a chronological snapshot of recent network activity entries.
    #[must_use]
    pub fn recent_activity(&self) -> Vec<ActivityEntry> {
        self.inner
            .activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Clears the in-memory Network Activity Inspector log.
    pub fn clear_activity(&self) {
        self.inner
            .activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn record(&self, target: &str, purpose: &str, decision: GateDecision, detail: Option<String>) {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let mut log = self
            .inner
            .activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if log.len() >= MAX_ACTIVITY_ENTRIES {
            log.pop_front();
        }
        log.push_back(ActivityEntry {
            timestamp_ms,
            target: target.to_owned(),
            purpose: purpose.to_owned(),
            decision,
            detail,
        });
    }
}

fn is_allowed_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "http" | "https" | "ws" | "wss" | "ssh" | "git" | "tcp"
    )
}

fn redact_parsed_url(parsed: &Url) -> String {
    if parsed.cannot_be_a_base() {
        return format!("{}:[REDACTED]", parsed.scheme());
    }
    let mut sanitized = parsed.clone();
    if (!sanitized.username().is_empty() || sanitized.password().is_some())
        && (sanitized.set_username("").is_err() || sanitized.set_password(None).is_err())
    {
        return format!("{}:[REDACTED]", parsed.scheme());
    }
    sanitized.set_query(None);
    sanitized.set_fragment(None);
    sanitized.into()
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    // Strip optional IPv6 brackets from URL host strings such as `[::1]`.
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn host_matches_allowlist(host: &str, rule: &str) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }
    if let Some(suffix) = rule.strip_prefix("*.") {
        if suffix.is_empty()
            || suffix.starts_with('.')
            || suffix.ends_with('.')
            || !suffix.contains('.')
            || suffix.contains('*')
        {
            return false;
        }
        host.eq_ignore_ascii_case(suffix)
            || host
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", suffix.to_ascii_lowercase()))
    } else {
        host.eq_ignore_ascii_case(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn offline_mode_blocks_external_urls_and_allows_loopback() {
        let gate = NetGate::new(NetworkMode::Offline);

        let blocked = gate.check_url("https://api.github.com/user", "forge:github", None);
        assert!(matches!(blocked, Err(NetGateError::BlockedOffline { .. })));

        assert!(
            gate.check_url("http://127.0.0.1:8080/lsp", "lsp:local", None)
                .is_ok()
        );
        assert!(
            gate.check_url("http://[::1]:3000/preview", "typst:preview", None)
                .is_ok()
        );
        assert!(
            gate.check_url("http://localhost:5173/", "panel:web", None)
                .is_ok()
        );

        let log = gate.recent_activity();
        assert_eq!(log.len(), 4);
        assert_eq!(log[0].decision, GateDecision::Blocked);
        assert_eq!(log[1].decision, GateDecision::Allowed);
    }

    #[test]
    fn offline_mode_enforces_socket_loopback_boundary() {
        let gate = NetGate::new(NetworkMode::Offline);
        let external = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443);
        let local_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9000);
        let local_v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 9000);

        assert!(gate.check_socket_addr(external, "ext:probe").is_err());
        assert!(gate.check_socket_addr(local_v4, "dap:local").is_ok());
        assert!(gate.check_socket_addr(local_v6, "dap:local").is_ok());
    }

    #[test]
    fn extension_allowlist_restricts_hosts_even_when_online() {
        let gate = NetGate::new(NetworkMode::Online);
        let rules = ["api.github.com", "*.gitlab.example.com"];

        assert!(
            gate.check_url("https://api.github.com/repos", "wasm:ext", Some(&rules))
                .is_ok()
        );
        assert!(
            gate.check_url(
                "https://code.gitlab.example.com/api/v4",
                "wasm:ext",
                Some(&rules)
            )
            .is_ok()
        );
        let err = gate.check_url("https://evil.example.org/exfil", "wasm:ext", Some(&rules));
        assert!(matches!(err, Err(NetGateError::BlockedByAllowlist { .. })));
    }

    #[test]
    fn lock_offline_cannot_be_re_enabled_and_poisoned_mode_fails_closed() {
        let gate = NetGate::new(NetworkMode::Online);
        assert!(!gate.is_offline_locked());
        gate.lock_offline();
        assert!(gate.is_offline_locked());
        assert_eq!(gate.mode(), NetworkMode::Offline);

        gate.set_mode(NetworkMode::Online);
        assert_eq!(gate.mode(), NetworkMode::Offline);

        // Poison the mode lock and ensure mode() fails closed without panicking.
        let gate2 = NetGate::new(NetworkMode::Online);
        let cloned = gate2.clone();
        let _ = std::thread::spawn(move || {
            let _guard = cloned.inner.mode.write().unwrap();
            panic!("intentional poison");
        })
        .join();
        assert_eq!(gate2.mode(), NetworkMode::Offline);
    }

    #[test]
    fn rejects_non_network_schemes_degenerate_wildcards_and_redacts_invalid_urls() {
        let gate = NetGate::new(NetworkMode::Online);

        for bad in [
            "file://localhost/etc/passwd",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "data:text/plain;base64,SGVsbG8=",
        ] {
            assert!(
                matches!(
                    gate.check_url(bad, "test", None),
                    Err(NetGateError::InvalidUrl(_))
                ),
                "expected InvalidUrl for {bad}"
            );
        }

        // Degenerate wildcard patterns must never match.
        let degenerate = ["*.", "*.com", "*..com", "*"];
        assert!(matches!(
            gate.check_url("https://evil.com/data", "wasm:ext", Some(&degenerate)),
            Err(NetGateError::BlockedByAllowlist { .. })
        ));

        // Redact userinfo and query parameters from InvalidUrl error messages.
        let err = gate
            .check_url(
                "ssh://alice:supersecret@/no-host?token=leakme",
                "test",
                None,
            )
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            !msg.contains("supersecret"),
            "password leaked in error: {msg}"
        );
        assert!(!msg.contains("leakme"), "query leaked in error: {msg}");
    }
}
