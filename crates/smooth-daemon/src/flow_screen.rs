//! The Mac's screen on its way to a paired phone (SMOODEV-4327).
//!
//! The daemon carries bytes between the phone and `SmoothFlow Guard` and can't read them:
//! the two encrypt to each other (`Guard/Shared/ScreenLink.swift`), and the Guard decides who
//! sees the screen. Agents can reach the daemon, so nothing here may count as permission.
//!
//! A paired phone asks for a ticket over its sealed flow socket (`flow.board`, ask `screen`)
//! and dials the address it knows with it: `/api/flow/phone?device=…&screen=<ticket>`. The
//! ticket only keeps others on the tailnet from bothering the person at the Mac.
//!
//! A message is one binary WebSocket message on the phone's side, and four bytes of length
//! (big endian) and the message on the Guard's.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

const TICKET_TTL: Duration = Duration::from_secs(30);
/// More than any picture; the phone takes no more either.
const MAX_DOWN: usize = 8 * 1024 * 1024;
/// The phone only ever says small things.
const MAX_UP: usize = 64 * 1024;

static TICKETS: Tickets = Tickets(Mutex::new(Vec::new()));

struct Tickets(Mutex<Vec<(String, Instant)>>);

impl Tickets {
    fn issue(&self, now: Instant) -> String {
        let ticket = uuid::Uuid::new_v4().simple().to_string();
        let mut all = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.retain(|(_, until)| *until > now);
        all.push((ticket.clone(), now + TICKET_TTL));
        ticket
    }

    /// Good once.
    fn take(&self, ticket: &str, now: Instant) -> bool {
        let mut all = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.retain(|(_, until)| *until > now);
        let before = all.len();
        all.retain(|(t, _)| t != ticket);
        all.len() < before
    }
}

pub(crate) fn issue_ticket() -> String {
    TICKETS.issue(Instant::now())
}

pub(crate) fn take_ticket(ticket: &str) -> bool {
    TICKETS.take(ticket, Instant::now())
}

/// Where the Guard listens, next to the socket for `th computer`.
pub(crate) fn guard_socket() -> PathBuf {
    dirs_next::home_dir().unwrap_or_default().join(".smooth/computer/screen.sock")
}

/// The next message; `None` when the other side is gone or sends something too long.
async fn read_message(from: &mut (impl AsyncRead + Unpin)) -> Option<Vec<u8>> {
    let len = from.read_u32().await.ok()? as usize;
    if len > MAX_DOWN {
        return None;
    }
    let mut message = vec![0; len];
    from.read_exact(&mut message).await.ok()?;
    Some(message)
}

async fn write_message(to: &mut (impl AsyncWrite + Unpin), message: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(message.len()).map_err(std::io::Error::other)?;
    to.write_u32(len).await?;
    to.write_all(message).await
}

/// Carries both ways until one side leaves. Each way waits for its receiver, so a slow
/// phone makes the Guard skip pictures instead of filling memory here.
#[cfg(unix)]
pub(crate) async fn carry(mut phone: WebSocket, guard: &Path) {
    use futures_util::{SinkExt as _, StreamExt as _};
    let Ok(stream) = tokio::net::UnixStream::connect(guard).await else {
        let _ = phone
            .send(Message::Text(
                r#"{"error":"SmoothFlow isn't open on your Mac, or needs an update there."}"#.into(),
            ))
            .await;
        let _ = phone.send(Message::Close(None)).await;
        return;
    };
    let (mut from_guard, mut to_guard) = stream.into_split();
    let (mut to_phone, mut from_phone) = phone.split();
    let down = async {
        while let Some(message) = read_message(&mut from_guard).await {
            if to_phone.send(Message::Binary(message.into())).await.is_err() {
                return;
            }
        }
        let _ = to_phone.send(Message::Close(None)).await;
    };
    let up = async {
        while let Some(Ok(message)) = from_phone.next().await {
            match message {
                Message::Binary(b) if b.len() <= MAX_UP => {
                    if write_message(&mut to_guard, &b).await.is_err() {
                        return;
                    }
                }
                Message::Binary(_) | Message::Close(_) => return,
                _ => {}
            }
        }
    };
    tokio::select! {
        () = down => {}
        () = up => {}
    }
}

#[cfg(not(unix))]
pub(crate) async fn carry(mut phone: WebSocket, _: &Path) {
    let _ = phone.send(Message::Text(r#"{"error":"Only a Mac shows its screen for now."}"#.into())).await;
    let _ = phone.send(Message::Close(None)).await;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_is_good_once_and_not_for_long() {
        let (tickets, now) = (Tickets(Mutex::new(Vec::new())), Instant::now());
        let (a, b) = (tickets.issue(now), tickets.issue(now));
        assert_ne!(a, b);
        assert!(!tickets.take("", now));
        assert!(tickets.take(&a, now));
        assert!(!tickets.take(&a, now));
        assert!(!tickets.take(&b, now + TICKET_TTL));
    }

    #[tokio::test]
    async fn messages_keep_their_edges() {
        let (mut one, mut other) = tokio::io::duplex(1 << 16);
        for m in [&b"picture"[..], b"", b"next"] {
            write_message(&mut one, m).await.unwrap();
        }
        for m in [&b"picture"[..], b"", b"next"] {
            assert_eq!(read_message(&mut other).await.unwrap(), m);
        }
        one.write_u32(u32::MAX).await.unwrap();
        assert!(read_message(&mut other).await.is_none(), "too long");
        drop(one);
        assert!(read_message(&mut other).await.is_none(), "gone");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bytes_go_both_ways_until_the_guard_leaves() {
        use axum::extract::ws::WebSocketUpgrade;
        use futures_util::{SinkExt as _, StreamExt as _};
        use tokio_tungstenite::tungstenite::Message as Wire;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screen.sock");
        let (at, missing) = (path.clone(), dir.path().join("nobody.sock"));
        let app = axum::Router::new()
            .route(
                "/",
                axum::routing::get(move |ws: WebSocketUpgrade| async move { ws.on_upgrade(move |s| async move { carry(s, &at).await }) }),
            )
            .route(
                "/shut",
                axum::routing::get(move |ws: WebSocketUpgrade| async move { ws.on_upgrade(move |s| async move { carry(s, &missing).await }) }),
            );
        let guard = tokio::net::UnixListener::bind(&path).unwrap();
        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(tcp, app).await });

        let (mut phone, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/")).await.unwrap();
        let (mut mac, _) = guard.accept().await.unwrap();
        phone.send(Wire::Binary(b"commit".to_vec().into())).await.unwrap();
        assert_eq!(read_message(&mut mac).await.unwrap(), b"commit");
        let picture = vec![7; 300_000];
        write_message(&mut mac, &picture).await.unwrap();
        assert_eq!(phone.next().await.unwrap().unwrap().into_data().to_vec(), picture);
        drop(mac);
        assert!(matches!(phone.next().await, Some(Ok(Wire::Close(_))) | None));

        let (mut phone, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/shut")).await.unwrap();
        assert!(phone.next().await.unwrap().unwrap().into_text().unwrap().contains("SmoothFlow isn't open"));
    }
}
