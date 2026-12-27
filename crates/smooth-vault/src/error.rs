//! Vault errors. No variant ever carries a secret value.

use std::path::PathBuf;

/// Everything the vault can refuse or fail at.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    /// No vault at this directory yet.
    #[error("no vault at {0} (run `th vault init`)")]
    NotInitialised(PathBuf),
    /// `init` on a directory that already holds one.
    #[error("a vault already exists at {0}")]
    AlreadyInitialised(PathBuf),
    /// Wrong passphrase, or the wrapped key was replaced or damaged. The two
    /// are indistinguishable by design.
    #[error("wrong passphrase or recovery code, or the vault key file is damaged")]
    WrongPassphrase,
    /// A file failed authentication: damaged, truncated, renamed over another
    /// item, or written with a different key.
    #[error("{0} failed authentication (damaged, or not written by this vault)")]
    Tampered(String),
    /// A file is not in a format this build reads.
    #[error("{0}: unsupported format")]
    Format(String),
    /// KDF parameters outside what this build will run.
    #[error("vault key-derivation parameters are out of range: {0}")]
    Kdf(String),
    /// The item does not exist.
    #[error("no item {0}")]
    NotFound(String),
    /// The item broke a rule (empty title, login without an origin, …).
    #[error("invalid item: {0}")]
    Invalid(String),
    /// An origin that can't be used for filling.
    #[error("invalid origin `{input}`: {reason}")]
    Origin {
        /// What was given.
        input: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// A TOTP seed or `otpauth://` URI that doesn't parse.
    #[error("invalid TOTP seed: {0}")]
    Totp(&'static str),
    /// A file to import that isn't what it claims to be.
    #[error("import failed: {0}")]
    Import(String),
    /// Filesystem failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Shorthand.
pub type Result<T> = std::result::Result<T, VaultError>;
