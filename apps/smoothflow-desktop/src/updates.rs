//! Automatic updates.
//!
//! One file on the download server, the feed, names the newest version and its
//! package for each system. It is signed with a key that only the release has;
//! the app holds the public half ([`PUBLIC_KEY`]). The package itself isn't
//! signed: the feed holds its size and SHA-256.
//!
//! Nothing that was downloaded is unpacked or run before both are checked, and
//! the package is checked once more right before it is used. Whoever controls
//! the server or the network can hold an update back, but not make the app
//! install anything that wasn't released, nor an older version.
//!
//! **Switched off** as long as [`PUBLIC_KEY`] is `None`: no requests, and
//! nothing about updates in the window. README.md says how to switch it on.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::install::Installed;

/// The public half of the key that signs the feed, in base64. `None` until the
/// release has a key.
const PUBLIC_KEY: Option<&str> = None;
const FEED: &str = "https://downloads.smoo.ai/smoothflow/desktop/latest.json";

/// Of this app only: a feed of another one signed with the same key is refused.
pub const APP_ID: &str = "smoothflow-desktop";
/// More than any feed needs.
const MAX_FEED: u64 = 256 * 1024;
/// More than any package needs.
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);

/// How often the app looks by itself.
pub const EVERY: Duration = Duration::from_secs(6 * 3600);

/// This system's name in the feed.
#[must_use]
pub fn this_system() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// What is signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub app: String,
    pub version: Version,
    /// By system, as [`this_system`] says it.
    pub packages: BTreeMap<String, Package>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub url: String,
    pub size: u64,
    /// In lowercase hex.
    pub sha256: String,
}

/// The feed: the text of a [`Release`] and the signature of exactly that text.
/// Both in one file, so that nobody reads one of an old and one of a new.
#[derive(Serialize, Deserialize)]
struct Signed {
    release: String,
    signature: String,
}

/// Write the feed for `release`. For the release, and for tests.
///
/// # Errors
/// Never in practice; writing JSON can.
pub fn sign(release: &Release, key: &[u8; 32]) -> serde_json::Result<String> {
    let release = serde_json::to_string(release)?;
    let signature = BASE64_STANDARD.encode(SigningKey::from_bytes(key).sign(release.as_bytes()).to_bytes());
    serde_json::to_string_pretty(&Signed { release, signature })
}

/// The public half of `key`, as [`PUBLIC_KEY`] has it.
#[must_use]
pub fn public_half(key: &[u8; 32]) -> String {
    BASE64_STANDARD.encode(SigningKey::from_bytes(key).verifying_key().to_bytes())
}

/// Whether the app takes a feed signed with `key`; true as long as it takes none.
#[must_use]
pub fn is_released_key(key: &[u8; 32]) -> bool {
    PUBLIC_KEY.is_none_or(|p| p == public_half(key))
}

/// Size and SHA-256 of a package, as the feed has them.
///
/// # Errors
/// When it can't be read.
pub fn measure(mut package: impl Read) -> io::Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = package.read(&mut buf)?;
        if n == 0 {
            return Ok((size, hash.finalize().iter().map(|b| format!("{b:02x}")).collect()));
        }
        hash.update(&buf[..n]);
        size += n as u64;
    }
}

/// A newer version, on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: Version,
    package: Package,
}

/// A newer version, on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub version: Version,
    package: Package,
    path: PathBuf,
}

/// Where updates come from.
#[derive(Debug, Clone)]
pub struct Feed {
    url: String,
    key: VerifyingKey,
    /// What an address must start with.
    from: &'static [&'static str],
}

impl Feed {
    /// The release's, once it has a key.
    #[must_use]
    pub fn released() -> Option<Self> {
        Self::with(FEED, PUBLIC_KEY?, &["https://downloads.smoo.ai/smoothflow/desktop/"])
    }

    /// One on this computer, for tests and for looking at the window.
    #[must_use]
    pub fn local(url: &str, key: &str) -> Option<Self> {
        Self::with(url, key, &["http://127.0.0.1:"])
    }

    fn with(url: &str, key: &str, from: &'static [&'static str]) -> Option<Self> {
        let key: [u8; 32] = BASE64_STANDARD.decode(key).ok()?.try_into().ok()?;
        let key = VerifyingKey::from_bytes(&key).ok().filter(|k| !k.is_weak())?;
        Some(Self { url: url.into(), key, from })
    }

    /// The newer version for `system` in the feed `text`, if there is one.
    ///
    /// # Errors
    /// When the feed isn't the release's, or isn't for this app.
    pub fn read(&self, text: &[u8], system: &str, now: &Version) -> Result<Option<Update>, String> {
        let signed: Signed = serde_json::from_slice(text).map_err(|_| "The list of versions can't be read.")?;
        let signature = BASE64_STANDARD
            .decode(&signed.signature)
            .ok()
            .and_then(|s| Signature::from_slice(&s).ok())
            .ok_or("The list of versions has no signature.")?;
        // Before a word of it is read.
        self.key
            .verify_strict(signed.release.as_bytes(), &signature)
            .map_err(|_| "The list of versions wasn't signed by SmoothFlow. Nothing was installed.")?;
        let release: Release = serde_json::from_str(&signed.release).map_err(|_| "The list of versions can't be read.")?;
        if release.app != APP_ID {
            return Err("The list of versions is for another app.".into());
        }
        if release.version <= *now {
            return Ok(None);
        }
        let Some(package) = release.packages.get(system) else { return Ok(None) };
        if !self.from.iter().any(|f| package.url.starts_with(f)) || package.size > MAX_PACKAGE || package.sha256.len() != 64 {
            return Err("The list of versions names a package this app doesn't take.".into());
        }
        Ok(Some(Update {
            version: release.version,
            package: package.clone(),
        }))
    }

    /// Ask the server for a newer version. Blocks.
    ///
    /// # Errors
    /// In words for the window.
    pub fn check(&self) -> Result<Option<Update>, String> {
        let now = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
        let mut text = Vec::new();
        self.get(&self.url, TIMEOUT)?
            .take(MAX_FEED)
            .read_to_end(&mut text)
            .map_err(|e| format!("The list of versions didn't arrive: {e}"))?;
        self.read(&text, &this_system(), &now)
    }

    fn get(&self, url: &str, timeout: Duration) -> Result<impl Read, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(TIMEOUT))
            .timeout_global(Some(timeout))
            // Another address is another decision.
            .max_redirects(0)
            .https_only(self.from.iter().all(|f| f.starts_with("https:")))
            .user_agent("SmoothFlow")
            .build()
            .into();
        let response = agent.get(url).call().map_err(|e| format!("Couldn't look for updates: {e}"))?;
        if response.status() != 200 {
            return Err(format!("Couldn't look for updates: the server said {}", response.status()));
        }
        Ok(response.into_body().into_reader())
    }

    /// Fetch `update`. What is returned was checked. Blocks.
    ///
    /// # Errors
    /// In words for the window.
    pub fn download(&self, update: Update, installed: &Installed) -> Result<Ready, String> {
        let dir = installed.downloads();
        let path = dir.join(format!("SmoothFlow-{}{}", update.version, if cfg!(windows) { ".exe" } else { ".tar.gz" }));
        let ready = Ready {
            version: update.version,
            package: update.package,
            path,
        };
        if ready.open().is_ok() {
            return Ok(ready);
        }
        let disk = |e: io::Error| format!("The new version couldn't be saved: {e}");
        std::fs::create_dir_all(&dir).map_err(disk)?;
        // One byte more shows that there is too much.
        let mut from = self.get(&ready.package.url, DOWNLOAD_TIMEOUT)?.take(ready.package.size + 1);
        let part = ready.path.with_extension("part");
        let mut to = std::fs::File::create(&part).map_err(disk)?;
        io::copy(&mut from, &mut to).map_err(|e| format!("The new version didn't arrive: {e}"))?;
        to.flush().and_then(|()| to.sync_all()).map_err(disk)?;
        drop(to);
        std::fs::rename(&part, &ready.path).map_err(disk)?;
        let checked = ready.open();
        if checked.is_err() {
            let _ = std::fs::remove_file(&ready.path);
        }
        checked.map(|_| ready)
    }
}

const NOT_IT: &str = "What was downloaded isn't the version SmoothFlow released. It was deleted, not installed.";

impl Ready {
    /// The package, if it is the one the feed named.
    fn open(&self) -> Result<std::fs::File, String> {
        use std::io::Seek as _;
        let read = |e: io::Error| format!("The new version can't be read: {e}");
        let mut file = open_alone(&self.path).map_err(read)?;
        let (size, sha256) = measure(&mut file).map_err(read)?;
        if (size, &sha256) != (self.package.size, &self.package.sha256) {
            return Err(NOT_IT.into());
        }
        file.rewind().map_err(read)?;
        Ok(file)
    }

    /// Check it again and make everything ready for it. This version runs until
    /// the caller starts the new one with [`Start::go`] and quits.
    ///
    /// # Errors
    /// In words for the window.
    #[cfg(unix)]
    pub fn prepare(&self, installed: &Installed) -> Result<Start, String> {
        crate::install::switch_to(installed, self.open()?, &self.version).map_err(not_installed)?;
        let dir = installed.root.join("versions").join(self.version.to_string());
        Ok(Start {
            command: Command::new(dir.join(crate::install::APP)),
        })
    }

    /// Check it again and make everything ready for it. This version runs until
    /// the caller starts the new one with [`Start::go`] and quits.
    ///
    /// # Errors
    /// In words for the window.
    #[cfg(windows)]
    pub fn prepare(&self, _: &Installed) -> Result<Start, String> {
        let package = self.open()?;
        // The installer puts the version beside this one and starts it.
        let mut command = Command::new(&self.path);
        command.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/START=1"]);
        Ok(Start { command, _package: package })
    }
}

fn not_installed(e: io::Error) -> String {
    format!("The new version couldn't be installed: {e}")
}

/// A new version that is ready to run.
#[derive(Debug)]
pub struct Start {
    command: Command,
    /// The checked installer, held open so that nobody can change it.
    #[cfg(windows)]
    _package: std::fs::File,
}

impl Start {
    /// # Errors
    /// In words for the window; this version goes on then.
    pub fn go(mut self) -> Result<(), String> {
        self.command.spawn().map(|_| ()).map_err(not_installed)
    }
}

/// Open for reading. On Windows nobody can change it or put another in its
/// place while it is open.
fn open_alone(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];
    const URL: &str = "http://127.0.0.1:1/new";

    fn release(version: &str) -> Release {
        let package = Package {
            url: URL.into(),
            size: 3,
            sha256: "a".repeat(64),
        };
        Release {
            app: APP_ID.into(),
            version: Version::parse(version).unwrap(),
            packages: [("linux-x86_64".to_string(), package)].into(),
        }
    }

    fn feed() -> Feed {
        Feed::local("http://127.0.0.1:1/latest.json", &public_half(&KEY)).unwrap()
    }

    fn read(text: &str) -> Result<Option<String>, String> {
        let found = feed().read(text.as_bytes(), "linux-x86_64", &Version::new(1, 2, 3));
        found.map(|u| u.map(|u| u.version.to_string()))
    }

    /// Goes away with the first key, on purpose: read README.md then.
    #[test]
    fn updates_are_off_until_there_is_a_key() {
        assert!(PUBLIC_KEY.is_none() && Feed::released().is_none());
    }

    #[test]
    fn only_a_newer_version_for_this_system_is_an_update() {
        let signed = |r: &Release| sign(r, &KEY).unwrap();
        assert_eq!(read(&signed(&release("1.2.4"))), Ok(Some("1.2.4".into())));
        assert_eq!(read(&signed(&release("1.10.0"))), Ok(Some("1.10.0".into())));
        for old in ["1.2.3", "1.2.2", "0.9.0", "1.2.3-beta.1"] {
            assert_eq!(read(&signed(&release(old))), Ok(None), "{old}");
        }
        let other = feed().read(signed(&release("2.0.0")).as_bytes(), "windows-x86_64", &Version::new(1, 0, 0));
        assert_eq!(other, Ok(None));
    }

    #[test]
    fn a_wrong_signature_is_refused() {
        let good = sign(&release("2.0.0"), &KEY).unwrap();
        let stranger = sign(&release("2.0.0"), &[8; 32]).unwrap();
        assert!(read(&stranger).unwrap_err().contains("wasn't signed by SmoothFlow"));

        let parts = |text: &str| serde_json::from_str::<Signed>(text).unwrap();
        let with = |f: &dyn Fn(&mut Signed)| {
            let mut s = parts(&good);
            f(&mut s);
            serde_json::to_string(&s).unwrap()
        };
        // Any change to what was signed, however small.
        for changed in [
            with(&|s| s.release = s.release.replace("2.0.0", "3.0.0")),
            with(&|s| s.release = s.release.replace("aaa", "aab")),
            with(&|s| s.release = s.release.replace("127.0.0.1:1", "127.0.0.1:2")),
            with(&|s| s.release.push(' ')),
            with(&|s| s.signature = parts(&sign(&release("1.9.0"), &KEY).unwrap()).signature),
            with(&|s| s.signature = BASE64_STANDARD.encode([0; 64])),
        ] {
            assert!(read(&changed).unwrap_err().contains("wasn't signed"), "{changed}");
        }
        for none in [
            with(&|s| s.signature.clear()),
            with(&|s| s.signature = "?".into()),
            with(&|s| s.signature.truncate(20)),
        ] {
            assert!(read(&none).unwrap_err().contains("no signature"), "{none}");
        }
        for odd in ["", "{}", "null", r#"{"release":"{}"}"#] {
            assert!(read(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn a_signed_feed_must_still_make_sense() {
        let refused = |change: &dyn Fn(&mut Release)| {
            let mut r = release("2.0.0");
            change(&mut r);
            read(&sign(&r, &KEY).unwrap()).unwrap_err()
        };
        assert!(refused(&|r| r.app = "smoothflow".into()).contains("another app"));
        let package = |f: &dyn Fn(&mut Package)| refused(&|r| f(r.packages.get_mut("linux-x86_64").unwrap()));
        for said in [
            package(&|p| p.url = "https://example.com/new".into()),
            package(&|p| p.url = "file:///etc/passwd".into()),
            package(&|p| p.size = u64::MAX),
            package(&|p| p.sha256.clear()),
        ] {
            assert!(said.contains("doesn't take"), "{said}");
        }
    }

    #[test]
    fn a_key_must_be_a_key() {
        for bad in ["", "?", "AAAA", &BASE64_STANDARD.encode([0; 32]), &BASE64_STANDARD.encode([1; 33])] {
            assert!(Feed::local(URL, bad).is_none(), "{bad}");
        }
        let released = Feed::with(FEED, &public_half(&KEY), &["https://downloads.smoo.ai/smoothflow/desktop/"]).unwrap();
        assert!(released.get("http://127.0.0.1:1/", TIMEOUT).is_err(), "never without TLS");
        assert!(FEED.starts_with(released.from[0]));
    }

    #[test]
    fn a_package_is_measured() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(measure(&b"abc"[..]).unwrap(), (3, abc.into()));
    }

    /// Answers each request with the next of `answers`.
    fn serve(answers: Vec<Vec<u8>>) -> (u16, std::thread::JoinHandle<()>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let answering = std::thread::spawn(move || {
            for answer in answers {
                let (mut s, _) = server.accept().unwrap();
                let mut asked = [0; 4096];
                let _ = s.read(&mut asked).unwrap();
                // Who has enough of it hangs up.
                let _ = s.write_all(&answer);
            }
        });
        (port, answering)
    }

    fn ok(body: &[u8]) -> Vec<u8> {
        [
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes(),
            body,
        ]
        .concat()
    }

    #[test]
    fn only_the_released_package_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let installed = Installed {
            root: tmp.path().into(),
            version_dir: tmp.path().join("versions/1.0.0"),
        };
        let moved = b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        let answers = vec![ok(b"abd"), ok(b"ab"), ok(b"abcd"), ok(b""), moved, ok(b"abc")];
        let wrong = answers.len() - 1;
        let (port, answering) = serve(answers);
        let (size, sha256) = measure(&b"abc"[..]).unwrap();
        let update = Update {
            version: Version::new(2, 0, 0),
            package: Package {
                url: format!("http://127.0.0.1:{port}/new"),
                size,
                sha256,
            },
        };
        for i in 0..wrong {
            assert!(feed().download(update.clone(), &installed).is_err(), "answer {i}");
            let left: Vec<_> = std::fs::read_dir(installed.downloads()).unwrap().map(|e| e.unwrap().file_name()).collect();
            assert!(left.iter().all(|n| n.to_string_lossy().ends_with(".part")), "{left:?}");
        }
        let ready = feed().download(update.clone(), &installed).unwrap();
        answering.join().unwrap();
        // It is there: not fetched again (nobody would answer).
        assert_eq!(feed().download(update, &installed).unwrap(), ready);
        // Changed on the disk since: refused before anything of it is used.
        std::fs::write(&ready.path, "abd").unwrap();
        assert_eq!(ready.prepare(&installed).unwrap_err(), NOT_IT);
        assert!(!tmp.path().join("versions").exists());
        std::fs::remove_file(&ready.path).unwrap();
        assert!(ready.prepare(&installed).is_err());
    }

    #[test]
    fn the_server_is_asked_for_the_feed() {
        let mut new = release("99.0.0");
        let package = new.packages.remove("linux-x86_64").unwrap();
        new.packages.insert(this_system(), package);
        let good = sign(&new, &KEY).unwrap();
        let bad = sign(&new, &[8; 32]).unwrap();
        let gone = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        let endless = ok(&vec![b' '; 1024 * 1024]);
        let (port, answering) = serve(vec![ok(good.as_bytes()), ok(bad.as_bytes()), gone, endless]);
        let feed = Feed::local(&format!("http://127.0.0.1:{port}/latest.json"), &public_half(&KEY)).unwrap();
        assert_eq!(feed.check().unwrap().unwrap().version, Version::new(99, 0, 0));
        assert!(feed.check().unwrap_err().contains("wasn't signed"));
        assert!(feed.check().unwrap_err().contains("Couldn't look"));
        assert!(feed.check().is_err());
        answering.join().unwrap();
        assert!(feed.check().unwrap_err().contains("Couldn't look"), "nobody there");
    }
}
