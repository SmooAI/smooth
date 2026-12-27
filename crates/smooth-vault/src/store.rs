//! The vault on disk.
//!
//! ```text
//! <dir>/vault.toml          format, vault id, KDF parameters, salt, wrapped key
//! <dir>/items/<uuid>.enc    one encrypted item each
//! ```
//!
//! One file per item is what makes folder sync (Dropbox, Google Drive, iCloud,
//! Syncthing) safe: two devices editing different items never touch the same
//! file, and a clash on one item produces a "conflicted copy" of that item
//! only, which [`Vault::conflicts`] finds and [`Vault::resolve_conflicts`]
//! settles. File names are random ids, so the sync provider learns how many
//! items exist and nothing about what they are.
//!
//! `vault.toml` is a single file so that changing the passphrase (new salt and
//! new wrapped key together) is one atomic rename.

use std::path::{Path, PathBuf};

use data_encoding::BASE64;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::crypto::{self, KdfParams, VaultKey};
use crate::error::{Result, VaultError};
use crate::fsio;
use crate::item::{Item, ItemSummary};
use crate::origin::Origin;

const META_FILE: &str = "vault.toml";
const ITEMS_DIR: &str = "items";
const ITEM_EXT: &str = ".enc";
const FORMAT: u32 = 1;
const KDF_NAME: &str = "argon2id";
/// A vault SmoothFlow Guard made: its key opens with a recovery code (ADR-020).
const RECOVERY_KDF_NAME: &str = "hkdf-sha256";
const CHECK_PLAINTEXT: &[u8] = b"smooth-vault";
/// Shortest passphrase `init` and `change_passphrase` accept.
pub const MIN_PASSPHRASE_CHARS: usize = 8;
const UUID_LEN: usize = 36;

#[derive(Debug, Serialize, Deserialize)]
struct Meta {
    format: u32,
    vault_id: Uuid,
    kdf: KdfMeta,
    /// The vault key, encrypted under the passphrase-derived key.
    wrapped_key: String,
    /// A fixed string encrypted under the vault key, so a key from the OS
    /// keychain can be verified without the passphrase.
    check: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct KdfMeta {
    algorithm: String,
    /// Only for `argon2id`.
    #[serde(flatten)]
    params: Option<KdfParams>,
    salt: String,
}

/// An unlocked vault: the directory plus the key, held in memory.
#[derive(Debug)]
pub struct Vault {
    dir: PathBuf,
    id: Uuid,
    key: VaultKey,
}

/// What [`Vault::list`] found.
#[derive(Debug, Default)]
pub struct Listing {
    /// Readable items, sorted by title.
    pub items: Vec<Item>,
    /// Item files that failed to decrypt or parse, by file name. One damaged
    /// file must not hide every other item.
    pub unreadable: Vec<String>,
}

/// How a stray file in `items/` relates to the item it is a copy of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    /// Changed more recently than the item in place.
    Newer,
    /// Older than the item in place.
    Older,
    /// Same contents as the item in place.
    Same,
    /// The item itself is missing; this is the only copy.
    OnlyCopy,
    /// Not decryptable as that item, or not named like an item at all.
    Unreadable,
}

/// A file a sync client left beside the items, e.g.
/// `<uuid> (conflicted copy 2026-11-27).enc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// File name within `items/`.
    pub file: String,
    /// The item it is a copy of, when the name starts with an item id.
    pub id: Option<Uuid>,
    /// Title of the copy, when readable.
    pub title: Option<String>,
    /// How it compares with the item in place.
    pub kind: ConflictKind,
}

/// What [`Vault::resolve_conflicts`] did with one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The copy replaced (or became) the item, then was deleted.
    Adopted,
    /// The copy was redundant and was deleted.
    Discarded,
    /// Left alone for a person to look at.
    Kept,
}

/// `$SMOOTH_HOME/vault`, else `~/.smooth/vault`.
#[must_use]
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("SMOOTH_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| dirs_next::home_dir().map(|h| h.join(".smooth")))
        .map(|base| base.join("vault"))
}

impl Vault {
    /// Whether `dir` holds a vault.
    #[must_use]
    pub fn exists(dir: &Path) -> bool {
        dir.join(META_FILE).is_file()
    }

    /// Create a vault in `dir` protected by `passphrase`.
    ///
    /// # Errors
    /// [`VaultError::AlreadyInitialised`] if one is there (including items
    /// from a sync that hasn't delivered `vault.toml` yet, which a second
    /// `init` would orphan); [`VaultError::Invalid`] for a short passphrase.
    pub fn init(dir: &Path, passphrase: &str, params: KdfParams) -> Result<Self> {
        if Self::exists(dir) || dir.join(ITEMS_DIR).read_dir().is_ok_and(|mut d| d.next().is_some()) {
            return Err(VaultError::AlreadyInitialised(dir.to_owned()));
        }
        check_passphrase(passphrase)?;
        let vault = Self {
            dir: dir.to_owned(),
            id: Uuid::new_v4(),
            key: VaultKey::generate(),
        };
        fsio::create_private_dir(&vault.items_dir())?;
        vault.write_meta(passphrase, params)?;
        Ok(vault)
    }

    /// Unlock with the passphrase, or the recovery code of a vault SmoothFlow made.
    ///
    /// # Errors
    /// [`VaultError::NotInitialised`], [`VaultError::WrongPassphrase`], or a
    /// format/KDF error for a `vault.toml` this build won't read.
    pub fn unlock(dir: &Path, passphrase: &str) -> Result<Self> {
        let meta = read_meta(dir)?;
        let salt = decode(&meta.kdf.salt, "salt")?;
        let kek = match meta.kdf.params {
            _ if meta.kdf.algorithm == RECOVERY_KDF_NAME => crypto::derive_from_recovery_code(passphrase, &salt)?,
            Some(params) => crypto::derive(passphrase, &salt, params)?,
            None => return Err(VaultError::Format(META_FILE.into())),
        };
        let wrapped = decode(&meta.wrapped_key, "wrapped_key")?;
        let bytes = crypto::open(&kek, &key_aad(meta.vault_id), &wrapped, META_FILE).map_err(|_| VaultError::WrongPassphrase)?;
        let key: [u8; 32] = bytes.as_slice().try_into().map_err(|_| VaultError::Format(META_FILE.into()))?;
        Ok(Self {
            dir: dir.to_owned(),
            id: meta.vault_id,
            key: VaultKey::from_bytes(key),
        })
    }

    /// Unlock with the vault key itself (held by the OS keychain), verified
    /// against the vault before use.
    ///
    /// # Errors
    /// [`VaultError::NotInitialised`], or [`VaultError::WrongPassphrase`] when
    /// the key doesn't belong to this vault.
    pub fn unlock_with_key(dir: &Path, key: VaultKey) -> Result<Self> {
        let meta = read_meta(dir)?;
        let check = decode(&meta.check, "check")?;
        let plain = crypto::open(&key, &check_aad(meta.vault_id), &check, META_FILE).map_err(|_| VaultError::WrongPassphrase)?;
        if plain.as_slice() != CHECK_PLAINTEXT {
            return Err(VaultError::WrongPassphrase);
        }
        Ok(Self {
            dir: dir.to_owned(),
            id: meta.vault_id,
            key,
        })
    }

    /// Replace the passphrase. Items are untouched: only the wrapped key changes.
    ///
    /// # Errors
    /// [`VaultError::Invalid`] for a short passphrase, or an IO failure.
    pub fn change_passphrase(&self, new_passphrase: &str, params: KdfParams) -> Result<()> {
        check_passphrase(new_passphrase)?;
        self.write_meta(new_passphrase, params)
    }

    fn write_meta(&self, passphrase: &str, params: KdfParams) -> Result<()> {
        let salt = crypto::new_salt();
        let kek = crypto::derive(passphrase, &salt, params)?;
        let meta = Meta {
            format: FORMAT,
            vault_id: self.id,
            kdf: KdfMeta {
                algorithm: KDF_NAME.into(),
                params: Some(params),
                salt: BASE64.encode(&salt),
            },
            wrapped_key: BASE64.encode(&crypto::seal(&kek, &key_aad(self.id), self.key.expose_bytes())?),
            check: BASE64.encode(&crypto::seal(&self.key, &check_aad(self.id), CHECK_PLAINTEXT)?),
        };
        let text = toml::to_string_pretty(&meta).map_err(|e| VaultError::Format(e.to_string()))?;
        fsio::write_private(&self.dir.join(META_FILE), text)?;
        Ok(())
    }

    /// The vault directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The vault's id.
    #[must_use]
    pub const fn id(&self) -> Uuid {
        self.id
    }

    /// The vault key, for storing in the OS keychain. Nothing else should call this.
    #[must_use]
    pub const fn key(&self) -> &VaultKey {
        &self.key
    }

    fn items_dir(&self) -> PathBuf {
        self.dir.join(ITEMS_DIR)
    }

    fn item_path(&self, id: Uuid) -> PathBuf {
        self.items_dir().join(format!("{id}{ITEM_EXT}"))
    }

    fn item_aad(&self, id: Uuid) -> Vec<u8> {
        format!("smooth-vault/v{FORMAT}/{}/item/{id}", self.id).into_bytes()
    }

    /// Store an item, replacing any with the same id.
    ///
    /// # Errors
    /// [`VaultError::Invalid`] when the item breaks a rule, or an IO failure.
    pub fn put(&self, item: &Item) -> Result<()> {
        item.validate()?;
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(item).map_err(|e| VaultError::Format(e.to_string()))?);
        let blob = crypto::seal(&self.key, &self.item_aad(item.id), &plain)?;
        fsio::write_private(&self.item_path(item.id), blob)?;
        Ok(())
    }

    /// Read one item.
    ///
    /// # Errors
    /// [`VaultError::NotFound`], or [`VaultError::Tampered`] / [`VaultError::Format`]
    /// when the file isn't that item written by this vault.
    pub fn get(&self, id: Uuid) -> Result<Item> {
        let path = self.item_path(id);
        let blob = match std::fs::read(&path) {
            Ok(blob) => blob,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(VaultError::NotFound(id.to_string())),
            Err(e) => return Err(e.into()),
        };
        self.open_item(id, &blob, &format!("{id}{ITEM_EXT}"))
    }

    fn open_item(&self, id: Uuid, blob: &[u8], what: &str) -> Result<Item> {
        let plain = crypto::open(&self.key, &self.item_aad(id), blob, what)?;
        let item: Item = serde_json::from_slice(&plain).map_err(|_| VaultError::Format(what.to_owned()))?;
        if item.id != id {
            return Err(VaultError::Tampered(what.to_owned()));
        }
        Ok(item)
    }

    /// Delete an item. Returns whether it existed.
    ///
    /// # Errors
    /// An IO failure other than the file already being gone.
    pub fn remove(&self, id: Uuid) -> Result<bool> {
        match std::fs::remove_file(self.item_path(id)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Every item, sorted by title, plus the names of files that wouldn't open.
    ///
    /// # Errors
    /// The items directory can't be read.
    pub fn list(&self) -> Result<Listing> {
        let mut listing = Listing::default();
        for name in self.file_names()? {
            let Some(id) = canonical_id(&name) else { continue };
            match self.get(id) {
                Ok(item) => listing.items.push(item),
                Err(_) => listing.unreadable.push(name),
            }
        }
        listing
            .items
            .sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then(a.id.cmp(&b.id)));
        Ok(listing)
    }

    /// The secret-free view of every item.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub fn summaries(&self) -> Result<Vec<ItemSummary>> {
        Ok(self.list()?.items.iter().map(Item::summary).collect())
    }

    /// Items that may be filled on a page with this origin.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub fn for_origin(&self, origin: &Origin) -> Result<Vec<Item>> {
        Ok(self.list()?.items.into_iter().filter(|item| item.allows(origin)).collect())
    }

    /// Resolve what a person typed to exactly one item: a full id, an id
    /// prefix of at least 4 characters, or a title (case-insensitive).
    ///
    /// # Errors
    /// [`VaultError::NotFound`] for no match, [`VaultError::Invalid`] for several.
    pub fn find(&self, query: &str) -> Result<Item> {
        let needle = query.trim().to_lowercase();
        let items = self.list()?.items;
        let by_id = |item: &&Item| needle.len() >= 4 && item.id.to_string().starts_with(&needle);
        let mut matches: Vec<&Item> = items.iter().filter(by_id).collect();
        if matches.is_empty() {
            matches = items.iter().filter(|item| item.title.to_lowercase() == needle).collect();
        }
        match matches.as_slice() {
            [] => Err(VaultError::NotFound(query.to_owned())),
            [one] => Ok((*one).clone()),
            many => Err(VaultError::Invalid(format!(
                "`{query}` matches {} items; use an id: {}",
                many.len(),
                many.iter().map(|i| i.id.to_string()[..8].to_owned()).collect::<Vec<_>>().join(", ")
            ))),
        }
    }

    fn file_names(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let entries = match std::fs::read_dir(self.items_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// Files in `items/` that aren't an item in place: copies a sync client
    /// made when two devices changed the same item, and anything else that
    /// doesn't belong. Hidden files (sync metadata, in-flight temp files) are
    /// ignored.
    ///
    /// # Errors
    /// The items directory can't be read.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        let mut found = Vec::new();
        for file in self.file_names()? {
            if file.starts_with('.') || canonical_id(&file).is_some() {
                continue;
            }
            let id = leading_id(&file);
            let copy = id.and_then(|id| {
                std::fs::read(self.items_dir().join(&file))
                    .ok()
                    .and_then(|blob| self.open_item(id, &blob, &file).ok())
            });
            let kind = match (&copy, id.map(|id| self.get(id))) {
                (Some(copy), Some(Ok(current))) => match copy.updated_at.cmp(&current.updated_at) {
                    _ if *copy == current => ConflictKind::Same,
                    std::cmp::Ordering::Greater => ConflictKind::Newer,
                    _ => ConflictKind::Older,
                },
                (Some(_), Some(Err(VaultError::NotFound(_)))) => ConflictKind::OnlyCopy,
                _ => ConflictKind::Unreadable,
            };
            found.push(Conflict {
                file,
                id,
                title: copy.map(|c| c.title),
                kind,
            });
        }
        Ok(found)
    }

    /// Settle every conflict that has a safe answer: a newer or sole copy
    /// becomes the item, an older or identical copy is deleted. Anything
    /// unreadable is left for a person.
    ///
    /// # Errors
    /// An IO failure while adopting or deleting a copy.
    pub fn resolve_conflicts(&self) -> Result<Vec<(Conflict, Resolution)>> {
        let mut done = Vec::new();
        for conflict in self.conflicts()? {
            let path = self.items_dir().join(&conflict.file);
            let resolution = match (conflict.kind, conflict.id) {
                (ConflictKind::Newer | ConflictKind::OnlyCopy, Some(id)) => {
                    let item = self.open_item(id, &std::fs::read(&path)?, &conflict.file)?;
                    self.put(&item)?;
                    std::fs::remove_file(&path)?;
                    Resolution::Adopted
                }
                (ConflictKind::Older | ConflictKind::Same, _) => {
                    std::fs::remove_file(&path)?;
                    Resolution::Discarded
                }
                _ => Resolution::Kept,
            };
            done.push((conflict, resolution));
        }
        Ok(done)
    }
}

fn check_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(VaultError::Invalid(format!("passphrase must be at least {MIN_PASSPHRASE_CHARS} characters")));
    }
    Ok(())
}

fn read_meta(dir: &Path) -> Result<Meta> {
    let text = match std::fs::read_to_string(dir.join(META_FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(VaultError::NotInitialised(dir.to_owned())),
        Err(e) => return Err(e.into()),
    };
    let meta: Meta = toml::from_str(&text).map_err(|_| VaultError::Format(META_FILE.into()))?;
    if meta.format != FORMAT || ![KDF_NAME, RECOVERY_KDF_NAME].contains(&meta.kdf.algorithm.as_str()) {
        return Err(VaultError::Format(format!("{META_FILE} (format {}, kdf {})", meta.format, meta.kdf.algorithm)));
    }
    Ok(meta)
}

fn decode(value: &str, field: &str) -> Result<Vec<u8>> {
    BASE64
        .decode(value.as_bytes())
        .map_err(|_| VaultError::Format(format!("{META_FILE} ({field})")))
}

fn key_aad(vault_id: Uuid) -> Vec<u8> {
    format!("smooth-vault/v{FORMAT}/{vault_id}/key").into_bytes()
}

fn check_aad(vault_id: Uuid) -> Vec<u8> {
    format!("smooth-vault/v{FORMAT}/{vault_id}/check").into_bytes()
}

/// The id of a file named exactly `<uuid>.enc`.
fn canonical_id(name: &str) -> Option<Uuid> {
    let stem = name.strip_suffix(ITEM_EXT)?;
    (stem.len() == UUID_LEN).then(|| leading_id(stem)).flatten()
}

/// The item id a file name starts with, in the exact form the vault writes.
fn leading_id(name: &str) -> Option<Uuid> {
    let head = name.get(..UUID_LEN)?;
    Uuid::parse_str(head).ok().filter(|id| id.to_string() == head)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::item::tests::{card, login};

    const PASS: &str = "correct horse battery";

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::init(dir.path(), PASS, KdfParams::insecure_fast()).unwrap();
        (dir, vault)
    }

    fn every_file(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(every_file(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    #[test]
    fn items_survive_lock_and_unlock() {
        let (dir, vault) = new_vault();
        let item = login("GitHub", "github.com", "ada", "hunter2");
        vault.put(&item).unwrap();
        drop(vault);
        let again = Vault::unlock(dir.path(), PASS).unwrap();
        assert_eq!(again.get(item.id).unwrap(), item);
        assert_eq!(again.list().unwrap().items, vec![item]);
    }

    #[test]
    fn wrong_passphrase_and_missing_vault_are_distinct_errors() {
        let (dir, _vault) = new_vault();
        assert!(matches!(Vault::unlock(dir.path(), "correct horse batterY"), Err(VaultError::WrongPassphrase)));
        assert!(matches!(Vault::unlock(dir.path(), ""), Err(VaultError::WrongPassphrase)));
        let empty = tempfile::tempdir().unwrap();
        assert!(matches!(Vault::unlock(empty.path(), PASS), Err(VaultError::NotInitialised(_))));
        assert!(!Vault::exists(empty.path()));
        assert!(Vault::exists(dir.path()));
    }

    #[test]
    fn init_refuses_an_existing_vault_a_half_synced_one_and_a_short_passphrase() {
        let (dir, _vault) = new_vault();
        assert!(matches!(
            Vault::init(dir.path(), PASS, KdfParams::insecure_fast()),
            Err(VaultError::AlreadyInitialised(_))
        ));

        // A sync folder that has delivered items but not vault.toml yet.
        let partial = tempfile::tempdir().unwrap();
        std::fs::create_dir(partial.path().join(ITEMS_DIR)).unwrap();
        std::fs::write(partial.path().join(ITEMS_DIR).join("x.enc"), b"x").unwrap();
        assert!(matches!(
            Vault::init(partial.path(), PASS, KdfParams::insecure_fast()),
            Err(VaultError::AlreadyInitialised(_))
        ));

        let fresh = tempfile::tempdir().unwrap();
        assert!(matches!(
            Vault::init(fresh.path(), "short", KdfParams::insecure_fast()),
            Err(VaultError::Invalid(_))
        ));
        assert!(!Vault::exists(fresh.path()), "a refused init leaves nothing behind");
    }

    #[test]
    fn no_secret_or_site_name_appears_in_any_file_or_file_name() {
        let (dir, vault) = new_vault();
        vault.put(&login("GitHub Work", "github.com", "ada@example.com", "hunter2-PASSWORD")).unwrap();
        vault.put(&card()).unwrap();
        for path in every_file(dir.path()) {
            let mut haystack = std::fs::read(&path).unwrap();
            haystack.extend_from_slice(path.to_string_lossy().as_bytes());
            for needle in ["hunter2-PASSWORD", "github", "GitHub", "ada@example.com", "4242424242424242", "Lovelace", PASS] {
                assert!(
                    !haystack.windows(needle.len()).any(|w| w == needle.as_bytes()),
                    "{needle} found in {}",
                    path.display()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn every_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, vault) = new_vault();
        vault.put(&card()).unwrap();
        for path in every_file(dir.path()) {
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "{}", path.display());
        }
        assert_eq!(std::fs::metadata(dir.path().join(ITEMS_DIR)).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn an_item_file_renamed_over_another_is_rejected() {
        let (_dir, vault) = new_vault();
        let (a, b) = (login("A", "a.test", "u", "password-a"), login("B", "b.test", "u", "password-b"));
        vault.put(&a).unwrap();
        vault.put(&b).unwrap();
        // The attack: make the trusted site's item carry the other password.
        std::fs::copy(vault.item_path(b.id), vault.item_path(a.id)).unwrap();
        assert!(matches!(vault.get(a.id), Err(VaultError::Tampered(_))));
        let listing = vault.list().unwrap();
        assert_eq!(listing.items, vec![b]);
        assert_eq!(listing.unreadable, vec![format!("{}.enc", a.id)]);
    }

    #[test]
    fn an_item_from_another_vault_is_rejected_even_with_the_same_id() {
        let (_d1, one) = new_vault();
        let (_d2, two) = new_vault();
        let item = login("A", "a.test", "u", "p");
        one.put(&item).unwrap();
        std::fs::copy(one.item_path(item.id), two.item_path(item.id)).unwrap();
        assert!(matches!(two.get(item.id), Err(VaultError::Tampered(_))));
    }

    #[test]
    fn damaged_and_truncated_item_files_do_not_hide_the_rest() {
        let (_dir, vault) = new_vault();
        let (good, bad, cut) = (
            login("Good", "g.test", "u", "p"),
            login("Bad", "b.test", "u", "p"),
            login("Cut", "c.test", "u", "p"),
        );
        for item in [&good, &bad, &cut] {
            vault.put(item).unwrap();
        }
        let mut bytes = std::fs::read(vault.item_path(bad.id)).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(vault.item_path(bad.id), bytes).unwrap();
        std::fs::write(vault.item_path(cut.id), b"SVLT").unwrap();
        let listing = vault.list().unwrap();
        assert_eq!(listing.items, vec![good]);
        assert_eq!(listing.unreadable.len(), 2);
    }

    #[test]
    fn changing_the_passphrase_keeps_items_and_retires_the_old_one() {
        let (dir, vault) = new_vault();
        let item = card();
        vault.put(&item).unwrap();
        assert!(matches!(
            vault.change_passphrase("short", KdfParams::insecure_fast()),
            Err(VaultError::Invalid(_))
        ));
        vault.change_passphrase("a brand new passphrase", KdfParams::insecure_fast()).unwrap();
        assert!(matches!(Vault::unlock(dir.path(), PASS), Err(VaultError::WrongPassphrase)));
        let again = Vault::unlock(dir.path(), "a brand new passphrase").unwrap();
        assert_eq!(again.get(item.id).unwrap(), item);
        assert_eq!(again.id(), vault.id());
    }

    #[test]
    fn the_key_alone_unlocks_only_its_own_vault() {
        let (dir, vault) = new_vault();
        let item = card();
        vault.put(&item).unwrap();
        let by_key = Vault::unlock_with_key(dir.path(), vault.key().clone()).unwrap();
        assert_eq!(by_key.get(item.id).unwrap(), item);
        assert!(matches!(
            Vault::unlock_with_key(dir.path(), VaultKey::generate()),
            Err(VaultError::WrongPassphrase)
        ));
        let (other_dir, _other) = new_vault();
        assert!(matches!(
            Vault::unlock_with_key(other_dir.path(), vault.key().clone()),
            Err(VaultError::WrongPassphrase)
        ));
    }

    #[test]
    fn a_tampered_vault_file_fails_closed() {
        let (dir, _vault) = new_vault();
        let path = dir.path().join(META_FILE);
        let original = std::fs::read_to_string(&path).unwrap();
        for (from, to) in [
            ("format = 1", "format = 2"),
            ("argon2id", "md5"),
            ("m_kib = 64", "m_kib = 4294967295"),
            ("t = 1", "t = 2"),
        ] {
            assert!(original.contains(from), "fixture drifted: {from}");
            std::fs::write(&path, original.replace(from, to)).unwrap();
            assert!(Vault::unlock(dir.path(), PASS).is_err(), "{from} -> {to} still unlocked");
        }
        std::fs::write(&path, "not toml [").unwrap();
        assert!(matches!(Vault::unlock(dir.path(), PASS), Err(VaultError::Format(_))));
        std::fs::write(&path, original).unwrap();
        assert!(Vault::unlock(dir.path(), PASS).is_ok());
    }

    #[test]
    fn remove_reports_whether_anything_was_there() {
        let (_dir, vault) = new_vault();
        let item = card();
        vault.put(&item).unwrap();
        assert!(vault.remove(item.id).unwrap());
        assert!(!vault.remove(item.id).unwrap());
        assert!(matches!(vault.get(item.id), Err(VaultError::NotFound(_))));
    }

    #[test]
    fn put_refuses_an_invalid_item_and_replaces_by_id() {
        let (_dir, vault) = new_vault();
        let mut item = login("A", "a.test", "u", "p");
        vault.put(&item).unwrap();
        item.title = "Renamed".into();
        vault.put(&item).unwrap();
        assert_eq!(vault.summaries().unwrap().iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Renamed"]);
        item.origins.clear();
        assert!(matches!(vault.put(&item), Err(VaultError::Invalid(_))));
    }

    #[test]
    fn find_takes_an_id_a_prefix_or_a_title_and_refuses_ambiguity() {
        let (_dir, vault) = new_vault();
        let (a, b, c) = (
            login("GitHub", "github.com", "work", "p"),
            login("github", "github.com", "home", "p"),
            login("Bank", "bank.test", "u", "p"),
        );
        for item in [&a, &b, &c] {
            vault.put(item).unwrap();
        }
        assert_eq!(vault.find(&c.id.to_string()).unwrap(), c);
        assert_eq!(vault.find(&a.id.to_string()[..8]).unwrap(), a);
        assert_eq!(vault.find(" BANK ").unwrap(), c);
        assert!(matches!(vault.find("GitHub"), Err(VaultError::Invalid(_))), "two titles differ only by case");
        assert!(matches!(vault.find("nope"), Err(VaultError::NotFound(_))));
        assert!(
            matches!(vault.find(&a.id.to_string()[..3]), Err(VaultError::NotFound(_))),
            "a 3-character prefix is too short to be an id"
        );
    }

    #[test]
    fn for_origin_returns_only_what_may_be_filled_there() {
        let (_dir, vault) = new_vault();
        let (gh, bank, visa) = (login("GitHub", "github.com", "u", "p"), login("Bank", "bank.test", "u", "p"), card());
        for item in [&gh, &bank, &visa] {
            vault.put(item).unwrap();
        }
        let titles = |site: &str| {
            vault
                .for_origin(&Origin::parse(site).unwrap())
                .unwrap()
                .into_iter()
                .map(|i| i.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles("https://github.com"), ["GitHub", "Visa"]);
        assert_eq!(titles("https://github.com.evil.test"), ["Visa"]);
    }

    #[test]
    fn sync_conflict_copies_are_classified_and_resolved() {
        let (_dir, vault) = new_vault();
        let items = vault.items_dir();
        let copy_as = |item: &Item, name: &str| {
            std::fs::write(
                items.join(name),
                crypto::seal(&vault.key, &vault.item_aad(item.id), &serde_json::to_vec(item).unwrap()).unwrap(),
            )
            .unwrap();
        };

        // Newer copy from another device (Dropbox naming).
        let newer = login("Newer", "n.test", "u", "old-password");
        vault.put(&newer).unwrap();
        let mut newer_edit = newer.clone();
        newer_edit.touch();
        if let crate::item::Body::Login(l) = &mut newer_edit.body {
            l.password = crate::item::Secret::new("new-password");
        }
        copy_as(&newer_edit, &format!("{} (conflicted copy 2026-11-27).enc", newer.id));

        // Older copy (Google Drive naming).
        let mut older = login("Older", "o.test", "u", "p");
        let stale = older.clone();
        older.touch();
        vault.put(&older).unwrap();
        copy_as(&stale, &format!("{} (1).enc", older.id));

        // Identical copy (Syncthing naming).
        let same = login("Same", "s.test", "u", "p");
        vault.put(&same).unwrap();
        copy_as(&same, &format!("{}.sync-conflict-20261127-101500-ABCDEFG.enc", same.id));

        // The item itself was deleted on this device; only the copy remains.
        let only = login("Only", "y.test", "u", "p");
        copy_as(&only, &format!("{} (conflicted copy).enc", only.id));

        // A copy that claims an id it wasn't written for, and junk.
        std::fs::copy(vault.item_path(same.id), items.join(format!("{} (2).enc", older.id))).unwrap();
        std::fs::write(items.join("notes.txt"), b"hello").unwrap();
        std::fs::write(items.join(".DS_Store"), b"x").unwrap();

        let kinds: std::collections::BTreeMap<String, ConflictKind> =
            vault.conflicts().unwrap().into_iter().map(|c| (c.title.unwrap_or(c.file), c.kind)).collect();
        assert_eq!(kinds["Newer"], ConflictKind::Newer);
        assert_eq!(kinds["Older"], ConflictKind::Older);
        assert_eq!(kinds["Same"], ConflictKind::Same);
        assert_eq!(kinds["Only"], ConflictKind::OnlyCopy);
        assert_eq!(kinds["notes.txt"], ConflictKind::Unreadable);
        assert_eq!(kinds[&format!("{} (2).enc", older.id)], ConflictKind::Unreadable);
        assert_eq!(kinds.len(), 6, "the hidden file is ignored: {kinds:?}");
        assert_eq!(vault.list().unwrap().items.len(), 3, "copies are never listed as items");

        let resolved = vault.resolve_conflicts().unwrap();
        let count = |r: Resolution| resolved.iter().filter(|(_, got)| *got == r).count();
        assert_eq!((count(Resolution::Adopted), count(Resolution::Discarded), count(Resolution::Kept)), (2, 2, 2));
        assert_eq!(vault.get(newer.id).unwrap(), newer_edit, "the newer edit won");
        assert_eq!(vault.get(older.id).unwrap(), older, "the stale copy lost");
        assert_eq!(vault.get(only.id).unwrap(), only, "the sole copy was restored");
        let left: Vec<_> = vault.conflicts().unwrap().into_iter().map(|c| c.kind).collect();
        assert_eq!(left, [ConflictKind::Unreadable, ConflictKind::Unreadable], "only what needs a person remains");
    }

    #[test]
    fn default_dir_ends_in_vault() {
        assert!(default_dir().unwrap().ends_with("vault"));
    }
}
