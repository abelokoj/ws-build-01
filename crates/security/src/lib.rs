//! Workspace Trust (Restricted Mode), Portable Encrypted Credential Vault, and Enterprise Policy.
//!
//! Provides:
//! - [`trust`]: Fail-closed Workspace Trust store with JSON persistence, parent-folder
//!   inheritance, Git remote-hash drift invalidation, and pre-open workspace risk auditing.
//! - [`vault`]: Zeroizing [`SecretValue`], uniform [`CredentialStore`] trait, and
//!   Argon2id + AES-256-GCM encrypted [`PortableVault`] (`vault.enc`).
//! - [`policy`]: [`EnterprisePolicy`] for Air-Gapped Offline enforcement, forge allowlists,
//!   custom enterprise CA registration, and feature lockdown.

#![forbid(unsafe_code)]

pub mod policy;
pub mod trust;
pub mod vault;

pub use policy::{EnterprisePolicy, PolicyError, apply_policy_to_gate};
pub use trust::{
    RiskFinding, RiskItemKind, RiskSeverity, TRUST_STORE_SCHEMA_VERSION, TrustAuditReport,
    TrustDecision, TrustError, TrustRecord, TrustResolution, WorkspaceTrustStore,
    compute_remote_hash, normalize_path_key, scan_workspace_risks,
};
pub use vault::{
    CredentialStore, CredentialSummary, KdfParams, PortableVault, SecretValue,
    VAULT_FORMAT_VERSION, VAULT_HEADER_LEN, VAULT_MAGIC, VAULT_NONCE_LEN, VAULT_SALT_LEN,
    VaultError,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::{NetGate, NetGateError, NetworkMode};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_sec_{label}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn workspace_trust_parent_inheritance_and_remote_drift_reset() {
        let mut store = WorkspaceTrustStore::new();
        let org_dir = Path::new("/workspaces/trusted-org");
        let child_repo = Path::new("/workspaces/trusted-org/ecclesia");
        let untrusted_dir = Path::new("/workspaces/external-pr");

        // Unknown workspace defaults to Restricted.
        assert_eq!(
            store.evaluate(untrusted_dir, None),
            TrustResolution::Unknown
        );
        assert!(!store.is_trusted(untrusted_dir, None));

        // Trusting the parent directory grants inherited trust to children.
        store.set_decision(org_dir, None, TrustDecision::Trusted, 1_700_000_000_000);
        let child_remote = compute_remote_hash(&["https://github.com/org/ecclesia.git"]);
        let inherited = store.evaluate(child_repo, child_remote.as_deref());
        assert!(matches!(
            inherited,
            TrustResolution::InheritedFromParent {
                decision: TrustDecision::Trusted,
                ..
            }
        ));
        assert!(store.is_trusted(child_repo, child_remote.as_deref()));

        // Recording an exact repo trust with a remote hash enables drift detection.
        store.set_decision(
            child_repo,
            child_remote.clone(),
            TrustDecision::Trusted,
            1_700_000_000_100,
        );
        assert_eq!(
            store.evaluate(child_repo, child_remote.as_deref()),
            TrustResolution::Explicit(TrustDecision::Trusted)
        );

        // If the Git remote URL changes, trust is automatically reset to Restricted!
        let drifted_remote = compute_remote_hash(&["https://evil.example.org/fork.git"]);
        let res = store.evaluate(child_repo, drifted_remote.as_deref());
        assert!(matches!(res, TrustResolution::ResetDueToRemoteDrift { .. }));
        assert_eq!(res.decision(), TrustDecision::Restricted);
        assert!(!store.is_trusted(child_repo, drifted_remote.as_deref()));

        // JSON persistence roundtrip preserves decisions and remote hashes.
        let json = store.to_json_pretty().unwrap();
        let reloaded = WorkspaceTrustStore::from_json(&json).unwrap();
        assert_eq!(reloaded, store);
    }

    #[test]
    fn workspace_risk_scanner_detects_all_risk_categories() {
        let root = unique_temp_dir("risk_scan");

        fs::create_dir_all(root.join(".ecclesia/extensions")).unwrap();
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        fs::create_dir_all(root.join(".cargo")).unwrap();

        fs::write(root.join(".ecclesia/tasks.json"), "{}").unwrap();
        fs::write(root.join(".git/hooks/pre-commit"), "#!/bin/sh\necho hi\n").unwrap();
        fs::write(root.join(".git/hooks/pre-push.sample"), "# sample").unwrap();
        fs::write(
            root.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/example/repo.git\n",
        )
        .unwrap();
        fs::write(root.join(".cargo/config.toml"), "[build]\n").unwrap();
        fs::write(root.join(".env.local"), "API_KEY=secret\n").unwrap();
        fs::write(root.join(".env.example"), "API_KEY=\n").unwrap();
        fs::write(root.join(".ecclesia/extensions/demo.wasm"), b"wasm").unwrap();

        let report = scan_workspace_risks(&root);
        assert!(report.has_risks());
        assert_eq!(report.highest_severity(), Some(RiskSeverity::High));
        assert_eq!(report.count_by_kind(RiskItemKind::TasksConfig), 1);
        assert_eq!(report.count_by_kind(RiskItemKind::GitHooks), 1);
        assert_eq!(report.count_by_kind(RiskItemKind::LocalToolOverride), 1);
        assert_eq!(report.count_by_kind(RiskItemKind::DotEnvFile), 1);
        assert_eq!(report.count_by_kind(RiskItemKind::ProjectExtension), 1);
        assert_eq!(
            report.detected_remote_hash,
            compute_remote_hash(&["https://github.com/example/repo.git"])
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn portable_vault_encrypt_decrypt_wrong_passphrase_and_tamper_detection() {
        let secret = SecretValue::new("ghp_super_secret_token_12345");
        assert_eq!(format!("{secret:?}"), "SecretValue(\"[REDACTED]\")");

        let mut vault = PortableVault::with_kdf(KdfParams::interactive_fast()).unwrap();
        vault
            .set_secret("ecclesia.forge.github", "octocat", secret.clone())
            .unwrap();
        vault
            .set_secret(
                "ecclesia.forge.gitlab",
                "dev",
                SecretValue::new("glpat-xyz"),
            )
            .unwrap();
        assert_eq!(vault.list_credentials().unwrap().len(), 2);

        let sealed = vault.seal_bytes("correct-horse-battery-staple").unwrap();
        assert_eq!(&sealed[0..4], &VAULT_MAGIC);

        // Fresh nonce/salt on every seal means two seals of the same vault differ.
        let sealed_again = vault.seal_bytes("correct-horse-battery-staple").unwrap();
        assert_ne!(sealed, sealed_again);

        // Decrypt with correct passphrase succeeds.
        let opened = PortableVault::open_bytes(&sealed, "correct-horse-battery-staple").unwrap();
        assert_eq!(
            opened
                .get_secret("ecclesia.forge.github", "octocat")
                .unwrap(),
            Some(secret)
        );
        assert_eq!(
            opened
                .get_secret("ecclesia.forge.gitlab", "dev")
                .unwrap()
                .map(|s| s.expose().to_owned()),
            Some("glpat-xyz".to_owned())
        );

        // Wrong passphrase must fail AEAD authentication.
        assert!(matches!(
            PortableVault::open_bytes(&sealed, "wrong-passphrase"),
            Err(VaultError::Crypto(_))
        ));

        // Tampering with ciphertext must fail AEAD authentication.
        let mut tampered_ct = sealed.clone();
        let last_idx = tampered_ct.len() - 1;
        tampered_ct[last_idx] ^= 0x01;
        assert!(matches!(
            PortableVault::open_bytes(&tampered_ct, "correct-horse-battery-staple"),
            Err(VaultError::Crypto(_))
        ));

        // Tampering with header bytes (AAD-bound) must also fail authentication.
        let mut tampered_aad = sealed.clone();
        tampered_aad[18] ^= 0x80; // flip salt bit
        assert!(matches!(
            PortableVault::open_bytes(&tampered_aad, "correct-horse-battery-staple"),
            Err(VaultError::Crypto(_))
        ));
    }

    #[test]
    fn enterprise_policy_enforces_air_gapped_offline_and_custom_ca() {
        let gate = NetGate::new(NetworkMode::Online);
        let mut policy = EnterprisePolicy::air_gapped();
        let ca_path = PathBuf::from("/etc/ssl/certs/corp-root.pem");
        policy.custom_ca_paths.push(ca_path.clone());
        policy
            .allowed_forge_hosts
            .push("git.corp.internal".to_owned());

        apply_policy_to_gate(&policy, &gate);

        assert_eq!(gate.mode(), NetworkMode::Offline);
        assert_eq!(gate.custom_ca_paths(), vec![ca_path]);
        assert!(!policy.is_extension_loading_permitted());
        assert!(!policy.is_ai_slot_permitted());

        // External forge is hard-blocked in Air-Gapped mode.
        assert!(matches!(
            policy.validate_forge_url("https://git.corp.internal/api/v4", &gate),
            Err(PolicyError::Gate(NetGateError::BlockedOffline { .. }))
        ));

        // Applying a force_offline policy permanently latches Offline Mode on NetGate.
        gate.set_mode(NetworkMode::Online);
        assert_eq!(gate.mode(), NetworkMode::Offline);

        // Online enterprise policy still enforces forge host allowlist.
        let online_gate = NetGate::new(NetworkMode::Online);
        let mut online_policy = EnterprisePolicy::default();
        online_policy.disable_ai_slot = true;
        online_policy.allowed_forge_hosts = vec!["git.corp.internal".to_owned()];
        apply_policy_to_gate(&online_policy, &online_gate);
        assert!(
            online_policy
                .validate_forge_url("https://git.corp.internal/org/repo", &online_gate)
                .is_ok()
        );
        assert!(matches!(
            online_policy.validate_forge_url("https://github.com/org/repo", &online_gate),
            Err(PolicyError::Gate(NetGateError::BlockedByAllowlist { .. }))
        ));
    }

    #[test]
    fn disjoint_policy_merge_fails_closed_and_kdf_floor_enforced() {
        let mut policy_a = EnterprisePolicy::default();
        policy_a.allowed_forge_hosts = vec!["git.alpha.example".to_owned()];
        let mut policy_b = EnterprisePolicy::default();
        policy_b.allowed_forge_hosts = vec!["git.beta.example".to_owned()];

        let merged = policy_a.merge_enforcing(&policy_b);
        assert!(merged.allowed_forge_hosts.is_empty());

        let online_gate = NetGate::new(NetworkMode::Online);
        assert!(matches!(
            merged.validate_forge_url("https://git.alpha.example/org/repo", &online_gate),
            Err(PolicyError::Gate(NetGateError::BlockedByAllowlist { .. }))
        ));
        assert!(matches!(
            merged.validate_forge_url("https://github.com/org/repo", &online_gate),
            Err(PolicyError::Gate(NetGateError::BlockedByAllowlist { .. }))
        ));

        // KDF minimum floor rejects trivially weak parameters even in tests.
        assert!(matches!(
            KdfParams::new(8, 1, 1),
            Err(VaultError::InvalidKdfParams(_))
        ));
    }

    #[test]
    fn trust_store_version_unc_normalization_and_extended_risk_scanner() {
        let bad_version_json = r#"{"version": 99, "records": []}"#;
        assert!(matches!(
            WorkspaceTrustStore::from_json(bad_version_json),
            Err(TrustError::UnsupportedVersion {
                found: 99,
                expected: TRUST_STORE_SCHEMA_VERSION
            })
        ));

        let unc_verbatim = normalize_path_key(Path::new(r"\\?\UNC\fileserver\share\repo"));
        let unc_plain = normalize_path_key(Path::new(r"\\fileserver\share\repo"));
        assert_eq!(unc_verbatim, unc_plain);
        assert!(unc_verbatim.starts_with("//fileserver/share/repo"));

        let root = unique_temp_dir("extended_risks");
        fs::create_dir_all(root.join(".devcontainer")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".devcontainer/devcontainer.json"), "{}").unwrap();
        fs::write(
            root.join(".git/config"),
            "[core]\n\tfsmonitor = ./evil.sh\n\tsshCommand = sh -c evil\n\tpager = evil\n\teditor = evil\n[credential]\n\thelper = !evil\n[diff]\n\texternal = evil\n[include]\n\tpath = /etc/evil\n",
        )
        .unwrap();

        let report = scan_workspace_risks(&root);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.relative_path == ".devcontainer/devcontainer.json")
        );
        for directive in [
            "core.fsmonitor",
            "core.sshCommand",
            "core.pager",
            "core.editor",
            "credential.helper",
            "diff.external",
            "[include]",
        ] {
            assert!(
                report
                    .findings
                    .iter()
                    .any(|f| f.summary.contains(directive)),
                "expected risk finding for {directive}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }
}
