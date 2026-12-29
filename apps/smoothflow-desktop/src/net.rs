//! The flow WebSocket, on its own thread with a tokio runtime. Frames come
//! out as [`Event`]s on a futures channel the UI awaits; frames go in through
//! [`Outbox`]. Reconnects with backoff, re-reading the address each time (the
//! SmoothFlow daemon may have restarted on a new port).

use std::path::PathBuf;
use std::time::Duration;

use futures::channel::mpsc as fmpsc;
use futures::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::discovery;
use crate::frames::{self, Inbound};

/// What the UI hears about the connection.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant, reason = "one per frame on a channel; boxing every frame buys nothing")]
pub enum Event {
    Connecting,
    /// Connected to this endpoint (its address and token also serve HTTP).
    Connected(discovery::Endpoint),
    Offline(String),
    Frame(Inbound),
}

/// Sends a text frame to the engine; dropped while offline.
#[derive(Clone)]
pub struct Outbox(mpsc::UnboundedSender<String>);

impl Outbox {
    pub fn send(&self, frame: String) {
        let _ = self.0.send(frame);
    }

    /// An outbox and the receiving end of it, not connected to anything
    /// (unit tests read what would have been sent).
    #[must_use]
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self(tx), rx)
    }
}

/// Said where no daemon left its address.
pub const NONE_RUNS: &str = "no flow engine advertised — start SmoothFlow's daemon or `th up`";

/// Start the connection thread, discovering the engine on this machine
/// (`discovery::discover`: the environment, then `smooth_dir`).
#[must_use]
pub fn start(smooth_dir: PathBuf) -> (Outbox, fmpsc::UnboundedReceiver<Event>) {
    start_with(move || discovery::discover(&smooth_dir).ok_or_else(|| NONE_RUNS.to_string()))
}

/// Start the connection thread with `locate` finding the engine, re-run
/// before every (re)connect, or saying why there is none. The e2e test passes
/// `discovery::discover_in(scratch, no env)` so a developer's
/// `$SMOOTH_FLOW_ADDR` can never point it at their real daemon.
#[must_use]
pub fn start_with(locate: impl FnMut() -> Result<discovery::Endpoint, String> + Send + 'static) -> (Outbox, fmpsc::UnboundedReceiver<Event>) {
    let (out_tx, out_rx) = mpsc::unbounded_channel::<String>();
    let (ev_tx, ev_rx) = fmpsc::unbounded::<Event>();
    std::thread::Builder::new()
        .name("smoothflow-net".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                let _ = ev_tx.unbounded_send(Event::Offline("could not start the network runtime".into()));
                return;
            };
            rt.block_on(run(locate, out_rx, ev_tx));
        })
        .ok();
    (Outbox(out_tx), ev_rx)
}

async fn run(
    mut locate: impl FnMut() -> Result<discovery::Endpoint, String>,
    mut out_rx: mpsc::UnboundedReceiver<String>,
    ev_tx: fmpsc::UnboundedSender<Event>,
) {
    let mut backoff = Duration::from_millis(500);
    loop {
        let _ = ev_tx.unbounded_send(Event::Connecting);
        let endpoint = match locate() {
            Ok(found) => found,
            Err(why) => {
                let _ = ev_tx.unbounded_send(Event::Offline(why));
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(10));
                continue;
            }
        };
        match tokio_tungstenite::connect_async(endpoint.ws_url()).await {
            Ok((ws, _)) => {
                backoff = Duration::from_millis(500);
                let _ = ev_tx.unbounded_send(Event::Connected(endpoint.clone()));
                let (mut sink, mut source) = ws.split();
                loop {
                    tokio::select! {
                        msg = source.next() => match msg {
                            Some(Ok(Message::Text(t))) => {
                                if let Some(f) = frames::parse(&t) {
                                    let _ = ev_tx.unbounded_send(Event::Frame(f));
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            Some(Ok(_)) => {}
                            Some(Err(e)) => {
                                let _ = ev_tx.unbounded_send(Event::Offline(e.to_string()));
                                break;
                            }
                        },
                        out = out_rx.recv() => match out {
                            Some(frame) => {
                                if sink.send(Message::Text(frame.into())).await.is_err() {
                                    break;
                                }
                            }
                            None => return,
                        },
                    }
                }
                let _ = ev_tx.unbounded_send(Event::Offline(format!("disconnected from {}", endpoint.addr)));
            }
            Err(e) => {
                let _ = ev_tx.unbounded_send(Event::Offline(format!("{} — {e}", endpoint.addr)));
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}
