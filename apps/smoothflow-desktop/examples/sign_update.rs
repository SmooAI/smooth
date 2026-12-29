//! The release's half of `src/updates.rs`. Never shipped.
//!
//! ```text
//! sign_update public
//!     prints the public half of the key, for PUBLIC_KEY in src/updates.rs
//! sign_update feed <version> <address of the packages> <system>=<package>…
//!     prints the signed feed, for latest.json
//! ```
//!
//! The key comes from `$SMOOTHFLOW_DESKTOP_UPDATE_KEY`: 32 random bytes in
//! base64. It is never printed.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use smoothflow_desktop::updates::{is_released_key, measure, public_half, sign, Package, Release, APP_ID};

const KEY: &str = "SMOOTHFLOW_DESKTOP_UPDATE_KEY";
const USAGE: &str = "sign_update public | feed <version> <address of the packages> <system>=<package>…";

fn main() -> Result<(), Box<dyn Error>> {
    let key = std::env::var(KEY).map_err(|_| format!("${KEY} is not set: there is no feed without a signature"))?;
    let key: [u8; 32] = BASE64_STANDARD
        .decode(key.trim())
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| format!("${KEY} must be 32 bytes in base64"))?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["public"] => println!("{}", public_half(&key)),
        ["feed", version, address, files @ ..] if !files.is_empty() => {
            if !is_released_key(&key) {
                return Err("the app in this checkout has another key: nobody would get this update".into());
            }
            let mut packages = BTreeMap::new();
            for f in files {
                let (system, path) = f.split_once('=').ok_or(USAGE)?;
                let (size, sha256) = measure(std::fs::File::open(path)?)?;
                let name = Path::new(path).file_name().and_then(|n| n.to_str()).ok_or(USAGE)?;
                let url = format!("{}/{name}", address.trim_end_matches('/'));
                packages.insert(system.to_string(), Package { url, size, sha256 });
            }
            let release = Release {
                app: APP_ID.into(),
                version: version.parse()?,
                packages,
            };
            println!("{}", sign(&release, &key)?);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
