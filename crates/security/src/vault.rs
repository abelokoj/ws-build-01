//! Portable encrypted credential vault (`vault.enc`) using Argon2id + AES-256-GCM.
//!
//! Provides a uniform [`CredentialStore`] trait shared between platform OS keychains
//! (`keyring` / `oo7`) and [`PortableVault`], alongside [`SecretValue`] which redacts
//! [`std::fmt::Debug`] output and wipes secret memory on drop via `zeroize`.
//!
//! ## Binary Envelope Format (`vault.enc`)
//!
//! Every serialized vault starts with a 46-byte header that is authenticated in full as
//! AES-256-GCM Additional Authenticated Data (AAD):
//!
//! | Offset | Length | Field |
//! |--------|--------|-------|
//! | `0`    | 4      | Magic (`b"ECVT"`) |
//! | `4`    | 2      | Format version (`u16` big-endian, currently `1`) |
//! | `6`    | 4      | Argon2id `m_cost` in KiB (`u32` big-endian) |
//! | `10`   | 4      | Argon2id `t_cost` iterations (`u32` big-endian) |
//! | `14`   | 4      | Argon2id `p_cost` parallelism (`u32` big-endian) |
//! | `18`   | 16     | Random Argon2id salt |
//! | `34`   | 12     | Random AES-256-GCM nonce |
//! | `46`   | var    | AES-256-GCM ciphertext + 16-byte authentication tag |

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Four-byte file magic prefix for Ecclesia portable vaults (`"ECVT"`).
pub const VAULT_MAGIC: [u8; 4] = *b"ECVT";

/// Current binary vault envelope version.
pub const VAULT_FORMAT_VERSION: u16 = 1;

/// Byte length of the random Argon2id salt stored in the header.
pub const VAULT_SALT_LEN: usize = 16;

/// Byte length of the random AES-256-GCM nonce stored in the header.
pub const VAULT_NONCE_LEN: usize = 12;

/// Fixed byte length of the authenticated vault header (`4 + 2 + 4 + 4 + 4 + 16 + 12`).
pub const VAULT_HEADER_LEN: usize = 46;

/// Minimum ciphertext length (empty plaintext still produces a 16-byte GCM tag).
const MIN_GCM_CIPHERTEXT_LEN: usize = 16;

/// Minimum safe `m_cost` KiB enforced in production builds (19 MiB, OWASP Argon2id floor).
#[cfg(not(test))]
const MIN_ACCEPTED_M_COST_KIB: u32 = 19_456;

/// Minimum `m_cost` KiB accepted under unit tests (1 MiB, matching [`KdfParams::interactive_fast`]).
#[cfg(test)]
const MIN_ACCEPTED_M_COST_KIB: u32 = 1_024;

/// Minimum safe `t_cost` iterations enforced in production builds.
#[cfg(not(test))]
const MIN_ACCEPTED_T_COST: u32 = 2;

/// Minimum `t_cost` iterations accepted under unit tests.
#[cfg(test)]
const MIN_ACCEPTED_T_COST: u32 = 1;

/// Upper safety bound on `m_cost` KiB accepted when decoding untrusted vault files (512 MiB).
const MAX_ACCEPTED_M_COST_KIB: u32 = 512 * 1024;

/// Upper safety bound on `t_cost` accepted when decoding untrusted vault files.
const MAX_ACCEPTED_T_COST: u32 = 32;

/// Upper safety bound on `p_cost` accepted when decoding untrusted vault files.
const MAX_ACCEPTED_P_COST: u32 = 16;

/// Errors returned by [`PortableVault`] and [`CredentialStore`] operations.
#[derive(Debug, Error)]
pub enum VaultError {
    /// Vault encryption or decryption requires a non-empty passphrase.
    #[error("vault passphrase must not be empty")]
    EmptyPassphrase,
    /// Service or account key was empty.
    #[error("credential service and account identifiers must not be empty")]
    InvalidIdentifier,
    /// Input bytes did not match the `ECVT` header format or were truncated.
    #[error("invalid vault format: {0}")]
    InvalidFormat(String),
    /// Input vault specified an unsupported format version.
    #[error("unsupported vault format version {0}")]
    UnsupportedVersion(u16),
    /// Argon2id parameters were outside safe operating limits.
    #[error("invalid Argon2id KDF parameters: {0}")]
    InvalidKdfParams(String),
    /// Argon2id key derivation failed.
    #[error("Argon2id key derivation error: {0}")]
    Kdf(String),
    /// OS cryptographic random number generator failed.
    #[error("CSPRNG error: {0}")]
    Random(String),
    /// AES-256-GCM encryption failed or authentication failed (wrong passphrase or tampered data).
    #[error("vault cryptographic error (wrong passphrase or tampered data): {0}")]
    Crypto(String),
    /// Payload JSON serialization or deserialization failed.
    #[error("vault payload codec error: {0}")]
    Serialization(String),
    /// Filesystem read or write failed.
    #[error("vault I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Zeroizing wrapper for secret credential material with redacted [`fmt::Debug`].
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretValue(String);

impl SecretValue {
    /// Wraps raw secret text in a zeroizing [`SecretValue`].
    #[must_use]
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// Exposes the underlying secret string slice for immediate use.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Returns the UTF-8 byte length of the secret.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` if the secret string is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(\"[REDACTED]\")")
    }
}

impl PartialEq for SecretValue {
    fn eq(&self, other: &Self) -> bool {
        constant_time_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

impl Eq for SecretValue {}

/// Non-sensitive metadata identifying a stored credential without exposing its secret value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CredentialSummary {
    /// Service namespace (for example, `"ecclesia.forge.github"`).
    pub service: String,
    /// Account or username identifier.
    pub account: String,
}

/// Uniform credential storage interface shared between OS Keychain backends (`keyring`/`oo7`)
/// and [`PortableVault`].
pub trait CredentialStore {
    /// Stores or replaces a secret for `(service, account)`.
    fn set_secret(
        &mut self,
        service: &str,
        account: &str,
        secret: SecretValue,
    ) -> Result<(), VaultError>;

    /// Retrieves the secret stored for `(service, account)`, or `Ok(None)` if not found.
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<SecretValue>, VaultError>;

    /// Removes the secret stored for `(service, account)`, returning `true` if an entry existed.
    fn delete_secret(&mut self, service: &str, account: &str) -> Result<bool, VaultError>;

    /// Lists all `(service, account)` pairs currently present in the store.
    fn list_credentials(&self) -> Result<Vec<CredentialSummary>, VaultError>;
}

/// Argon2id key derivation parameters stored in the vault header and authenticated via AAD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory cost in KiB.
    pub m_cost_kib: u32,
    /// Number of iterations.
    pub t_cost: u32,
    /// Parallelism degree (lanes).
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self::standard()
    }
}

impl KdfParams {
    /// OWASP-aligned Argon2id defaults (19 MiB memory, 2 iterations, 1 lane).
    #[must_use]
    pub const fn standard() -> Self {
        Self {
            m_cost_kib: 19_456,
            t_cost: 2,
            p_cost: 1,
        }
    }

    /// Lightweight valid Argon2id profile (1 MiB memory, 1 iteration, 1 lane) suitable for
    /// unit tests and resource-constrained environments.
    #[must_use]
    pub const fn interactive_fast() -> Self {
        Self {
            m_cost_kib: 1_024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    /// Constructs validated custom Argon2id parameters.
    pub fn new(m_cost_kib: u32, t_cost: u32, p_cost: u32) -> Result<Self, VaultError> {
        let params = Self {
            m_cost_kib,
            t_cost,
            p_cost,
        };
        params.validate()?;
        Ok(params)
    }

    fn validate(self) -> Result<Params, VaultError> {
        if self.m_cost_kib < MIN_ACCEPTED_M_COST_KIB
            || self.m_cost_kib > MAX_ACCEPTED_M_COST_KIB
            || self.t_cost < MIN_ACCEPTED_T_COST
            || self.t_cost > MAX_ACCEPTED_T_COST
            || self.p_cost == 0
            || self.p_cost > MAX_ACCEPTED_P_COST
        {
            return Err(VaultError::InvalidKdfParams(format!(
                "m_cost_kib={}, t_cost={}, p_cost={}",
                self.m_cost_kib, self.t_cost, self.p_cost
            )));
        }
        Params::new(self.m_cost_kib, self.t_cost, self.p_cost, Some(32))
            .map_err(|e| VaultError::InvalidKdfParams(e.to_string()))
    }
}

#[derive(Serialize, Deserialize)]
struct PlaintextCredential {
    service: String,
    account: String,
    secret: String,
}

#[derive(Serialize, Deserialize)]
struct PlaintextVaultPayload {
    credentials: Vec<PlaintextCredential>,
}

impl Drop for PlaintextCredential {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// Portable Mode encrypted credential vault backed by Argon2id + AES-256-GCM (`vault.enc`).
#[derive(Debug, Clone)]
pub struct PortableVault {
    entries: BTreeMap<(String, String), SecretValue>,
    kdf: KdfParams,
}

impl Default for PortableVault {
    fn default() -> Self {
        Self::new()
    }
}

impl PortableVault {
    /// Creates an empty [`PortableVault`] configured with [`KdfParams::standard`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            kdf: KdfParams::standard(),
        }
    }

    /// Creates an empty [`PortableVault`] using custom validated [`KdfParams`].
    pub fn with_kdf(kdf: KdfParams) -> Result<Self, VaultError> {
        let _ = kdf.validate()?;
        Ok(Self {
            entries: BTreeMap::new(),
            kdf,
        })
    }

    /// Returns the [`KdfParams`] that will be used when sealing this vault.
    #[must_use]
    pub fn kdf_params(&self) -> KdfParams {
        self.kdf
    }

    /// Returns the number of stored credentials.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no credentials are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Removes and zeroizes all in-memory credentials.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Encrypts the vault into the authenticated binary `ECVT` envelope using a fresh random
    /// 16-byte Argon2id salt and fresh random 12-byte AES-256-GCM nonce.
    pub fn seal_bytes(&self, passphrase: &str) -> Result<Vec<u8>, VaultError> {
        if passphrase.is_empty() {
            return Err(VaultError::EmptyPassphrase);
        }

        let mut salt = [0u8; VAULT_SALT_LEN];
        let mut nonce_bytes = [0u8; VAULT_NONCE_LEN];
        getrandom::fill(&mut salt).map_err(|e| VaultError::Random(e.to_string()))?;
        getrandom::fill(&mut nonce_bytes).map_err(|e| VaultError::Random(e.to_string()))?;

        let header = encode_header(self.kdf, &salt, &nonce_bytes);
        let derived_key = derive_key(passphrase, &salt, self.kdf)?;

        let payload_struct = PlaintextVaultPayload {
            credentials: self
                .entries
                .iter()
                .map(|((service, account), secret)| PlaintextCredential {
                    service: service.clone(),
                    account: account.clone(),
                    secret: secret.expose().to_owned(),
                })
                .collect(),
        };
        let plaintext = Zeroizing::new(
            serde_json::to_vec(&payload_struct)
                .map_err(|e| VaultError::Serialization(e.to_string()))?,
        );

        let cipher = Aes256Gcm::new_from_slice(&*derived_key)
            .map_err(|e| VaultError::Crypto(e.to_string()))?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext.as_slice(),
                    aad: &header,
                },
            )
            .map_err(|e| VaultError::Crypto(e.to_string()))?;

        let mut out = Vec::with_capacity(VAULT_HEADER_LEN + ciphertext.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Authenticates and decrypts an `ECVT` binary vault envelope with `passphrase`.
    pub fn open_bytes(bytes: &[u8], passphrase: &str) -> Result<Self, VaultError> {
        if passphrase.is_empty() {
            return Err(VaultError::EmptyPassphrase);
        }
        if bytes.len() < VAULT_HEADER_LEN + MIN_GCM_CIPHERTEXT_LEN {
            return Err(VaultError::InvalidFormat(format!(
                "expected at least {} bytes, got {}",
                VAULT_HEADER_LEN + MIN_GCM_CIPHERTEXT_LEN,
                bytes.len()
            )));
        }
        if bytes[0..4] != VAULT_MAGIC {
            return Err(VaultError::InvalidFormat(
                "missing ECVT magic header".to_owned(),
            ));
        }

        let version = u16::from_be_bytes([bytes[4], bytes[5]]);
        if version != VAULT_FORMAT_VERSION {
            return Err(VaultError::UnsupportedVersion(version));
        }

        let m_cost_kib = u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
        let t_cost = u32::from_be_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
        let p_cost = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
        let kdf = KdfParams::new(m_cost_kib, t_cost, p_cost)?;

        let salt = &bytes[18..34];
        let nonce_bytes = &bytes[34..46];
        let header = &bytes[0..VAULT_HEADER_LEN];
        let ciphertext = &bytes[VAULT_HEADER_LEN..];

        let derived_key = derive_key(passphrase, salt, kdf)?;
        let cipher = Aes256Gcm::new_from_slice(&*derived_key)
            .map_err(|e| VaultError::Crypto(e.to_string()))?;
        let nonce = Nonce::from_slice(nonce_bytes);
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: ciphertext,
                        aad: header,
                    },
                )
                .map_err(|e| VaultError::Crypto(e.to_string()))?,
        );

        let decoded: PlaintextVaultPayload = serde_json::from_slice(plaintext.as_slice())
            .map_err(|e| VaultError::Serialization(e.to_string()))?;

        let mut entries = BTreeMap::new();
        for item in decoded.credentials {
            entries.insert(
                (item.service.clone(), item.account.clone()),
                SecretValue::new(item.secret.clone()),
            );
        }

        Ok(Self { entries, kdf })
    }

    /// Encrypts and atomically writes the vault to `path`, creating missing parent directories
    /// if needed and setting owner-only permissions (`0o600`) on Unix.
    pub fn save_to_file(&self, path: &Path, passphrase: &str) -> Result<(), VaultError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let sealed = self.seal_bytes(passphrase)?;
        atomic_write_restricted(path, &sealed)?;
        Ok(())
    }

    /// Reads and decrypts a `vault.enc` file from `path`.
    pub fn open_from_file(path: &Path, passphrase: &str) -> Result<Self, VaultError> {
        let bytes = fs::read(path)?;
        Self::open_bytes(&bytes, passphrase)
    }
}

impl CredentialStore for PortableVault {
    fn set_secret(
        &mut self,
        service: &str,
        account: &str,
        secret: SecretValue,
    ) -> Result<(), VaultError> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(VaultError::InvalidIdentifier);
        }
        self.entries
            .insert((service.to_owned(), account.to_owned()), secret);
        Ok(())
    }

    fn get_secret(&self, service: &str, account: &str) -> Result<Option<SecretValue>, VaultError> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(VaultError::InvalidIdentifier);
        }
        Ok(self
            .entries
            .get(&(service.to_owned(), account.to_owned()))
            .cloned())
    }

    fn delete_secret(&mut self, service: &str, account: &str) -> Result<bool, VaultError> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(VaultError::InvalidIdentifier);
        }
        Ok(self
            .entries
            .remove(&(service.to_owned(), account.to_owned()))
            .is_some())
    }

    fn list_credentials(&self) -> Result<Vec<CredentialSummary>, VaultError> {
        Ok(self
            .entries
            .keys()
            .map(|(service, account)| CredentialSummary {
                service: service.clone(),
                account: account.clone(),
            })
            .collect())
    }
}

fn encode_header(
    kdf: KdfParams,
    salt: &[u8; VAULT_SALT_LEN],
    nonce: &[u8; VAULT_NONCE_LEN],
) -> [u8; VAULT_HEADER_LEN] {
    let mut header = [0u8; VAULT_HEADER_LEN];
    header[0..4].copy_from_slice(&VAULT_MAGIC);
    header[4..6].copy_from_slice(&VAULT_FORMAT_VERSION.to_be_bytes());
    header[6..10].copy_from_slice(&kdf.m_cost_kib.to_be_bytes());
    header[10..14].copy_from_slice(&kdf.t_cost.to_be_bytes());
    header[14..18].copy_from_slice(&kdf.p_cost.to_be_bytes());
    header[18..34].copy_from_slice(salt);
    header[34..46].copy_from_slice(nonce);
    header
}

fn derive_key(
    passphrase: &str,
    salt: &[u8],
    kdf: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let params = kdf.validate()?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(key)
}

fn atomic_write_restricted(path: &Path, data: &[u8]) -> Result<(), VaultError> {
    let mut suffix_bytes = [0u8; 8];
    getrandom::fill(&mut suffix_bytes).map_err(|e| VaultError::Random(e.to_string()))?;
    let mut hex_suffix = String::with_capacity(16);
    for byte in suffix_bytes {
        use std::fmt::Write as _;
        let _ = write!(hex_suffix, "{byte:02x}");
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("vault");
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
        return Err(VaultError::Io(err));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(VaultError::Io(err));
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = core::hint::black_box(0u8);
    for (&lhs, &rhs) in a.iter().zip(b.iter()) {
        diff = core::hint::black_box(diff | (lhs ^ rhs));
    }
    core::hint::black_box(diff) == 0
}
