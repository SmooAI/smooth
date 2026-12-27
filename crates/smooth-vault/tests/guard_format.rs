//! SmoothFlow Guard (Swift, `apps/smoothflow/Guard/Vault`) reads and writes the
//! same vaults as this crate (ADR-020). Each side opens one the other made.
//! Everything in the fixtures is made up.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]

use std::path::{Path, PathBuf};

use smooth_vault::{Body, KdfParams, Origin, Vault, VaultError, VaultKey};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn check(vault: &Vault) {
    let item = vault.find("Test Shop").unwrap();
    assert!(item.allows(&Origin::parse("https://shop.example.test:8443").unwrap()));
    assert!(!item.allows(&Origin::parse("https://shop.example.test").unwrap()));
    let Body::Login(login) = &item.body else { panic!("not a login") };
    assert_eq!((login.username.as_str(), login.password.expose()), ("ada@example.test", "not a real pässword"));
    // RFC 6238's own seed and answer.
    assert_eq!(login.totp.as_ref().unwrap().code_at(59), "94287082");
}

#[test]
fn a_vault_the_guard_made_opens_with_its_recovery_code() {
    let code = std::fs::read_to_string(fixture("guard/recovery-code.txt")).unwrap();
    let vault = Vault::unlock(&fixture("guard"), &code).unwrap();
    check(&vault);
    assert!(vault.list().unwrap().unreadable.is_empty());
    let wrong = "0000-0000-0000-0000-0000-0000-0000-0000";
    assert!(matches!(Vault::unlock(&fixture("guard"), wrong), Err(VaultError::WrongPassphrase)));
    assert!(matches!(
        Vault::unlock(&fixture("guard"), "a passphrase, not a code"),
        Err(VaultError::WrongPassphrase)
    ));
}

#[test]
fn passwd_turns_a_recovery_code_into_a_passphrase_and_keeps_the_key() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(fixture("guard/vault.toml"), dir.path().join("vault.toml")).unwrap();
    let code = std::fs::read_to_string(fixture("guard/recovery-code.txt")).unwrap();
    let vault = Vault::unlock(dir.path(), &code).unwrap();
    vault.change_passphrase("correct horse battery", KdfParams::insecure_fast()).unwrap();
    let again = Vault::unlock(dir.path(), "correct horse battery").unwrap();
    assert_eq!(again.key().expose_bytes(), vault.key().expose_bytes(), "Touch ID on the Mac keeps working");
}

/// The other half is `GuardTests/VaultTests.swift`.
#[test]
fn the_vault_the_guards_tests_read_is_sound() {
    let key: [u8; 32] = data_encoding::HEXLOWER
        .decode(std::fs::read_to_string(fixture("th/key.txt")).unwrap().trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    check(&Vault::unlock_with_key(&fixture("th"), VaultKey::from_bytes(key)).unwrap());
}
