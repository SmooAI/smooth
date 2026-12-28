//! `GET /api/flow/phone?device=<id>` — a phone's own flow socket, for a phone
//! that reaches this machine by itself over the tailnet (SMOODEV-4311).
//!
//! The frames are the ones the relay carries (`flow_e2e`: `flow.pair`,
//! `flow.e2e.open`, then sealed data), without the relay's envelope, so a phone
//! needs neither a Smoo account nor the daemon's token.
//!
//! **Auth.** The route is open: anyone on the tailnet can dial it. What gets in
//! is decided by the first frame, before the engine is touched: a `flow.pair`
//! for a QR that is on screen now, or a `flow.e2e.open` from a paired device.
//! After that [`FlowGuard::sealed`] passes nothing but frames that open with
//! that phone's key; plaintext never does, whatever `SMOOTH_FLOW_E2E_REQUIRED`
//! says. `device` is only a claim about which key to try.
//!
//! A phone without a QR may ask instead: `flow.knock {label, platform}`, see
//! `flow_nearby`. The answers are `flow.knock {number}`, then `flow.knock {url}`
//! with the pairing link, or a `flow.error`, and the socket closes either way. With
//! a `ticket` in it, a phone whose connection dropped asks again and is remembered.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::flow_e2e::{self, Inbound, PairingState};
use crate::flow_nearby::{Answer, Nearby, KNOCK_TTL};
use crate::flow_screen;
use crate::relay::{spawn_bridge_with, FlowGuard};

/// How long a new socket may take to say who it is.
const FIRST_FRAME: Duration = Duration::from_secs(10);
/// Larger than any review or message a phone sends.
const MAX_FRAME: usize = 1024 * 1024;

#[derive(Clone)]
struct PhoneState {
    pairing: Arc<PairingState>,
    /// The daemon's own flow WS, known once the server listens.
    engine_ws: Arc<OnceLock<String>>,
    nearby: Arc<Nearby>,
}

#[derive(Deserialize)]
struct Who {
    device: String,
    /// A ticket for the Mac's screen instead of the flow frames, see `flow_screen`.
    screen: Option<String>,
}

/// The router. Deliberately without the token gate: see the module docs.
pub(crate) fn phone_router(pairing: Arc<PairingState>, engine_ws: Arc<OnceLock<String>>, nearby: Arc<Nearby>) -> Router {
    Router::new()
        .route("/api/flow/phone", get(upgrade))
        .with_state(PhoneState { pairing, engine_ws, nearby })
}

async fn upgrade(State(st): State<PhoneState>, Query(who): Query<Who>, ws: WebSocketUpgrade) -> Response {
    let ok = (1..=80).contains(&who.device.len()) && who.device.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return (StatusCode::BAD_REQUEST, "bad device id").into_response();
    }
    if let Some(ticket) = who.screen {
        if !st.pairing.is_paired(&who.device) || !flow_screen::take_ticket(&ticket) {
            return (StatusCode::FORBIDDEN, "ask again").into_response();
        }
        return ws
            .max_message_size(MAX_FRAME)
            .on_upgrade(|socket| async move { flow_screen::carry(socket, &flow_screen::guard_socket()).await });
    }
    let Some(engine_ws) = st.engine_ws.get().cloned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "still starting").into_response();
    };
    ws.max_message_size(MAX_FRAME)
        .on_upgrade(move |socket| phone_session(socket, who.device, st.pairing, engine_ws, st.nearby))
}

/// `Err` = the refusal to send back.
fn admit(pairing: &PairingState, device: &str, frame: &str) -> Result<(), String> {
    match flow_e2e::classify(frame) {
        Inbound::Pair { pairing_id, .. } if pairing.is_pending(&pairing_id) => Ok(()),
        Inbound::Pair { .. } => Err(flow_e2e::error_frame("pair_failed", "pairing failed — show a fresh QR and scan again")),
        Inbound::Open { .. } if pairing.is_paired(device) => Ok(()),
        Inbound::Open { .. } | Inbound::Data { .. } => Err(flow_e2e::error_frame("e2e_not_paired", "this phone is not paired with this Mac")),
        Inbound::Plain(_) => Err(flow_e2e::error_frame(
            "e2e_required",
            "this Mac only accepts encrypted flow frames; pair it first",
        )),
        Inbound::Malformed(why) => Err(flow_e2e::error_frame("e2e_bad_frame", why)),
    }
}

/// A flow frame, or something to skip: the phone's keepalive is a bare
/// `{"action":"ping"}` that no one needs to answer.
fn is_flow(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v["channel"] == "flow")
}

/// The next flow frame; `None` once the phone is gone.
async fn next_frame(socket: &mut WebSocket) -> Option<String> {
    loop {
        match socket.recv().await? {
            Ok(Message::Text(t)) if is_flow(&t) => return Some(t.to_string()),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[derive(Deserialize)]
struct Knocking {
    r#type: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    platform: String,
    ticket: Option<String>,
}

/// How a waiting phone left: `true` when it said goodbye, `false` when it just went
/// quiet, as iOS makes it when the person switches to another app.
async fn left(socket: &mut WebSocket) -> bool {
    loop {
        match socket.recv().await {
            Some(Ok(Message::Close(_))) => return true,
            Some(Ok(_)) => {}
            None | Some(Err(_)) => return false,
        }
    }
}

/// A phone asks to pair: show it the number, wait for the click, hand it the link.
async fn knock(socket: &mut WebSocket, who: &Knocking, pairing: &PairingState, nearby: &Nearby) {
    let (shown, mut answer) = match nearby.knock(&who.label, &who.platform, who.ticket.as_deref()) {
        Ok(asking) => asking,
        Err(why) => {
            let _ = socket.send(Message::Text(flow_e2e::error_frame("knock_closed", why).into())).await;
            return;
        }
    };
    let number = serde_json::json!({"channel": "flow", "type": "flow.knock", "number": shown.number});
    if socket.send(Message::Text(number.to_string().into())).await.is_err() {
        return;
    }
    let decided = tokio::select! {
        d = answer.wait_for(|a| *a != Answer::Waiting) => d.map_or(Answer::Refused, |a| *a),
        gone = left(socket) => {
            if gone {
                nearby.withdraw(&shown.id);
            }
            return;
        }
        () = tokio::time::sleep(KNOCK_TTL) => Answer::Waiting,
    };
    let reply = match decided {
        Answer::Allowed => serde_json::json!({"channel": "flow", "type": "flow.knock", "url": pairing.begin().to_url()}).to_string(),
        Answer::Refused => flow_e2e::error_frame("knock_refused", "The Mac said no."),
        Answer::Waiting => flow_e2e::error_frame("knock_timeout", "Nobody answered on the Mac."),
    };
    let _ = socket.send(Message::Text(reply.into())).await;
}

async fn phone_session(mut socket: WebSocket, device: String, pairing: Arc<PairingState>, engine_ws: String, nearby: Arc<Nearby>) {
    let Ok(Some(first)) = tokio::time::timeout(FIRST_FRAME, next_frame(&mut socket)).await else {
        return;
    };
    if let Some(who) = serde_json::from_str::<Knocking>(&first).ok().filter(|k| k.r#type == "flow.knock") {
        knock(&mut socket, &who, &pairing, &nearby).await;
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    if let Err(refusal) = admit(&pairing, &device, &first) {
        tracing::info!(%device, %refusal, "flow phone: turned away");
        let _ = socket.send(Message::Text(refusal.into())).await;
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let (to_engine, from_phone) = mpsc::unbounded_channel();
    let (to_phone, mut replies) = mpsc::unbounded_channel();
    let _ = to_engine.send(first);
    let guard = FlowGuard::sealed(device.clone(), pairing);
    let bridge = spawn_bridge_with(device.clone(), engine_ws, from_phone, to_phone, Some(guard), |_, frame| Some(frame.to_string()));
    loop {
        tokio::select! {
            reply = replies.recv() => {
                // `None`: the engine's side ended; the phone dials again.
                let Some(reply) = reply else { break };
                if socket.send(Message::Text(reply.into())).await.is_err() {
                    break;
                }
            }
            frame = next_frame(&mut socket) => {
                let Some(frame) = frame else { break };
                if to_engine.send(frame).is_err() {
                    break;
                }
            }
        }
    }
    bridge.abort();
    let _ = socket.send(Message::Close(None)).await;
    tracing::debug!(%device, "flow phone: gone");
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use tokio_tungstenite::tungstenite::Message as Wire;

    use super::*;
    use crate::flow_e2e::tests::{phone_pair_frame, state, PHONE_DEVICE, PHONE_SALT};
    use crate::flow_e2e::{b64, derive_session_key, open, seal, unb64, DIR_DAEMON_TO_PHONE, DIR_PHONE_TO_DAEMON};

    type Phone = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    /// An engine that says hello and repeats what it is told, behind the route.
    async fn serve(pairing: Arc<PairingState>) -> String {
        let nearby = Arc::new(Nearby::new(pairing.clone()));
        serve_with(pairing, nearby).await
    }

    async fn serve_with(pairing: Arc<PairingState>, nearby: Arc<Nearby>) -> String {
        async fn engine(ws: WebSocketUpgrade) -> Response {
            ws.on_upgrade(|mut s| async move {
                let _ = s.send(Message::Text(r#"{"channel":"flow","type":"flow.hello"}"#.into())).await;
                while let Some(Ok(Message::Text(t))) = s.recv().await {
                    let _ = s
                        .send(Message::Text(json!({"channel":"flow","type":"echo","got":t.as_str()}).to_string().into()))
                        .await;
                }
            })
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let ws = Arc::new(OnceLock::new());
        ws.set(format!("ws://{addr}/engine")).unwrap();
        let app = phone_router(pairing, ws, nearby).route("/engine", get(engine));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("ws://{addr}/api/flow/phone?device=")
    }

    async fn dial(base: &str, device: &str) -> Phone {
        tokio_tungstenite::connect_async(format!("{base}{device}")).await.unwrap().0
    }

    async fn say(p: &mut Phone, text: &str) {
        p.send(Wire::Text(text.into())).await.unwrap();
    }

    /// The next frame, or `None` when the daemon hung up.
    async fn hear(p: &mut Phone) -> Option<Value> {
        match tokio::time::timeout(Duration::from_secs(5), p.next()).await.unwrap() {
            Some(Ok(Wire::Text(t))) => Some(serde_json::from_str(&t).unwrap()),
            _ => None,
        }
    }

    async fn pair(st: &PairingState, base: &str) -> (Phone, [u8; 32]) {
        let (frame, key) = phone_pair_frame(&st.begin(), r#"{"type":"flow.pair.hello","label":"iPhone","platform":"ios"}"#);
        let mut p = dial(base, PHONE_DEVICE).await;
        say(&mut p, &frame).await;
        assert_eq!(hear(&mut p).await.unwrap()["type"], "flow.pair");
        (p, key)
    }

    #[tokio::test]
    async fn a_phone_pairs_opens_and_talks_sealed_both_ways() {
        let st = Arc::new(state());
        let base = serve(st.clone()).await;
        let (mut p, key) = pair(&st, &base).await;
        assert!(st.is_paired(PHONE_DEVICE));

        // The keepalive in between is nobody's business.
        say(&mut p, r#"{"action":"ping"}"#).await;
        say(
            &mut p,
            &json!({"channel":"flow","v":1,"type":"flow.e2e.open","salt":b64(&PHONE_SALT)}).to_string(),
        )
        .await;
        let opened = hear(&mut p).await.unwrap();
        assert_eq!(opened["type"], "flow.e2e.open");
        let salt: [u8; 16] = unb64(opened["salt"].as_str().unwrap()).unwrap().try_into().unwrap();
        let session = derive_session_key(&key, &PHONE_SALT, &salt);
        let read = |v: &Value| {
            assert!(v.get("type").is_none(), "a sealed frame shows nothing: {v}");
            let pt = open(
                &session,
                DIR_DAEMON_TO_PHONE,
                v["n"].as_u64().unwrap(),
                &unb64(v["ct"].as_str().unwrap()).unwrap(),
            )
            .unwrap();
            serde_json::from_slice::<Value>(&pt).unwrap()
        };
        assert_eq!(read(&hear(&mut p).await.unwrap())["type"], "flow.hello");
        let ct = seal(&session, DIR_PHONE_TO_DAEMON, 1, br#"{"channel":"flow","type":"flow.hello"}"#).unwrap();
        say(&mut p, &json!({"channel":"flow","v":1,"n":1,"ct":b64(&ct)}).to_string()).await;
        assert_eq!(read(&hear(&mut p).await.unwrap())["type"], "echo");

        // Forgotten on the Mac: the open socket stops working at once.
        st.revoke(PHONE_DEVICE).unwrap();
        let ct = seal(&session, DIR_PHONE_TO_DAEMON, 2, b"{}").unwrap();
        say(&mut p, &json!({"channel":"flow","v":1,"n":2,"ct":b64(&ct)}).to_string()).await;
        assert_eq!(hear(&mut p).await.unwrap()["code"], "e2e_revoked");
    }

    #[tokio::test]
    async fn strangers_get_a_refusal_and_never_the_engine() {
        let st = Arc::new(state());
        let base = serve(st.clone()).await;
        let (stale, _) = phone_pair_frame(&state().begin(), r#"{"type":"flow.pair.hello"}"#);
        let salt = b64(&PHONE_SALT);
        for (first, code) in [
            (r#"{"channel":"flow","type":"flow.hello"}"#.to_string(), "e2e_required"),
            (json!({"channel":"flow","v":1,"type":"flow.e2e.open","salt":salt}).to_string(), "e2e_not_paired"),
            (json!({"channel":"flow","v":1,"n":1,"ct":"AAAA"}).to_string(), "e2e_not_paired"),
            (json!({"channel":"flow","v":9,"type":"x"}).to_string(), "e2e_bad_frame"),
            (stale, "pair_failed"),
        ] {
            let mut p = dial(&base, "phone-stranger").await;
            say(&mut p, &first).await;
            assert_eq!(hear(&mut p).await.unwrap()["code"], code, "{first}");
            assert!(hear(&mut p).await.is_none(), "hung up after {first}");
        }
        assert!(st.list().is_empty());
    }

    #[tokio::test]
    async fn knocking_needs_the_open_screen_and_the_click() {
        const KNOCK: &str = r#"{"channel":"flow","type":"flow.knock","label":"iPhone","platform":"ios"}"#;
        let st = Arc::new(state());
        let nearby = Arc::new(Nearby::new(st.clone()));
        let base = serve_with(st.clone(), nearby.clone()).await;
        let ask = || async {
            let mut p = dial(&base, PHONE_DEVICE).await;
            say(&mut p, KNOCK).await;
            let v = hear(&mut p).await.unwrap();
            (p, v)
        };

        let (mut p, v) = ask().await;
        assert_eq!(v["code"], "knock_closed");
        assert!(hear(&mut p).await.is_none());

        nearby.look();
        let (mut p, v) = ask().await;
        let shown = nearby.look().unwrap();
        assert_eq!(v["number"], shown.number);
        assert!(v.get("url").is_none(), "nothing to use before the click");
        nearby.answer(&shown.id, false);
        assert_eq!(hear(&mut p).await.unwrap()["code"], "knock_refused");

        let (mut p, _) = ask().await;
        nearby.answer(&nearby.look().unwrap().id, true);
        let link = hear(&mut p).await.unwrap();
        let qr = flow_e2e::QrPayload::parse(link["url"].as_str().unwrap()).unwrap();
        assert!(hear(&mut p).await.is_none(), "a link, not a session");
        assert!(!st.is_paired(PHONE_DEVICE));
        // From here it is the ordinary pairing.
        let (frame, _) = phone_pair_frame(&qr, r#"{"type":"flow.pair.hello","label":"iPhone","platform":"ios"}"#);
        let mut p = dial(&base, PHONE_DEVICE).await;
        say(&mut p, &frame).await;
        assert_eq!(hear(&mut p).await.unwrap()["type"], "flow.pair");
        assert!(st.is_paired(PHONE_DEVICE));

        // A phone that gives up takes its question along.
        let (mut p, _) = ask().await;
        p.close(None).await.unwrap();
        for _ in 0..50 {
            if nearby.look().is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("still asking");
    }

    /// The person switches to another app to click Allow, and iOS cuts the connection.
    #[tokio::test]
    async fn a_phone_cut_off_while_asking_comes_back_for_the_answer() {
        const KNOCK: &str = r#"{"channel":"flow","type":"flow.knock","label":"iPhone","platform":"ios","ticket":"3f6b1c9e-ticket-of-one-phone"}"#;
        let st = Arc::new(state());
        st.set_direct("https://studio.tail1234.ts.net".into());
        let nearby = Arc::new(Nearby::new(st.clone()));
        let base = serve_with(st.clone(), nearby.clone()).await;
        nearby.look();
        let mut p = dial(&base, PHONE_DEVICE).await;
        say(&mut p, KNOCK).await;
        let number = hear(&mut p).await.unwrap()["number"].clone();
        drop(p);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let shown = nearby.look().unwrap();
        assert!(nearby.answer(&shown.id, true));
        let mut p = dial(&base, PHONE_DEVICE).await;
        say(&mut p, KNOCK).await;
        assert_eq!(hear(&mut p).await.unwrap()["number"], number);
        assert!(hear(&mut p).await.unwrap()["url"].as_str().unwrap().starts_with("smoothflow://pair?"));
    }

    #[tokio::test]
    async fn a_paired_phones_name_is_not_enough() {
        let st = Arc::new(state());
        let base = serve(st.clone()).await;
        drop(pair(&st, &base).await);
        let mut p = dial(&base, PHONE_DEVICE).await;
        say(
            &mut p,
            &json!({"channel":"flow","v":1,"type":"flow.e2e.open","salt":b64(&PHONE_SALT)}).to_string(),
        )
        .await;
        assert_eq!(hear(&mut p).await.unwrap()["type"], "flow.e2e.open");
        assert!(hear(&mut p).await.unwrap().get("ct").is_some(), "the hello is ciphertext");
        // Plaintext, then something sealed with a guessed key.
        say(&mut p, r#"{"channel":"flow","type":"flow.new"}"#).await;
        assert_eq!(hear(&mut p).await.unwrap()["code"], "e2e_required");
        let ct = seal(&[7; 32], DIR_PHONE_TO_DAEMON, 1, br#"{"channel":"flow","type":"flow.new"}"#).unwrap();
        say(&mut p, &json!({"channel":"flow","v":1,"n":1,"ct":b64(&ct)}).to_string()).await;
        assert_eq!(hear(&mut p).await.unwrap()["code"], "e2e_bad_frame");
    }

    #[tokio::test]
    async fn a_bad_device_id_is_refused_before_the_upgrade() {
        let base = serve(Arc::new(state())).await;
        for bad in ["", "a%20b", "x%01flow"] {
            assert!(tokio_tungstenite::connect_async(format!("{base}{bad}")).await.is_err(), "{bad:?}");
        }
    }
}
