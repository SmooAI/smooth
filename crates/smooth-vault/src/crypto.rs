//! The only cryptography in the vault, and all of it standard.
//!
//! - **Files**: XChaCha20-Poly1305. Each blob is `MAGIC || nonce(24) || ct`,
//!   with a fresh random nonce. A 192-bit random nonce needs no counter, which
//!   matters because two devices write the same folder without talking.
//! - **Associated data** binds a blob to its role and name (`item/<uuid>`,
//!   `key/<vault id>`), so a file copied over another one fails to open
//!   instead of silently becoming that item.
//! - **Passphrase**: Argon2id derives a key-encryption key that wraps the
//!   random vault key. Changing the passphrase re-wraps one small file.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::rand_core::RngCore as _;
use chacha20poly1305::aead::{Aead as _, AeadCore as _, KeyInit as _, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Result, VaultError};

/// Leading bytes of every encrypted blob: format tag plus version.
const MAGIC: &[u8; 5] = b"SVLT\x01";
const NONCE_LEN: usize = 24;
/// Characters in a recovery code, five bits each, without the dashes.
const RECOVERY_CODE_CHARS: usize = 32;
/// Bytes of salt for the passphrase KDF.
pub const SALT_LEN: usize = 16;

/// A 256-bit symmetric key, wiped when dropped. Never `Debug`-printed.
#[derive(Clone)]
pub struct VaultKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultKey(••••)")
    }
}

impl VaultKey {
    /// A fresh random key from the OS.
    #[must_use]
    pub fn generate() -> Self {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        Self(bytes)
    }

    /// Wrap existing key bytes (a key read back from the OS keychain).
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The raw bytes, for handing to the OS keychain. Nothing else should call this.
    #[must_use]
    pub fn expose_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.0.as_ref().into())
    }
}

/// Encrypt `plaintext` under `key`, bound to `aad`.
///
/// # Errors
/// Only if the cipher itself fails, which for these sizes it does not.
pub fn seal(key: &VaultKey, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = key
        .cipher()
        .encrypt(&nonce, Payload { msg: plaintext, aad })
        .map_err(|_| VaultError::Format("encryption failed".into()))?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypt a blob made by [`seal`] with the same key and `aad`. `what` names
/// the file in the error.
///
/// # Errors
/// [`VaultError::Format`] for a blob that isn't ours; [`VaultError::Tampered`]
/// when authentication fails (wrong key, wrong `aad`, or any changed byte).
pub fn open(key: &VaultKey, aad: &[u8], blob: &[u8], what: &str) -> Result<Zeroizing<Vec<u8>>> {
    let rest = blob.strip_prefix(MAGIC.as_slice()).ok_or_else(|| VaultError::Format(what.to_owned()))?;
    if rest.len() < NONCE_LEN {
        return Err(VaultError::Format(what.to_owned()));
    }
    let (nonce, ct) = rest.split_at(NONCE_LEN);
    key.cipher()
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad })
        .map(Zeroizing::new)
        .map_err(|_| VaultError::Tampered(what.to_owned()))
}

/// Argon2id cost parameters, stored in the clear beside the wrapped key.
///
/// They are not authenticated and don't need to be: changing them only makes
/// the derived key wrong, so the unwrap fails. The upper bounds exist because
/// the file can arrive from a sync folder, and a hostile `m_kib` would
/// otherwise make `unlock` allocate whatever it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl Default for KdfParams {
    /// 64 MiB, 3 passes, 1 lane: well above the OWASP floor, about a quarter
    /// of a second on a laptop.
    fn default() -> Self {
        Self { m_kib: 64 * 1024, t: 3, p: 1 }
    }
}

impl KdfParams {
    const MAX_M_KIB: u32 = 1024 * 1024;
    const MAX_T: u32 = 16;
    const MAX_P: u32 = 8;

    /// Cheap parameters for tests. Never use for a real vault.
    #[must_use]
    pub const fn insecure_fast() -> Self {
        Self { m_kib: 64, t: 1, p: 1 }
    }

    fn checked(self) -> Result<Params> {
        if self.m_kib > Self::MAX_M_KIB || self.t > Self::MAX_T || self.p > Self::MAX_P {
            return Err(VaultError::Kdf(format!("m={} KiB, t={}, p={}", self.m_kib, self.t, self.p)));
        }
        Params::new(self.m_kib, self.t, self.p, Some(32)).map_err(|e| VaultError::Kdf(e.to_string()))
    }
}

/// Derive the key-encryption key from a recovery code (ADR-020).
///
/// The code is 160 random bits, so guessing it is hopeless and no slow hash is needed.
/// `SmoothFlow Guard` writes vaults like this; `GuardTests/VaultTests.swift`
/// and `tests/guard_format.rs` hold the two sides to the same bytes.
///
/// # Errors
/// [`VaultError::WrongPassphrase`] when it isn't shaped like a recovery code.
pub fn derive_from_recovery_code(code: &str, salt: &[u8]) -> Result<VaultKey> {
    let code = normalise_recovery_code(code).ok_or(VaultError::WrongPassphrase)?;
    let mut out = Zeroizing::new([0_u8; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), code.as_bytes())
        .expand(b"smooth-vault/v1/recovery", out.as_mut())
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(VaultKey(out))
}

/// Crockford base32 as a person copies it: any case, spaces and dashes, and the
/// letters that look like digits. `None` unless 32 characters are left.
fn normalise_recovery_code(code: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(RECOVERY_CODE_CHARS));
    for c in code.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !(c.is_ascii_digit() || c.is_ascii_uppercase()) || c == 'U' || out.len() == RECOVERY_CODE_CHARS {
            return None;
        }
        out.push(c);
    }
    (out.len() == RECOVERY_CODE_CHARS).then_some(out)
}

/// Fresh random salt for [`derive`].
#[must_use]
pub fn new_salt() -> [u8; SALT_LEN] {
    let mut salt = [0_u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    salt
}

/// Derive the key-encryption key from a passphrase.
///
/// # Errors
/// [`VaultError::Kdf`] when the parameters are out of range.
pub fn derive(passphrase: &str, salt: &[u8], params: KdfParams) -> Result<VaultKey> {
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params.checked()?);
    let mut out = Zeroizing::new([0_u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(VaultKey(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_code_reads_the_same_however_it_was_copied() {
        let plain = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        let want = *derive_from_recovery_code(plain, b"salt").unwrap().expose_bytes();
        for copied in ["0123-4567-89AB-CDEF-GHJK-MNPQ-RSTV-WXYZ", " oi23 4567 89ab cdef ghjk mnpq rstv wxyz\n"] {
            assert_eq!(derive_from_recovery_code(copied, b"salt").unwrap().expose_bytes(), &want);
        }
        assert_ne!(derive_from_recovery_code(plain, b"pepper").unwrap().expose_bytes(), &want);
        for wrong in [
            "",
            "0123",
            "0123456789ABCDEFGHJKMNPQRSTVWXYU",
            "0123456789ABCDEFGHJKMNPQRSTVWXYZ0",
            "0123456789ABCDEFGHJKMNPQRSTVWXYé",
        ] {
            assert!(matches!(derive_from_recovery_code(wrong, b"salt"), Err(VaultError::WrongPassphrase)), "{wrong}");
        }
    }

    #[test]
    fn seal_then_open_round_trips() {
        let key = VaultKey::generate();
        let blob = seal(&key, b"item/a", b"hunter2").unwrap();
        assert_eq!(open(&key, b"item/a", &blob, "a").unwrap().as_slice(), b"hunter2");
    }

    #[test]
    fn the_blob_never_contains_the_plaintext_and_nonces_differ() {
        let key = VaultKey::generate();
        let a = seal(&key, b"x", b"correct horse battery staple").unwrap();
        let b = seal(&key, b"x", b"correct horse battery staple").unwrap();
        assert!(!a.windows(7).any(|w| w == b"correct"));
        assert_ne!(a, b, "a fresh nonce per seal");
    }

    #[test]
    fn a_different_key_fails_authentication() {
        let blob = seal(&VaultKey::generate(), b"x", b"s").unwrap();
        assert!(matches!(open(&VaultKey::generate(), b"x", &blob, "f"), Err(VaultError::Tampered(_))));
    }

    #[test]
    fn different_associated_data_fails_so_a_file_cannot_pose_as_another() {
        let key = VaultKey::generate();
        let blob = seal(&key, b"item/a", b"s").unwrap();
        assert!(matches!(open(&key, b"item/b", &blob, "f"), Err(VaultError::Tampered(_))));
    }

    #[test]
    fn every_single_flipped_byte_is_rejected() {
        let key = VaultKey::generate();
        let blob = seal(&key, b"x", b"secret").unwrap();
        for i in 0..blob.len() {
            let mut bad = blob.clone();
            bad[i] ^= 0x01;
            assert!(open(&key, b"x", &bad, "f").is_err(), "byte {i} flipped was accepted");
        }
    }

    #[test]
    fn truncated_empty_and_foreign_blobs_are_format_errors() {
        let key = VaultKey::generate();
        let blob = seal(&key, b"x", b"secret").unwrap();
        assert!(matches!(open(&key, b"x", b"", "f"), Err(VaultError::Format(_))));
        assert!(matches!(open(&key, b"x", b"not a vault file", "f"), Err(VaultError::Format(_))));
        assert!(matches!(open(&key, b"x", &blob[..MAGIC.len() + 3], "f"), Err(VaultError::Format(_))));
        assert!(open(&key, b"x", &blob[..blob.len() - 1], "f").is_err());
    }

    #[test]
    fn derive_is_deterministic_and_depends_on_passphrase_salt_and_cost() {
        let p = KdfParams::insecure_fast();
        let salt = [7_u8; SALT_LEN];
        let k = derive("pw", &salt, p).unwrap();
        assert_eq!(k.expose_bytes(), derive("pw", &salt, p).unwrap().expose_bytes());
        assert_ne!(k.expose_bytes(), derive("pW", &salt, p).unwrap().expose_bytes());
        assert_ne!(k.expose_bytes(), derive("pw", &[8_u8; SALT_LEN], p).unwrap().expose_bytes());
        assert_ne!(k.expose_bytes(), derive("pw", &salt, KdfParams { t: 2, ..p }).unwrap().expose_bytes());
    }

    #[test]
    fn hostile_kdf_parameters_are_refused_before_any_allocation() {
        let salt = [0_u8; SALT_LEN];
        for bad in [
            KdfParams { m_kib: u32::MAX, t: 1, p: 1 },
            KdfParams { m_kib: 64, t: 1000, p: 1 },
            KdfParams { m_kib: 64, t: 1, p: 64 },
            KdfParams { m_kib: 0, t: 1, p: 1 },
            KdfParams { m_kib: 64, t: 0, p: 1 },
        ] {
            assert!(matches!(derive("pw", &salt, bad), Err(VaultError::Kdf(_))), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_key_never_prints_its_bytes() {
        let key = VaultKey::from_bytes([0xAB; 32]);
        assert_eq!(format!("{key:?}"), "VaultKey(••••)");
    }
}
