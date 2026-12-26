//! A phone finds this machine by itself, and asks to pair (SMOODEV-4312).
//!
//! Like Bluetooth, this only happens while the person has the phones screen
//! open: whoever shows it keeps calling [`Nearby::look`], and everything here
//! ends [`WINDOW`] after the last call.
//!
//! **Being found.** On the local network by Bonjour (`_smoothflow._tcp`). A
//! tailnet has no broadcast and tells a phone's apps nothing about its machines,
//! but this machine can see the phones, so it sends the owner's own ones a small
//! packet ([`UDP_PORT`]). Both carry only the short name and the tailnet
//! address, which is no use to anyone outside the tailnet.
//!
//! **Asking.** The phone sends `flow.knock` on `/api/flow/phone`. Both screens
//! show the same number, chosen here; when the person clicks Allow, the phone
//! gets an ordinary pairing link, the one the QR would have shown, over the TLS
//! connection that ends on this machine.
//!
//! A phone that goes quiet while it waits is often just in someone's hand: they
//! switched to another app to reach this very screen, and iOS paused the one that
//! asked. So its question stays up, and so does the answer. The phone asks again
//! with the same `ticket`, a secret it made for this one question.

use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use crate::flow_e2e::PairingState;

/// How long one look keeps this machine findable.
const WINDOW: Duration = Duration::from_secs(10);
/// How long a phone may wait for the click.
pub const KNOCK_TTL: Duration = Duration::from_secs(300);
const ANNOUNCE_EVERY: Duration = Duration::from_secs(2);
/// Where the app listens for a machine on the tailnet.
const UDP_PORT: u16 = 8449;

/// What the person decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Allowed,
    Refused,
}

/// A phone that wants in.
#[derive(Debug, Clone, Serialize)]
pub struct Knock {
    pub id: String,
    pub label: String,
    pub platform: String,
    /// On both screens.
    pub number: String,
}

struct Pending {
    knock: Knock,
    at: Instant,
    /// How the phone picks up where it left off. Phones from before this send none,
    /// and their question ends with their connection.
    ticket: Option<String>,
    answer: watch::Sender<Answer>,
}

impl Pending {
    fn is_live(&self) -> bool {
        self.at.elapsed() <= KNOCK_TTL && (self.ticket.is_some() || !self.answer.is_closed())
    }

    /// Still a question for the person.
    fn is_open(&self) -> bool {
        self.is_live() && *self.answer.borrow() == Answer::Waiting
    }
}

#[derive(Default)]
struct Inner {
    until: Option<Instant>,
    announcing: bool,
    pending: Option<Pending>,
}

impl Inner {
    fn is_open(&self) -> bool {
        self.until.is_some_and(|t| t > Instant::now())
    }
}

pub struct Nearby {
    pairing: Arc<PairingState>,
    inner: Mutex<Inner>,
}

impl Nearby {
    pub fn new(pairing: Arc<PairingState>) -> Self {
        Self {
            pairing,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The phones screen is open: be findable a little longer. Returns the phone
    /// that is asking, if any.
    pub fn look(self: &Arc<Self>) -> Option<Knock> {
        let mut inner = self.lock();
        inner.until = Some(Instant::now() + WINDOW);
        inner.pending.take_if(|p| !p.is_live());
        let knock = inner.pending.as_ref().filter(|p| p.is_open()).map(|p| p.knock.clone());
        if !inner.announcing {
            if let Some(url) = self.pairing.direct() {
                inner.announcing = true;
                tokio::spawn(announce(self.clone(), url));
            }
        }
        drop(inner);
        knock
    }

    /// A phone asks, or comes back for the answer. `Err` is the sentence for its screen.
    pub fn knock(&self, label: &str, platform: &str, ticket: Option<&str>) -> Result<(Knock, watch::Receiver<Answer>), &'static str> {
        let ticket = ticket.filter(|t| (16..=80).contains(&t.len()));
        let mut inner = self.lock();
        if let Some(p) = inner
            .pending
            .as_ref()
            .filter(|p| p.is_live() && ticket.is_some() && p.ticket.as_deref() == ticket)
        {
            return Ok((p.knock.clone(), p.answer.subscribe()));
        }
        if !inner.is_open() {
            return Err("On your Mac, open Settings, Phones, then try again.");
        }
        if inner.pending.as_ref().is_some_and(Pending::is_open) {
            return Err("Another phone is asking right now. Try again in a moment.");
        }
        let id = uuid::Uuid::new_v4();
        let knock = Knock {
            id: id.simple().to_string(),
            label: clean(label).unwrap_or_else(|| "A phone".into()),
            platform: clean(platform).unwrap_or_default(),
            number: number(id.as_u128()),
        };
        let (answer, wait) = watch::channel(Answer::Waiting);
        inner.pending = Some(Pending {
            knock: knock.clone(),
            at: Instant::now(),
            ticket: ticket.map(ToString::to_string),
            answer,
        });
        drop(inner);
        Ok((knock, wait))
    }

    /// The person clicked. False = that phone isn't asking any more.
    pub fn answer(&self, id: &str, allow: bool) -> bool {
        let mut inner = self.lock();
        inner.pending.take_if(|p| !p.is_live());
        let Some(p) = inner.pending.as_ref().filter(|p| p.is_open() && p.knock.id == id) else {
            return false;
        };
        p.answer.send_replace(if allow { Answer::Allowed } else { Answer::Refused });
        true
    }

    /// The phone took its question back.
    pub fn withdraw(&self, id: &str) {
        self.lock().pending.take_if(|p| p.knock.id == id);
    }
}

/// Text from a phone that nobody knows yet: one short line.
fn clean(text: &str) -> Option<String> {
    let line: String = text.chars().filter(|c| !c.is_control()).take(40).collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// `48 21`.
fn number(random: u128) -> String {
    let n = random % 10_000;
    format!("{:02} {:02}", n / 100, n % 100)
}

/// `marvin` from `https://marvin.tail1234.ts.net:8447`.
fn short_name(url: &str) -> &str {
    let host = url.trim_start_matches("https://");
    host.split(['.', ':', '/']).next().unwrap_or(host)
}

fn packet(url: &str) -> String {
    serde_json::json!({ "smoothflow": 1, "name": short_name(url), "url": url }).to_string()
}

/// The command that announces a Bonjour service for as long as it runs.
fn bonjour(url: &str) -> (&'static str, Vec<String>) {
    let port = url.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(443).to_string();
    let (name, txt) = (short_name(url).to_string(), format!("u={url}"));
    if cfg!(target_os = "macos") {
        ("/usr/bin/dns-sd", vec!["-R".into(), name, "_smoothflow._tcp".into(), "local".into(), port, txt])
    } else {
        ("avahi-publish", vec!["-s".into(), name, "_smoothflow._tcp".into(), port, txt])
    }
}

async fn announce(nearby: Arc<Nearby>, url: String) {
    let (command, args) = bonjour(&url);
    // Gone with this task. Without it there is still the tailnet.
    let _bonjour = tokio::process::Command::new(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let udp = tokio::net::UdpSocket::bind("0.0.0.0:0").await.ok();
    let packet = packet(&url);
    loop {
        if let Some(udp) = &udp {
            // Asked again each time: a phone may have just come online.
            for phone in tokio::task::spawn_blocking(crate::tailscale::own_phones).await.unwrap_or_default() {
                let _ = udp.send_to(packet.as_bytes(), (phone, UDP_PORT)).await;
            }
        }
        tokio::time::sleep(ANNOUNCE_EVERY).await;
        let mut inner = nearby.lock();
        // A new address starts over on the next look.
        if !inner.is_open() || nearby.pairing.direct().as_deref() != Some(&url) {
            inner.announcing = false;
            break;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::flow_e2e::tests::state;

    fn nearby() -> Arc<Nearby> {
        Arc::new(Nearby::new(Arc::new(state())))
    }

    #[tokio::test]
    async fn nobody_can_ask_while_the_screen_is_closed() {
        let n = nearby();
        assert!(n.knock("iPhone", "ios", None).is_err());
        assert!(n.look().is_none());
        assert!(n.knock("iPhone", "ios", None).is_ok());
    }

    #[tokio::test]
    async fn one_phone_at_a_time_and_the_answer_reaches_it() {
        let n = nearby();
        n.look();
        let (knock, wait) = n.knock("  Brent's\n iPhone ", "ios", None).unwrap();
        assert_eq!(knock.label, "Brent's iPhone");
        assert!(n.knock("Other", "ios", None).is_err());
        assert_eq!(n.look().unwrap().number, knock.number);
        assert!(!n.answer("someone-else", true));
        assert_eq!(*wait.borrow(), Answer::Waiting);
        assert!(n.answer(&knock.id, true));
        assert_eq!(*wait.borrow(), Answer::Allowed);
        assert!(!n.answer(&knock.id, true), "once");
        assert!(n.look().is_none());
    }

    #[tokio::test]
    async fn a_phone_that_left_makes_room() {
        let n = nearby();
        n.look();
        let (knock, wait) = n.knock("iPhone", "ios", None).unwrap();
        drop(wait);
        assert!(n.look().is_none());
        assert!(!n.answer(&knock.id, true));
        assert!(n.knock("Other", "ios", None).is_ok());
    }

    const TICKET: &str = "3f6b1c9e-ticket-of-one-phone";

    #[tokio::test]
    async fn a_paused_phone_keeps_its_question_and_gets_the_answer() {
        let n = nearby();
        n.look();
        let (knock, wait) = n.knock("iPhone", "ios", Some(TICKET)).unwrap();
        drop(wait);
        assert_eq!(n.look().unwrap().id, knock.id, "still on the screen");
        assert!(n.knock("Other", "ios", Some("another-phones-ticket")).is_err());
        assert!(n.answer(&knock.id, true));
        assert!(n.look().is_none(), "answered");
        assert!(!n.answer(&knock.id, false), "once");
        // The screen may be closed by then.
        n.lock().until = None;
        let (again, wait) = n.knock("iPhone", "ios", Some(TICKET)).unwrap();
        assert_eq!(again.number, knock.number);
        assert_eq!(*wait.borrow(), Answer::Allowed);
        for guess in [None, Some("another-phones-ticket"), Some("")] {
            assert!(n.knock("iPhone", "ios", guess).is_err(), "{guess:?} is not that phone");
        }
    }

    #[tokio::test]
    async fn a_phone_can_take_its_question_back() {
        let n = nearby();
        n.look();
        let (knock, _wait) = n.knock("iPhone", "ios", Some(TICKET)).unwrap();
        n.withdraw("someone-else");
        assert!(n.look().is_some());
        n.withdraw(&knock.id);
        assert!(n.look().is_none());
        assert!(!n.answer(&knock.id, true));
    }

    #[test]
    fn only_the_short_name_and_the_address_go_out() {
        let url = "https://marvin.tail1234.ts.net:8447";
        assert_eq!(short_name(url), "marvin");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&packet(url)).unwrap(),
            serde_json::json!({ "smoothflow": 1, "name": "marvin", "url": url })
        );
        let (_, args) = bonjour(url);
        assert!(args.contains(&"8447".to_string()) && args.contains(&format!("u={url}")));
        assert!(bonjour("https://m.ts.net").1.contains(&"443".to_string()));
    }

    #[test]
    fn numbers_keep_their_zeros_and_labels_stay_short() {
        assert_eq!(number(7), "00 07");
        assert_eq!(number(14821), "48 21");
        assert_eq!(clean("\u{1b}\n "), None);
        assert_eq!(clean(&"x".repeat(500)).unwrap().len(), 40);
    }
}
