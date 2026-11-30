//! Authenticated at-rest encryption for sensitive Buffer Notes.
//!
//! Encrypted payloads use a compact, versioned binary envelope:
//!
//! ```text
//! [Magic "ECLN" (4B) | FormatVer u16 LE (1) | KdfMode u8 | Salt (16B) | Nonce (12B) | Ciphertext + 16B GCM Tag]
//! ```
//!
//! AES-256-GCM associated data (AAD) binds `Magic || FormatVer || NoteId` so an encrypted
//! envelope cannot be silently swapped onto another note or downgraded to an older format.

use std::fmt;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use thiserror::Error;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Four-byte magic prefix identifying an encrypted Ecclesia note envelope.
pub const ENVELOPE_MAGIC: [u8; 4] = *b"ECLN";

/// Current binary envelope format version.
pub const ENVELOPE_FORMAT_VERSION: u16 = 1;

/// Length in bytes of the Argon2id salt stored in the envelope header.
pub const SALT_LEN: usize = 16;

/// Length in bytes of the AES-256-GCM nonce stored in the envelope header.
pub const NONCE_LEN: usize = 12;

/// Length in bytes of a 256-bit data encryption key (DEK) or key encryption key (KEK).
pub const KEY_LEN: usize = 32;

/// Length in bytes of the AES-256-GCM authentication tag appended to the ciphertext.
pub const GCM_TAG_LEN: usize = 16;

/// Total byte length of the fixed envelope header (`4 + 2 + 1 + 16 + 12 = 35`).
pub const ENVELOPE_HEADER_LEN: usize = 4 + 2 + 1 + SALT_LEN + NONCE_LEN;

/// Minimum valid envelope byte length (header + 16-byte GCM authentication tag).
pub const MIN_ENVELOPE_LEN: usize = ENVELOPE_HEADER_LEN + GCM_TAG_LEN;

/// Default Argon2id memory cost in KiB (19 MiB, aligned with OWASP recommendations).
pub const DEFAULT_ARGON2_MEMORY_KIB: u32 = 19_456;

/// Default Argon2id time cost (iterations).
pub const DEFAULT_ARGON2_ITERATIONS: u32 = 2;

/// Default Argon2id parallelism degree.
pub const DEFAULT_ARGON2_PARALLELISM: u32 = 1;

/// Byte length of the authenticated associated data (`Magic 4B || FormatVer 2B || NoteId 16B`).
const AAD_LEN: usize = 4 + 2 + 16;

/// Key derivation mode recorded in the encrypted note envelope header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KdfMode {
    /// Envelope was encrypted directly with a caller-supplied 256-bit DEK.
    RawDek = 0,
    /// Envelope key was derived from a user passphrase using Argon2id and the header salt.
    Argon2id = 1,
}

impl KdfMode {
    /// Converts this mode to its wire byte representation.
    #[must_use]
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    /// Parses a wire byte into a [`KdfMode`].
    pub const fn from_byte(byte: u8) -> Result<Self, CryptoError> {
        match byte {
            0 => Ok(Self::RawDek),
            1 => Ok(Self::Argon2id),
            _ => Err(CryptoError::InvalidEnvelope("unknown KDF mode byte")),
        }
    }
}

/// Parsed fixed-size header from an encrypted note envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeHeader {
    /// Format version stored in the header.
    pub format_version: u16,
    /// Key derivation mode stored in the header.
    pub kdf_mode: KdfMode,
    /// 16-byte KDF salt (zeroed when [`KdfMode::RawDek`] is used).
    pub salt: [u8; SALT_LEN],
    /// 12-byte AES-256-GCM nonce.
    pub nonce: [u8; NONCE_LEN],
}

/// 256-bit symmetric key with automatic zeroization on drop.
///
/// Its [`fmt::Debug`] implementation intentionally redacts key material.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct NoteKey([u8; KEY_LEN]);

impl NoteKey {
    /// Wraps raw 32-byte key material in a zeroizing [`NoteKey`].
    #[must_use]
    pub const fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Generates a fresh cryptographically random 256-bit key using the OS CSPRNG.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut bytes = [0u8; KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|err| CryptoError::Rng(err.to_string()))?;
        Ok(Self(bytes))
    }

    /// Returns a shared reference to the underlying 32-byte key material.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for NoteKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NoteKey([REDACTED])")
    }
}

/// Errors produced by note key derivation, encryption, or envelope verification.
#[derive(Debug, Error)]
pub enum CryptoError {
    /// OS random number generation failed.
    #[error("CSPRNG failure: {0}")]
    Rng(String),
    /// Argon2id key derivation failed.
    #[error("Argon2id KDF failure: {0}")]
    Kdf(String),
    /// The envelope header is malformed or truncated.
    #[error("invalid encrypted note envelope: {0}")]
    InvalidEnvelope(&'static str),
    /// The envelope declares an unsupported format version.
    #[error("unsupported encrypted note envelope format version: {0}")]
    UnsupportedFormatVersion(u16),
    /// AES-256-GCM encryption failed unexpectedly.
    #[error("AES-256-GCM encryption failed")]
    EncryptionFailed,
    /// AES-256-GCM authentication tag verification failed (tampered payload, wrong key, or mismatched note ID).
    #[error(
        "AES-256-GCM authentication failed: wrong key, tampered ciphertext, or mismatched note ID"
    )]
    AuthenticationFailed,
    /// Envelope KDF mode did not match the requested decryption path.
    #[error("envelope KDF mode mismatch: expected {expected:?}, found {actual:?}")]
    KdfModeMismatch {
        /// Expected KDF mode for the invoked API.
        expected: KdfMode,
        /// Actual KDF mode recorded in the envelope header.
        actual: KdfMode,
    },
    /// Passphrase-based encryption or decryption requires a non-empty passphrase.
    #[error("note encryption passphrase must not be empty")]
    EmptyPassphrase,
}

/// Derives a 256-bit key encryption key (KEK) from a passphrase and 16-byte salt using Argon2id.
pub fn derive_kek_argon2id(
    passphrase: &[u8],
    salt: &[u8; SALT_LEN],
) -> Result<NoteKey, CryptoError> {
    derive_kek_argon2id_with_params(
        passphrase,
        salt,
        DEFAULT_ARGON2_MEMORY_KIB,
        DEFAULT_ARGON2_ITERATIONS,
        DEFAULT_ARGON2_PARALLELISM,
    )
}

/// Derives a 256-bit key from a passphrase and salt using explicit Argon2id cost parameters.
pub fn derive_kek_argon2id_with_params(
    passphrase: &[u8],
    salt: &[u8; SALT_LEN],
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
) -> Result<NoteKey, CryptoError> {
    let params = Params::new(memory_kib, iterations, parallelism, Some(KEY_LEN))
        .map_err(|err| CryptoError::Kdf(err.to_string()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut output = Zeroizing::new([0u8; KEY_LEN]);
    argon2
        .hash_password_into(passphrase, salt, output.as_mut())
        .map_err(|err| CryptoError::Kdf(err.to_string()))?;
    Ok(NoteKey::from_bytes(*output))
}

/// Encrypts `plaintext` for `note_id` using a raw 256-bit DEK (`KdfMode::RawDek`).
///
/// The resulting binary envelope binds `Magic || FormatVer || NoteId` as AES-256-GCM AAD
/// and generates a fresh random 96-bit nonce per encryption call.
pub fn encrypt_note(
    note_id: Uuid,
    plaintext: &[u8],
    dek: &NoteKey,
) -> Result<Vec<u8>, CryptoError> {
    encrypt_envelope(note_id, plaintext, dek, KdfMode::RawDek, [0u8; SALT_LEN])
}

/// Decrypts and authenticates an encrypted note envelope using a raw 256-bit DEK.
///
/// Fails loudly with [`CryptoError::AuthenticationFailed`] if any byte of the ciphertext,
/// GCM tag, or bound AAD (`Magic || FormatVer || NoteId`) has been altered.
pub fn decrypt_note(note_id: Uuid, envelope: &[u8], dek: &NoteKey) -> Result<Vec<u8>, CryptoError> {
    let header = inspect_envelope_header(envelope)?;
    if header.kdf_mode != KdfMode::RawDek {
        return Err(CryptoError::KdfModeMismatch {
            expected: KdfMode::RawDek,
            actual: header.kdf_mode,
        });
    }
    decrypt_with_header(note_id, header, &envelope[ENVELOPE_HEADER_LEN..], dek)
}

/// Encrypts `plaintext` for `note_id` using a passphrase-derived Argon2id key (`KdfMode::Argon2id`).
///
/// A fresh 16-byte random salt and 12-byte random nonce are generated and stored in the header.
pub fn encrypt_note_with_passphrase(
    note_id: Uuid,
    plaintext: &[u8],
    passphrase: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if passphrase.is_empty() {
        return Err(CryptoError::EmptyPassphrase);
    }
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).map_err(|err| CryptoError::Rng(err.to_string()))?;
    let derived = derive_kek_argon2id(passphrase, &salt)?;
    encrypt_envelope(note_id, plaintext, &derived, KdfMode::Argon2id, salt)
}

/// Decrypts an Argon2id-encrypted note envelope using the caller's `passphrase`.
pub fn decrypt_note_with_passphrase(
    note_id: Uuid,
    envelope: &[u8],
    passphrase: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if passphrase.is_empty() {
        return Err(CryptoError::EmptyPassphrase);
    }
    let header = inspect_envelope_header(envelope)?;
    if header.kdf_mode != KdfMode::Argon2id {
        return Err(CryptoError::KdfModeMismatch {
            expected: KdfMode::Argon2id,
            actual: header.kdf_mode,
        });
    }
    let derived = derive_kek_argon2id(passphrase, &header.salt)?;
    decrypt_with_header(note_id, header, &envelope[ENVELOPE_HEADER_LEN..], &derived)
}

/// Returns `true` if `data` begins with the `ECLN` envelope magic and meets the minimum length.
#[must_use]
pub fn is_encrypted_envelope(data: &[u8]) -> bool {
    data.len() >= MIN_ENVELOPE_LEN && data[..4] == ENVELOPE_MAGIC
}

/// Parses and validates the fixed header of an encrypted note envelope without decrypting it.
pub fn inspect_envelope_header(envelope: &[u8]) -> Result<EnvelopeHeader, CryptoError> {
    if envelope.len() < MIN_ENVELOPE_LEN {
        return Err(CryptoError::InvalidEnvelope(
            "envelope shorter than minimum header + GCM tag",
        ));
    }
    if envelope[..4] != ENVELOPE_MAGIC {
        return Err(CryptoError::InvalidEnvelope("invalid envelope magic bytes"));
    }

    let format_version = u16::from_le_bytes([envelope[4], envelope[5]]);
    if format_version != ENVELOPE_FORMAT_VERSION {
        return Err(CryptoError::UnsupportedFormatVersion(format_version));
    }

    let kdf_mode = KdfMode::from_byte(envelope[6])?;

    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&envelope[7..7 + SALT_LEN]);

    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&envelope[7 + SALT_LEN..ENVELOPE_HEADER_LEN]);

    Ok(EnvelopeHeader {
        format_version,
        kdf_mode,
        salt,
        nonce,
    })
}

fn build_aad(format_version: u16, note_id: Uuid) -> [u8; AAD_LEN] {
    let mut aad = [0u8; AAD_LEN];
    aad[0..4].copy_from_slice(&ENVELOPE_MAGIC);
    aad[4..6].copy_from_slice(&format_version.to_le_bytes());
    aad[6..22].copy_from_slice(note_id.as_bytes());
    aad
}

fn encrypt_envelope(
    note_id: Uuid,
    plaintext: &[u8],
    key: &NoteKey,
    kdf_mode: KdfMode,
    salt: [u8; SALT_LEN],
) -> Result<Vec<u8>, CryptoError> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce_bytes).map_err(|err| CryptoError::Rng(err.to_string()))?;

    let cipher =
        Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| CryptoError::EncryptionFailed)?;
    let aad = build_aad(ENVELOPE_FORMAT_VERSION, note_id);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| CryptoError::EncryptionFailed)?;

    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + ciphertext.len());
    out.extend_from_slice(&ENVELOPE_MAGIC);
    out.extend_from_slice(&ENVELOPE_FORMAT_VERSION.to_le_bytes());
    out.push(kdf_mode.as_byte());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn decrypt_with_header(
    note_id: Uuid,
    header: EnvelopeHeader,
    ciphertext_and_tag: &[u8],
    key: &NoteKey,
) -> Result<Vec<u8>, CryptoError> {
    let cipher =
        Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| CryptoError::AuthenticationFailed)?;
    let aad = build_aad(header.format_version, note_id);
    let nonce = Nonce::from_slice(&header.nonce);
    cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext_and_tag,
                aad: &aad,
            },
        )
        .map_err(|_| CryptoError::AuthenticationFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_raw_dek_encrypt_and_decrypt() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let plaintext = b"Sensitive sermon draft & private pastoral notes \xF0\x9F\x94\x92";

        let envelope = encrypt_note(note_id, plaintext, &dek).unwrap();
        assert!(is_encrypted_envelope(&envelope));
        assert_eq!(
            envelope.len(),
            ENVELOPE_HEADER_LEN + plaintext.len() + GCM_TAG_LEN
        );

        let header = inspect_envelope_header(&envelope).unwrap();
        assert_eq!(header.format_version, ENVELOPE_FORMAT_VERSION);
        assert_eq!(header.kdf_mode, KdfMode::RawDek);

        let recovered = decrypt_note(note_id, &envelope, &dek).unwrap();
        assert_eq!(recovered, plaintext);
    }

    #[test]
    fn round_trip_empty_plaintext() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let envelope = encrypt_note(note_id, b"", &dek).unwrap();
        assert_eq!(envelope.len(), MIN_ENVELOPE_LEN);
        let recovered = decrypt_note(note_id, &envelope, &dek).unwrap();
        assert!(recovered.is_empty());
    }

    #[test]
    fn argon2id_kdf_and_passphrase_round_trip() {
        let salt = [0x42u8; SALT_LEN];
        let k1 = derive_kek_argon2id(b"correct horse battery staple", &salt).unwrap();
        let k2 = derive_kek_argon2id(b"correct horse battery staple", &salt).unwrap();
        let k3 = derive_kek_argon2id(b"wrong passphrase", &salt).unwrap();
        assert_eq!(k1.as_bytes(), k2.as_bytes());
        assert_ne!(k1.as_bytes(), k3.as_bytes());
        assert_eq!(format!("{k1:?}"), "NoteKey([REDACTED])");

        let note_id = Uuid::now_v7();
        let envelope =
            encrypt_note_with_passphrase(note_id, b"top secret note", b"vault-pass").unwrap();
        let header = inspect_envelope_header(&envelope).unwrap();
        assert_eq!(header.kdf_mode, KdfMode::Argon2id);

        let decrypted = decrypt_note_with_passphrase(note_id, &envelope, b"vault-pass").unwrap();
        assert_eq!(decrypted, b"top secret note");

        let wrong_pass = decrypt_note_with_passphrase(note_id, &envelope, b"bad-pass");
        assert!(matches!(wrong_pass, Err(CryptoError::AuthenticationFailed)));
    }

    #[test]
    fn flipped_ciphertext_byte_fails_authentication() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let mut envelope = encrypt_note(note_id, b"confidential body text", &dek).unwrap();

        // Flip a byte inside the ciphertext region.
        envelope[ENVELOPE_HEADER_LEN] ^= 0x01;
        let err = decrypt_note(note_id, &envelope, &dek).unwrap_err();
        assert!(matches!(err, CryptoError::AuthenticationFailed));
    }

    #[test]
    fn flipped_gcm_tag_byte_fails_authentication() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let mut envelope = encrypt_note(note_id, b"confidential body text", &dek).unwrap();

        let last = envelope.len() - 1;
        envelope[last] ^= 0x80;
        let err = decrypt_note(note_id, &envelope, &dek).unwrap_err();
        assert!(matches!(err, CryptoError::AuthenticationFailed));
    }

    #[test]
    fn mismatched_note_id_aad_fails_authentication() {
        let note_a = Uuid::now_v7();
        let note_b = Uuid::now_v7();
        assert_ne!(note_a, note_b);

        let dek = NoteKey::generate().unwrap();
        let envelope = encrypt_note(note_a, b"belongs only to note A", &dek).unwrap();

        // Attempting to decrypt note A's envelope under note B must fail loudly.
        let err = decrypt_note(note_b, &envelope, &dek).unwrap_err();
        assert!(matches!(err, CryptoError::AuthenticationFailed));
    }

    #[test]
    fn wrong_key_fails_authentication() {
        let note_id = Uuid::now_v7();
        let dek1 = NoteKey::generate().unwrap();
        let dek2 = NoteKey::generate().unwrap();
        let envelope = encrypt_note(note_id, b"secret", &dek1).unwrap();

        let err = decrypt_note(note_id, &envelope, &dek2).unwrap_err();
        assert!(matches!(err, CryptoError::AuthenticationFailed));
    }

    #[test]
    fn truncated_envelopes_fail_loudly() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let envelope = encrypt_note(note_id, b"hello world", &dek).unwrap();

        for cut in [
            0,
            3,
            4,
            ENVELOPE_HEADER_LEN,
            MIN_ENVELOPE_LEN - 1,
            envelope.len() - 1,
        ] {
            let result = decrypt_note(note_id, &envelope[..cut], &dek);
            assert!(result.is_err(), "expected truncation at byte {cut} to fail");
        }
    }

    #[test]
    fn tampered_format_version_rejected() {
        let note_id = Uuid::now_v7();
        let dek = NoteKey::generate().unwrap();
        let mut envelope = encrypt_note(note_id, b"versioned payload", &dek).unwrap();

        // Tamper with FormatVer from 1 to 2.
        envelope[4] = 2;
        envelope[5] = 0;
        let err = decrypt_note(note_id, &envelope, &dek).unwrap_err();
        assert!(matches!(err, CryptoError::UnsupportedFormatVersion(2)));
    }

    #[test]
    fn decrypt_note_rejects_argon2id_envelope_and_empty_passphrase_rejected() {
        let note_id = Uuid::now_v7();
        assert!(matches!(
            encrypt_note_with_passphrase(note_id, b"secret", b""),
            Err(CryptoError::EmptyPassphrase)
        ));

        let envelope = encrypt_note_with_passphrase(note_id, b"secret", b"non-empty-pass").unwrap();
        let dek = NoteKey::generate().unwrap();
        assert!(matches!(
            decrypt_note(note_id, &envelope, &dek),
            Err(CryptoError::KdfModeMismatch {
                expected: KdfMode::RawDek,
                actual: KdfMode::Argon2id
            })
        ));
    }
}
