//! Talks to a running `th chrome host` over its Unix socket.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use super::tree::{Api, Node};

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    /// Connect to one host socket.
    ///
    /// # Errors
    /// When nothing is listening there.
    pub fn at(path: &Path) -> Result<Self> {
        let s = UnixStream::connect(path).with_context(|| format!("connect {}", path.display()))?;
        s.set_read_timeout(Some(Duration::from_secs(120)))?;
        Ok(Self {
            reader: BufReader::new(s.try_clone()?),
            writer: s,
        })
    }

    /// Connect to the only running host, or the one whose pid is `instance`.
    ///
    /// # Errors
    /// No host running (extension not loaded / Chrome closed), or several and no `instance`.
    pub fn connect(instance: Option<&str>) -> Result<Self> {
        let live = instances(&super::sock_dir()?);
        if let Some(want) = instance {
            let p = live
                .iter()
                .find(|p| p.file_stem().is_some_and(|s| s == want))
                .ok_or_else(|| anyhow!("no Chrome instance {want}; see `th chrome status`"))?;
            return Self::at(p);
        }
        match live.as_slice() {
            [] => bail!(
                "the Smooth Chrome extension isn't connected. Is Chrome running with it loaded? Set it up with `th chrome install`, then load the unpacked extension it prints"
            ),
            [one] => Self::at(one),
            many => bail!(
                "{} Chrome profiles have the extension connected; pick one: `instance` (--instance on the command line) is one of {} (see `th chrome status`)",
                many.len(),
                many.iter().filter_map(|p| p.file_stem()?.to_str()).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    /// Connect for browsing. With several profiles and no `instance`, a tab's own
    /// profile, or for a new tab the one the user was in last.
    ///
    /// # Errors
    /// No host running, no profile with browsing on, or no profile with that tab.
    pub fn connect_for(instance: Option<&str>, tab: Option<i64>) -> Result<Self> {
        let live = instances(&super::sock_dir()?);
        if instance.is_some() || live.len() < 2 {
            return Self::connect(instance);
        }
        let (tabs, errors) = profiles(&live);
        match pick(&tabs, tab) {
            Some(p) => Self::at(p),
            None if tabs.is_empty() => Err(errors.into_iter().next().unwrap_or_else(|| anyhow!("no Chrome profile answered"))),
            None => bail!("no tab {} in any connected Chrome profile; see browse_tabs", tab.unwrap_or_default()),
        }
    }

    fn tabs(path: &Path) -> Result<Vec<Value>> {
        let mut c = Self::at(path)?;
        c.reader.get_ref().set_read_timeout(Some(Duration::from_secs(5)))?;
        Ok(c.call("tabs.list", Value::Null)?.as_array().cloned().unwrap_or_default())
    }

    /// One request/response round trip.
    ///
    /// # Errors
    /// Transport failure or the extension's error message.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let mut req = json!({ "method": method });
        req["params"] = params;
        writeln!(self.writer, "{req}")?;
        self.writer.flush()?;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            bail!("the Chrome host closed the connection");
        }
        let mut reply: Value = serde_json::from_str(&line).context("bad reply from the Chrome host")?;
        if let Some(e) = reply.get("error") {
            bail!("{}", e.get("message").and_then(Value::as_str).unwrap_or("unknown error"));
        }
        Ok(reply.get_mut("result").map(Value::take).unwrap_or_default())
    }
}

/// A profile's socket and its open tabs.
pub type Profile = (PathBuf, Vec<Value>);

/// The tabs of every profile that lets agents browse, and why the others don't.
pub fn profiles(live: &[PathBuf]) -> (Vec<Profile>, Vec<anyhow::Error>) {
    let (mut tabs, mut errors) = (Vec::new(), Vec::new());
    for p in live {
        match Client::tabs(p) {
            Ok(t) => tabs.push((p.clone(), t)),
            Err(e) => errors.push(e),
        }
    }
    (tabs, errors)
}

/// The profile that has `tab`, or without one the profile used last. An extension
/// before 0.3.0 doesn't say when a tab was used; then the one with the most tabs.
fn pick(profiles: &[Profile], tab: Option<i64>) -> Option<&Path> {
    let last_used = |(_, tabs): &&Profile| {
        let used = tabs.iter().filter_map(|t| t["lastAccessed"].as_f64()).fold(0.0, f64::max);
        #[allow(clippy::cast_possible_truncation, reason = "milliseconds since 1970")]
        (used as i64, tabs.len())
    };
    let found = tab.map_or_else(
        || profiles.iter().max_by_key(last_used),
        |id| profiles.iter().find(|(_, tabs)| tabs.iter().any(|t| t["tabId"] == id)),
    );
    found.map(|(p, _)| p.as_path())
}

/// Sockets with a live host behind them. Stale ones (host killed) are removed.
pub fn instances(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sock"))
        .filter(|p| {
            let ok = UnixStream::connect(p).is_ok();
            if !ok {
                let _ = std::fs::remove_file(p);
            }
            ok
        })
        .collect();
    out.sort();
    out
}

/// [`Api`] over the live extension.
pub struct LiveApi(pub Client);

fn node(v: Value) -> Result<Node> {
    serde_json::from_value(v).context("unexpected bookmark shape from Chrome")
}

fn nodes(v: Value) -> Result<Vec<Node>> {
    serde_json::from_value(v).context("unexpected bookmark shape from Chrome")
}

impl Api for LiveApi {
    fn tree(&mut self) -> Result<Node> {
        nodes(self.0.call("bookmarks.getTree", Value::Null)?)?
            .into_iter()
            .next()
            .context("Chrome returned an empty tree")
    }

    fn children(&mut self, id: &str) -> Result<Vec<Node>> {
        nodes(self.0.call("bookmarks.getChildren", json!({"id": id}))?)
    }

    fn create(&mut self, parent_id: &str, title: &str, url: Option<&str>, index: Option<usize>) -> Result<Node> {
        node(
            self.0
                .call("bookmarks.create", json!({"parentId": parent_id, "title": title, "url": url, "index": index}))?,
        )
    }

    fn update(&mut self, id: &str, title: Option<&str>, url: Option<&str>) -> Result<Node> {
        node(self.0.call("bookmarks.update", json!({"id": id, "title": title, "url": url}))?)
    }

    fn move_to(&mut self, id: &str, parent_id: &str, index: Option<usize>) -> Result<Node> {
        node(self.0.call("bookmarks.move", json!({"id": id, "parentId": parent_id, "index": index}))?)
    }

    fn remove(&mut self, id: &str) -> Result<()> {
        self.0.call("bookmarks.remove", json!({"id": id })).map(drop)
    }

    fn remove_tree(&mut self, id: &str) -> Result<()> {
        self.0.call("bookmarks.removeTree", json!({"id": id})).map(drop)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test idiom")]
mod tests {
    use super::*;

    #[test]
    fn a_tab_goes_to_its_own_profile_and_a_new_one_to_the_profile_used_last() {
        let profile = |name: &str, tabs: Value| (PathBuf::from(name), tabs.as_array().unwrap().clone());
        let all = [
            profile("a", json!([{"tabId": 1, "lastAccessed": 50.5}, {"tabId": 2, "lastAccessed": 10}, {"tabId": 3}])),
            profile("b", json!([{"tabId": 7, "lastAccessed": 900.25}])),
            profile("c", json!([])),
        ];
        assert_eq!(pick(&all, Some(2)), Some(Path::new("a")));
        assert_eq!(pick(&all, Some(7)), Some(Path::new("b")));
        assert_eq!(pick(&all, Some(99)), None);
        assert_eq!(pick(&all, None), Some(Path::new("b")));
        assert_eq!(pick(&[], None), None);
        // Before 0.3.0 the extension gives no times.
        let old = [profile("a", json!([{"tabId": 1}])), profile("b", json!([{"tabId": 2}, {"tabId": 3}]))];
        assert_eq!(pick(&old, None), Some(Path::new("b")));
    }

    #[test]
    fn a_profile_with_browsing_off_is_left_out() {
        let dir = tempfile::Builder::new().prefix("sc").tempdir_in("/tmp").unwrap();
        let serve = |name: &str, reply: Value| {
            let path = dir.path().join(name);
            let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
            std::thread::spawn(move || {
                for s in l.incoming().flatten() {
                    let mut line = String::new();
                    let _ = BufReader::new(s.try_clone().unwrap()).read_line(&mut line);
                    let _ = writeln!(&s, "{reply}");
                }
            });
            path
        };
        let off = serve("1.sock", json!({"error": {"message": "browsing is off"}}));
        let on = serve("2.sock", json!({"result": [{"tabId": 5}]}));
        let (tabs, errors) = profiles(&[off, on.clone()]);
        assert_eq!(tabs, vec![(on, vec![json!({"tabId": 5})])]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].to_string().contains("browsing is off"));
    }

    #[test]
    fn instances_prunes_stale_sockets() {
        let dir = tempfile::Builder::new().prefix("sc").tempdir_in("/tmp").unwrap();
        let live = dir.path().join("1.sock");
        let _keep = std::os::unix::net::UnixListener::bind(&live).unwrap();
        let stale = dir.path().join("2.sock");
        drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        // A process that another test starts at this moment inherits the closed
        // socket until its exec, which keeps it answering a little longer.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while instances(dir.path()).len() > 1 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(instances(dir.path()), vec![live]);
        assert!(!stale.exists());
        assert!(instances(&dir.path().join("missing")).is_empty());
    }
}
