//! Tells the person's iPhone that something waits for them, also while SmoothFlow is closed
//! there (SMOODEV-4340).
//!
//! This Mac says it to Apple itself; nobody's server is in between. That takes a key from
//! Apple, `AuthKey_<id>.p8` in `~/.smooth/push`: without one nothing is sent, and phones are
//! told so. What Apple and the lock screen get to see is one of two fixed sentences. Which
//! agent, which app and which site is only in SmoothFlow.
//!
//! Nothing is answered from the notification: a tap opens the question, with its face check.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use smooth_flow::store::{Session, SessionState};
use smooth_flow::Engine;

use crate::board_route::BoardState;
use crate::flow_e2e::PairingState;

const APPLE: &str = "https://api.push.apple.com";
const TEAM: &str = "DTX9733844";
const APP: &str = "ai.smoo.smoothflow";
/// Apple wants a new one at least every hour, and not more often than every 20 minutes.
const JWT_LASTS: Duration = Duration::from_mins(45);

const LOOK: Duration = Duration::from_secs(3);
/// The board takes a whole `th` to read.
const LOOK_AT_BOARD: Duration = Duration::from_secs(30);
/// Nobody touched the Mac for this long: they aren't there.
const AWAY: f64 = 20.0;
/// A question on the Mac's screen, that nobody at the Mac answers either.
const IGNORED: Duration = Duration::from_secs(60);
/// One that was first seen this long ago is no news, whoever leaves the Mac now.
const NEWS: Duration = Duration::from_mins(10);
/// Several agents that stop at once make one sound.
const QUIET: Duration = Duration::from_secs(60);

/// `~/.smooth/push`: Apple's key, and the phones.
pub fn folder() -> PathBuf {
    dirs_next::home_dir().unwrap_or_default().join(".smooth/push")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Phone {
    /// Its name from pairing.
    device: String,
    /// Its address at Apple.
    token: String,
}

fn phones(folder: &Path) -> Vec<Phone> {
    std::fs::read(folder.join("phones.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn keep(folder: &Path, phones: &[Phone]) -> std::io::Result<()> {
    crate::secret_file::write_secret(&folder.join("phones.json"), serde_json::to_vec_pretty(phones)?)
}

/// Reading and writing the list are two steps, for a phone that registers and for one that is dropped.
static LIST: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What a phone says on each connection. Whether it is paired is asked when something is sent.
///
/// # Errors
/// Why this Mac won't send it anything, for a person.
pub fn register(folder: &Path, with: Value) -> Result<Value, String> {
    let phone: Phone = serde_json::from_value(with).map_err(|e| e.to_string())?;
    let is_token = (64..=200).contains(&phone.token.len()) && phone.token.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_token || phone.device.is_empty() || phone.device.len() > 200 {
        return Err("That is no address for notifications.".into());
    }
    if key_file(folder).is_none() {
        return Err("This Mac has no key from Apple to send notifications with.".into());
    }
    let _one = LIST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut all = phones(folder);
    if !all.contains(&phone) {
        // A phone that was paired again has a new name, and one app has one address.
        all.retain(|p| p.device != phone.device && p.token != phone.token);
        all.push(phone);
        keep(folder, &all).map_err(|e| format!("Could not keep this phone's address: {e}"))?;
    }
    Ok(json!({ "on": true }))
}

fn forget(folder: &Path, token: &str) {
    let _one = LIST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut all = phones(folder);
    all.retain(|p| p.token != token);
    if let Err(e) = keep(folder, &all) {
        tracing::warn!(error = %e, "phone notifications: could not drop an address");
    }
}

/// The key and its id, which Apple puts in the name.
fn key_file(folder: &Path) -> Option<(String, PathBuf)> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|f| {
        let name = f.file_name().into_string().ok()?;
        let id = name.strip_prefix("AuthKey_")?.strip_suffix(".p8")?;
        Some((id.to_string(), f.path()))
    })
}

/// What Apple takes instead of a password.
fn jwt(id: &str, pem: &str, at: i64) -> anyhow::Result<String> {
    let key = SigningKey::from_pkcs8_pem(pem.trim()).context("the key from Apple can't be read")?;
    let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let said = format!("{}.{}", part(json!({"alg": "ES256", "kid": id})), part(json!({"iss": TEAM, "iat": at})));
    let signed: Signature = key.sign(said.as_bytes());
    Ok(format!("{said}.{}", URL_SAFE_NO_PAD.encode(signed.to_bytes())))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum About {
    /// An agent wants to use an app of the Mac.
    App,
    /// An agent wants to sign in somewhere.
    SignIn,
    /// An agent has stopped on a question; its session, when SmoothFlow runs it.
    Question(Option<String>),
}

impl About {
    const fn is_approval(&self) -> bool {
        matches!(self, Self::App | Self::SignIn)
    }

    /// Everything Apple gets to see. The id is random and says nothing elsewhere.
    fn message(&self) -> Value {
        let (body, open) = match self {
            Self::App => ("Approval needed", "smoothflow://mac".to_string()),
            Self::SignIn => ("Approval needed", "smoothflow://home".to_string()),
            Self::Question(None) => ("An agent has a question", "smoothflow://home".to_string()),
            Self::Question(Some(id)) => ("An agent has a question", format!("smoothflow://session/{id}")),
        };
        json!({"aps": {"alert": {"title": "SmoothFlow", "body": body}, "sound": "default"}, "deepLink": open})
    }

    /// A newer one takes the place of the older on the lock screen.
    const fn place(&self) -> &'static str {
        match self {
            Self::App => "app",
            Self::SignIn => "signin",
            Self::Question(_) => "question",
        }
    }
}

/// Something that waits for the person now. `key` stays the same for as long as it does.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Waiting {
    key: String,
    about: About,
}

/// Decides what is worth a sound.
#[derive(Default)]
struct Judge {
    /// When each was first seen, and whether that is settled.
    seen: HashMap<String, (Instant, bool)>,
    started: bool,
    last_question: Option<Instant>,
}

impl Judge {
    /// `idle` is how many seconds nobody touched the Mac, if that is known.
    fn due(&mut self, now: Instant, waiting: &[Waiting], idle: Option<f64>) -> Vec<About> {
        let is_away = idle.is_none_or(|s| s >= AWAY);
        let still: HashSet<&str> = waiting.iter().map(|w| w.key.as_str()).collect();
        self.seen.retain(|k, _| still.contains(k.as_str()));
        let mut due = vec![];
        for w in waiting {
            // What agents were stuck on before this daemon started, the person knows.
            let settled = !self.started && !w.about.is_approval();
            let (since, is_settled) = self.seen.entry(w.key.clone()).or_insert((now, settled));
            let age = now.duration_since(*since);
            if *is_settled || !(is_away || w.about.is_approval() && age >= IGNORED) {
                continue;
            }
            *is_settled = true;
            if age > NEWS {
                continue;
            }
            if !w.about.is_approval() {
                if self.last_question.is_some_and(|l| now.duration_since(l) < QUIET) {
                    continue;
                }
                self.last_question = Some(now);
            }
            due.push(w.about.clone());
        }
        self.started = true;
        due
    }
}

/// Sessions that stopped on something. One that finished its turn only waits for the next
/// message: that is no question.
fn stuck(sessions: &[Session]) -> Vec<Waiting> {
    sessions
        .iter()
        .filter(|s| s.state == SessionState::NeedsYou)
        .filter_map(|s| {
            let a = s.attention.as_ref()?;
            let is_done = a.detail.as_deref().is_some_and(|d| d.to_lowercase().contains("waiting for your input"));
            (matches!(a.reason.as_str(), "permission" | "question") && !is_done).then(|| Waiting {
                key: format!("session {} {}", s.id, a.request_id.as_deref().unwrap_or_default()),
                about: About::Question(Some(s.id.clone())),
            })
        })
        .collect()
}

/// Agents of the board that stopped on a question, wherever they run.
fn asking(board: &Value) -> Vec<Waiting> {
    fn walk(v: &Value, names: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::Object(o) => {
                if o.get("needs_you").and_then(Value::as_bool) == Some(true) {
                    names.extend(o.get("name").and_then(Value::as_str).map(Into::into));
                }
                o.values().for_each(|v| walk(v, names));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, names)),
            _ => {}
        }
    }
    let mut names = std::collections::BTreeSet::new();
    walk(board, &mut names);
    names
        .into_iter()
        .map(|n| Waiting {
            key: format!("agent {n}"),
            about: About::Question(None),
        })
        .collect()
}

/// What SmoothFlow Guard shows a question about.
fn guarded(now: &Value) -> Vec<Waiting> {
    let mut out = vec![];
    if let (Some(agent), Some(app)) = (now["question"]["agent"].as_str(), now["question"]["app"].as_str()) {
        out.push(Waiting {
            key: format!("app {agent} {app}"),
            about: About::App,
        });
    }
    if let Some(id) = now["signIn"].as_str() {
        out.push(Waiting {
            key: format!("signin {id}"),
            about: About::SignIn,
        });
    }
    out
}

struct Apple {
    folder: PathBuf,
    base: String,
    http: reqwest::Client,
    jwt: Option<(String, Instant)>,
}

impl Apple {
    fn new(folder: PathBuf, base: &str) -> anyhow::Result<Self> {
        let mut http = reqwest::Client::builder().timeout(Duration::from_secs(20));
        if base.starts_with("https:") {
            // Apple speaks nothing else, and with HTTP/1.1 on offer too the request failed.
            http = http.http2_prior_knowledge();
        }
        Ok(Self {
            folder,
            base: base.into(),
            http: http.build()?,
            jwt: None,
        })
    }

    fn signed(&mut self) -> anyhow::Result<String> {
        if let Some((j, _)) = self.jwt.as_ref().filter(|(_, at)| at.elapsed() < JWT_LASTS) {
            return Ok(j.clone());
        }
        let (id, path) = key_file(&self.folder).context("no key from Apple")?;
        let new = jwt(&id, &std::fs::read_to_string(path)?, chrono::Utc::now().timestamp())?;
        self.jwt = Some((new.clone(), Instant::now()));
        Ok(new)
    }

    /// Returns whether Apple took it. An address that is no longer one is dropped.
    async fn send(&mut self, to: &str, about: &About) -> anyhow::Result<bool> {
        let until = (chrono::Utc::now() + chrono::Duration::from_std(NEWS)?).timestamp();
        let answer = self
            .http
            .post(format!("{}/3/device/{to}", self.base))
            .bearer_auth(self.signed()?)
            .header("apns-topic", APP)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-expiration", until.to_string())
            .header("apns-collapse-id", about.place())
            .json(&about.message())
            .send()
            // It names the address, which is this phone's own business.
            .await
            .map_err(reqwest::Error::without_url)?;
        let status = answer.status();
        if status.is_success() {
            return Ok(true);
        }
        let why = answer.json::<Value>().await.unwrap_or_default()["reason"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if status == reqwest::StatusCode::GONE || matches!(why.as_str(), "BadDeviceToken" | "DeviceTokenNotForTopic" | "Unregistered") {
            forget(&self.folder, to);
        }
        if matches!(why.as_str(), "ExpiredProviderToken" | "InvalidProviderToken") {
            self.jwt = None;
        }
        anyhow::bail!("Apple said {status} {why}")
    }
}

/// Watches for as long as the daemon runs.
pub fn watch(engine: Engine, board: BoardState, pairing: Arc<PairingState>) {
    tokio::spawn(async move {
        let mut apple = match Apple::new(board.push_folder().to_path_buf(), APPLE) {
            Ok(a) => a,
            Err(e) => return tracing::warn!(error = %e, "phone notifications: off"),
        };
        let mut judge = Judge::default();
        let mut agents: (Option<Instant>, Vec<Waiting>) = (None, vec![]);
        loop {
            tokio::time::sleep(LOOK).await;
            let to: Vec<Phone> = phones(&apple.folder).into_iter().filter(|p| pairing.is_paired(&p.device)).collect();
            if to.is_empty() {
                continue;
            }
            let guard = board.guard_now().await;
            let sessions = {
                let engine = engine.clone();
                tokio::task::spawn_blocking(move || engine.list()).await
            };
            // Without them a stuck session would look new the next time.
            let Ok(Ok(sessions)) = sessions else { continue };
            if agents.0.is_none_or(|at| at.elapsed() >= LOOK_AT_BOARD) {
                // The last answer stands while the board can't be read, for the same reason.
                match board.now().await {
                    Some(v) => agents = (Some(Instant::now()), asking(&v)),
                    None => agents.0 = Some(Instant::now()),
                }
            }
            let mut waiting = guarded(&guard);
            waiting.extend(stuck(&sessions));
            waiting.extend(agents.1.iter().cloned());
            for about in judge.due(Instant::now(), &waiting, guard["idle"].as_f64()) {
                for phone in &to {
                    match apple.send(&phone.token, &about).await {
                        Ok(_) => tracing::info!(about = about.place(), "phone notifications: sent"),
                        Err(e) => tracing::warn!(error = ?e, about = about.place(), "phone notifications: not sent"),
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier as _;
    use p256::pkcs8::{EncodePrivateKey as _, LineEnding};

    fn with_key() -> (tempfile::TempDir, SigningKey) {
        let dir = tempfile::tempdir().unwrap();
        let secret = p256::SecretKey::from_slice(&[7; 32]).unwrap();
        std::fs::write(dir.path().join("AuthKey_ABC123.p8"), secret.to_pkcs8_pem(LineEnding::LF).unwrap().as_bytes()).unwrap();
        (dir, secret.into())
    }

    fn phone(device: &str, c: char) -> Value {
        json!({"device": device, "token": c.to_string().repeat(64)})
    }

    #[test]
    fn a_phone_has_one_address_and_an_address_one_phone() {
        let (dir, _) = with_key();
        let names = || phones(dir.path()).into_iter().map(|p| p.device).collect::<Vec<_>>();
        register(dir.path(), phone("a", '1')).unwrap();
        register(dir.path(), phone("a", '2')).unwrap();
        register(dir.path(), phone("b", '3')).unwrap();
        assert_eq!(names(), ["a", "b"]);
        // Paired again, under another name.
        register(dir.path(), phone("c", '3')).unwrap();
        assert_eq!(names(), ["a", "c"]);
        forget(dir.path(), &"2".repeat(64));
        assert_eq!(names(), ["c"]);
    }

    #[test]
    fn nonsense_and_a_mac_without_a_key_are_refused() {
        let (dir, _) = with_key();
        for bad in [
            json!({}),
            json!({"device": "a"}),
            json!({"device": "a", "token": "12"}),
            json!({"device": "", "token": "1".repeat(64)}),
            // It becomes part of an address.
            json!({"device": "a", "token": format!("../{}", "1".repeat(64))}),
        ] {
            assert!(register(dir.path(), bad.clone()).is_err(), "{bad}");
        }
        let none = tempfile::tempdir().unwrap();
        assert!(register(none.path(), phone("a", '1')).unwrap_err().contains("no key"));
        assert!(phones(none.path()).is_empty() && phones(dir.path()).is_empty());
    }

    #[test]
    fn apple_can_check_the_signature() {
        let (dir, key) = with_key();
        let (id, path) = key_file(dir.path()).unwrap();
        let j = jwt(&id, &std::fs::read_to_string(path).unwrap(), 1000).unwrap();
        let parts: Vec<&str> = j.split('.').collect();
        let read = |p: &str| serde_json::from_slice::<Value>(&URL_SAFE_NO_PAD.decode(p).unwrap()).unwrap();
        assert_eq!(read(parts[0]), json!({"alg": "ES256", "kid": "ABC123"}));
        assert_eq!(read(parts[1]), json!({"iss": TEAM, "iat": 1000}));
        let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
        key.verifying_key().verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature).unwrap();
        assert!(jwt("x", "not a key", 1).is_err());
    }

    #[test]
    fn only_fixed_words_leave_the_mac() {
        let now = json!({"held": false, "idle": 90.0, "question": {"agent": "ivy", "app": "Messages"}, "signIn": "0D3C"});
        for w in guarded(&now) {
            let said = w.about.message().to_string();
            assert!(said.contains("Approval needed"), "{said}");
            for secret in ["ivy", "Messages", "0D3C"] {
                assert!(!said.contains(secret), "{said}");
            }
        }
        assert_eq!(guarded(&json!({"held": false})), []);
        assert_eq!(guarded(&Value::Null), []);
        let v = About::Question(Some("s1".into())).message();
        assert_eq!(
            (&v["aps"]["alert"]["body"], &v["deepLink"]),
            (&json!("An agent has a question"), &json!("smoothflow://session/s1"))
        );
    }

    fn app(who: &str) -> Waiting {
        guarded(&json!({"question": {"agent": who, "app": "Mail"}})).remove(0)
    }

    fn agent(who: &str) -> Waiting {
        asking(&json!({"repos": [{"cards": [{"who": {"name": who, "needs_you": true}}, {"who": {"name": "x", "needs_you": false}}]}]})).remove(0)
    }

    #[test]
    fn a_question_is_told_once_and_again_when_it_comes_back() {
        let mut j = Judge::default();
        let t = Instant::now();
        assert_eq!(j.due(t, &[app("ivy")], None), [About::App], "also one that waited already");
        assert_eq!(j.due(t + LOOK, &[app("ivy")], None), []);
        assert_eq!(j.due(t + LOOK, &[app("ivy"), app("bob")], None), [About::App]);
        assert_eq!(j.due(t + LOOK, &[], None), []);
        assert_eq!(j.due(t + LOOK, &[app("ivy")], None), [About::App]);
    }

    #[test]
    fn somebody_at_the_mac_sees_it_there() {
        let mut j = Judge::default();
        let t = Instant::now();
        assert_eq!(j.due(t, &[], Some(1.0)), []);
        let both = [app("ivy"), agent("bob")];
        assert_eq!(j.due(t, &both, Some(1.0)), []);
        // Nobody answers it there either.
        assert_eq!(j.due(t + IGNORED, &both, Some(1.0)), [About::App]);
        // Now they left.
        assert_eq!(j.due(t + IGNORED, &both, Some(AWAY)), [About::Question(None)]);
        // Long known by the time they leave.
        assert_eq!(j.due(t, &[agent("eve")], Some(1.0)), []);
        assert_eq!(j.due(t + NEWS + LOOK, &[agent("eve")], Some(AWAY)), []);
    }

    #[test]
    fn agents_make_one_sound_and_old_questions_none() {
        let mut j = Judge::default();
        let t = Instant::now();
        assert_eq!(j.due(t, &[agent("old")], None), []);
        assert_eq!(j.due(t, &[agent("old"), agent("a"), agent("b")], None), [About::Question(None)]);
        assert_eq!(
            j.due(t + QUIET, &[agent("old"), agent("a"), agent("b"), agent("c")], None),
            [About::Question(None)]
        );
    }

    #[test]
    fn a_finished_turn_is_no_question() {
        let session = |id: &str, state: &str, attention: Value| {
            serde_json::from_value::<Session>(json!({
                "id": id, "kind": "claude", "title": "t", "project": "/p", "worktree": "/p", "argv": [], "state": state, "attention": attention,
                "created_at": "2026-12-29T00:00:00Z", "updated_at": "2026-12-29T00:00:00Z",
            }))
            .unwrap()
        };
        let found = stuck(&[
            session("a", "needs_you", json!({"reason": "permission", "request_id": "r1"})),
            session("b", "needs_you", json!({"reason": "question", "detail": "Claude is waiting for your input"})),
            session("c", "needs_you", json!({"reason": "crashed"})),
            session("d", "working", Value::Null),
        ]);
        assert_eq!(
            found,
            [Waiting {
                key: "session a r1".into(),
                about: About::Question(Some("a".into()))
            }]
        );
    }

    #[tokio::test]
    async fn it_is_sent_as_apple_wants_it_and_a_dead_address_is_dropped() {
        use axum::http::{HeaderMap, StatusCode};
        let (dir, _) = with_key();
        register(dir.path(), phone("a", '1')).unwrap();
        register(dir.path(), phone("b", '2')).unwrap();
        let app = axum::Router::new().route(
            "/3/device/{token}",
            axum::routing::post(
                |axum::extract::Path(token): axum::extract::Path<String>, h: HeaderMap, body: String| async move {
                    assert!(h["authorization"].to_str().unwrap().starts_with("Bearer ey"));
                    assert!(h["apns-topic"] == APP && h["apns-push-type"] == "alert" && h["apns-collapse-id"] == "app");
                    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), About::App.message());
                    if token.starts_with('1') {
                        (StatusCode::OK, String::new())
                    } else {
                        (StatusCode::BAD_REQUEST, r#"{"reason":"BadDeviceToken"}"#.into())
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let mut apple = Apple::new(dir.path().into(), &base).unwrap();
        assert!(apple.send(&"1".repeat(64), &About::App).await.unwrap());
        let why = apple.send(&"2".repeat(64), &About::App).await.unwrap_err().to_string();
        assert!(why.contains("BadDeviceToken") && !why.contains("222"), "{why}");
        assert_eq!(phones(dir.path()).len(), 1);
    }

    /// With the real key and an address nobody has, Apple only complains about the address:
    /// `cargo test -p smooai-smooth-daemon apple_takes_our_key -- --ignored`.
    #[tokio::test]
    #[ignore = "asks Apple, with the key of this Mac"]
    async fn apple_takes_our_key() {
        let dir = tempfile::tempdir().unwrap();
        let (_, key) = key_file(&folder()).expect("a key in ~/.smooth/push");
        std::fs::copy(&key, dir.path().join(key.file_name().unwrap())).unwrap();
        let why = Apple::new(dir.path().into(), APPLE)
            .unwrap()
            .send(&"0".repeat(64), &About::App)
            .await
            .unwrap_err();
        assert!(why.to_string().contains("BadDeviceToken"), "{why:?}");
    }
}
