//! Smooth Vault — credentials an agent can use but never read (ADR-015).
//!
//! A local-first encrypted store for website logins, authenticator seeds,
//! payment cards and addresses. This crate is the storage half: the file
//! format, the cryptography, origin matching, one-time codes and import. It
//! has no network code and no platform code, so it builds everywhere `th` does.
//!
//! What it deliberately does not contain is any way to hand a secret to a
//! caller as text for display. Secrets leave through [`Secret::expose`] at the
//! single point where the broker passes them to the browser extension;
//! listings and tool results are built from [`ItemSummary`].

pub mod crypto;
pub mod error;
pub mod fsio;
pub mod import;
pub mod item;
pub mod origin;
pub mod store;
pub mod totp;

pub use crypto::{KdfParams, VaultKey};
pub use error::{Result, VaultError};
pub use item::{Address, Body, Card, Item, ItemSummary, Login, Secret};
pub use origin::Origin;
pub use store::{default_dir, Conflict, ConflictKind, Listing, Resolution, Vault, MIN_PASSPHRASE_CHARS};
pub use totp::Totp;
