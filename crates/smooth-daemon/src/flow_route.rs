//! `/api/flow/*` — the SmoothFlow engine's transport (epic th-6ac036, lane A
//! th-7f0af3).
//!
//! `GET /api/flow/ws` is the flow WebSocket (a sibling of the operator's
//! canonical `/ws`, which the daemon cannot intercept). HTTP siblings cover
//! the one-shot calls. `POST /api/flow/hooks` is where Claude Code hook
//! scripts report; a `PermissionRequest` is held open (≤120 s) until a
//! `flow.approve` answers it.
//!
//! **Auth.** Every route except `/api/flow/hooks` requires the daemon's local
//! token (`?token=`, `Authorization: Bearer`, or `X-Smooth-Token`) — a flow
//! session is a shell on this machine, and the daemon may be reachable over a
//! tailnet. Hooks authenticate differently (th-91d032): each engine launch is
//! issued its own hook token, presented in `X-Smooth-Flow-Hook-Token`, which
//! speaks for that one session only. A tokenless hook reaches adopted rows
//! only, is refused through a browser or proxy, and can never open an
//! approvable permission request. See `smooth_flow::hook_auth`. Every hook
//! reply is still a 200: the hook script must never block the harness.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::board_route::BoardState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_flow::diff::{DiffBase, HunkAction, ReviewComment};
use smooth_flow::protocol::{client_seq, parse_client_frame, CandidateSpec};
use smooth_flow::{ClientFrame, Decision, Engine, HookCaller, HookEvent, HookReply, NewRequest, ReplayReason, ServerFrame, SessionKind};

/// Route error: status + `{"error": …}` body (small, so clippy's
/// `result_large_err` stays quiet).
type ApiErr = (StatusCode, Json<Value>);

/// How long a `PermissionRequest` hook is held open waiting for `flow.approve`.
pub const HOOK_LONG_POLL: Duration = Duration::from_secs(120);
/// Supervision cadence.
const SUPERVISE_EVERY: Duration = Duration::from_secs(2);

/// Shared state for the flow routes.
#[derive(Clone)]
pub struct FlowState {
    engine: Engine,
    token: Option<Arc<String>>,
    /// What answers `flow.board`. `None` = this server has no board.
    board: Option<BoardState>,
}

/// The `/api/flow/*` router. `token` = the daemon's local token (`None`
/// disables the gate — tests only).
pub fn flow_router(engine: Engine, token: Option<String>) -> Router {
    flow_router_with(engine, token, None)
}

/// [`flow_router`] whose socket also answers for the board.
pub fn flow_router_with(engine: Engine, token: Option<String>, board: Option<BoardState>) -> Router {
    let state = FlowState {
        engine,
        token: token.map(Arc::new),
        board,
    };
    Router::new()
        .route("/api/flow/ws", get(ws_upgrade))
        .route("/api/flow/sessions", get(list_sessions).post(new_session))
        .route("/api/flow/sessions/{id}/input", post(input))
        .route("/api/flow/sessions/{id}/resize", post(resize))
        .route("/api/flow/sessions/{id}/approve", post(approve))
        .route("/api/flow/sessions/{id}/kill", post(kill))
        .route("/api/flow/sessions/{id}/rename", post(rename))
        .route("/api/flow/sessions/{id}/close", post(close))
        .route("/api/flow/sessions/{id}/send", post(send_text))
        .route("/api/flow/sessions/{id}/snapshot", get(snapshot))
        .route("/api/flow/sessions/{id}/handoff", get(handoff))
        // th-26f5b9: SmoothFlow Diff — twins of the flow.diff* WS frames.
        .route("/api/flow/sessions/{id}/diff", get(get_diff))
        .route("/api/flow/sessions/{id}/diff/revert", post(diff_revert))
        .route("/api/flow/sessions/{id}/diff/stage", post(diff_stage))
        .route("/api/flow/sessions/{id}/diff/unstage", post(diff_unstage))
        .route("/api/flow/sessions/{id}/diff/review", post(diff_review))
        // th-1efb59: fan-out over HTTP, so MCP and agent tools need no WS.
        .route("/api/flow/fanout", post(fanout_new))
        .route("/api/flow/fanout/{id}/pick", post(fanout_pick))
        .route("/api/flow/hooks", post(hooks))
        // th-0f6126: the harness manifests + the user's sort/hide prefs.
        .route("/api/flow/harnesses", get(list_harnesses))
        .route("/api/flow/harnesses/prefs", put(put_harness_prefs))
        // th-c103c1: the zero-friction New Session dialog + its opt-in.
        .route("/api/flow/infer", get(infer_context))
        .route("/api/flow/repos", get(list_repos))
        .route("/api/flow/repos/rescan", post(rescan_repos))
        .route("/api/flow/settings", get(get_settings).put(put_settings))
        .with_state(state)
}

/// Open the engine on `workspace`, start its supervisor, return its router —
/// the one-liner `serve_local_flavor` merges — plus the engine handle (the
/// pairing authority shares its store, th-d98fde).
///
/// # Errors
/// When the flow store cannot be opened.
pub fn install(workspace: std::path::PathBuf, token: String, daemon_url: Option<String>, board: BoardState) -> anyhow::Result<(Router, Engine)> {
    let mut cfg = smooth_flow::EngineConfig {
        daemon_url,
        harness_doctor: harness_doctor_enabled(std::env::var("SMOOTH_FLOW_HARNESS_DOCTOR").ok().as_deref()),
        boot_watch: true,
        // th-145e6b: the New Session picker searches every checkout in $HOME.
        repo_root: dirs_next::home_dir(),
        ..smooth_flow::EngineConfig::new(workspace)
    };
    cfg.pty_host = pty_host(&cfg.host.default_socket());
    let engine = Engine::open(cfg)?;
    tracing::info!(host = %engine.new_session_host(), "flow: new sessions run on this host (SMOOTH_FLOW_HOST)");
    // th-9f6814: say at boot which tmux sessions will run under — or that
    // there is none, which otherwise only surfaces at the first launch.
    match smooth_flow::tmux::tmux_path() {
        Ok(p) => tracing::info!(tmux = %p.display(), "flow: tmux resolved"),
        Err(e) => tracing::warn!(error = %e, "flow: no tmux; every SmoothFlow session will fail to launch"),
    }
    // SMOODEV-4127: keep a shell at a prompt for the next ⌘N.
    if smooth_flow::prewarm::enabled(std::env::var(smooth_flow::prewarm::ENV).ok().as_deref()) {
        engine.enable_prewarm();
    }
    // Index now, so the first New Session dialog has rows to offer.
    engine.rescan_repos(false);
    drop(spawn_supervisor(engine.clone()));
    Ok((flow_router_with(engine.clone(), Some(token), Some(board)), engine))
}

/// The engine-owned PTY host (ADR-011, th-dc9822).
///
/// It runs this binary's own `flow-host` subcommand, one process per session,
/// owned by `owner` (the tmux host's identity, so a row is supervised by the
/// same daemon whichever host it runs on). It adopts the hosts a previous
/// daemon left running when the engine opens.
#[cfg(all(unix, feature = "pty-host"))]
#[must_use]
pub fn pty_host(owner: &str) -> Option<Arc<dyn smooth_flow::SessionHost>> {
    match std::env::current_exe() {
        Ok(exe) => Some(Arc::new(smooth_flow::PtyHost::for_daemon(owner, exe))),
        Err(e) => {
            tracing::warn!(error = %e, "flow: cannot locate this binary; no pty session host");
            None
        }
    }
}

/// This build has no PTY session host (the `pty-host` feature is off, or
/// Windows: th-2b32a6).
#[cfg(not(all(unix, feature = "pty-host")))]
#[must_use]
pub fn pty_host(_owner: &str) -> Option<Arc<dyn smooth_flow::SessionHost>> {
    None
}

/// Whether the daemon runs the harness doctor for the pickers' degraded
/// badges (th-51bf88): on unless `SMOOTH_FLOW_HARNESS_DOCTOR` is `0`/`false`
/// (a test rig that must not run real CLIs' `--version`).
fn harness_doctor_enabled(env: Option<&str>) -> bool {
    !env.map(str::trim).is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false"))
}

/// Spawn the supervision tick for `engine` (rules 2–5 run here).
pub fn spawn_supervisor(engine: Engine) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SUPERVISE_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let e = engine.clone();
            if let Err(err) = tokio::task::spawn_blocking(move || e.supervise_tick()).await {
                tracing::warn!(error = %err, "flow supervisor tick panicked");
            }
        }
    })
}

/// Pure token check over the ways a client can present it.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn presented_token(headers: &HeaderMap, query: &HashMap<String, String>) -> Option<String> {
    if let Some(t) = query.get("token").filter(|t| !t.is_empty()) {
        return Some(t.clone());
    }
    if let Some(v) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(t) = v.strip_prefix("Bearer ").map(str::trim).filter(|t| !t.is_empty()) {
            return Some(t.to_string());
        }
    }
    headers
        .get("x-smooth-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// True when `expected` is unset or matches what the client presented.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn authorized(expected: Option<&str>, headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    expected.is_none_or(|exp| presented_token(headers, query).as_deref() == Some(exp))
}

fn gate(state: &FlowState, headers: &HeaderMap, query: &HashMap<String, String>) -> Result<(), ApiErr> {
    if authorized(state.token.as_deref().map(String::as_str), headers, query) {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, Json(json!({"error":"missing or invalid local token"}))))
    }
}

fn err_response(e: &anyhow::Error) -> ApiErr {
    let msg = e.to_string();
    let status = if msg.contains("no such session") || msg.contains("not a candidate") {
        StatusCode::NOT_FOUND
    } else if msg.starts_with("stale:") || msg.starts_with("blocked:") {
        // th-26f5b9: the diff moved under the client, or the agent can't take a review.
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(json!({"error": msg})))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, ApiErr> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(err_response(&e)),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()})))),
    }
}

// ── HTTP siblings ─────────────────────────────────────────────────────────────

async fn list_sessions(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let sessions = blocking(move || e.list()).await?;
    Ok(Json(json!({ "sessions": sessions })))
}

#[derive(Deserialize)]
struct NewBody {
    #[serde(default)]
    kind: SessionKind,
    #[serde(default)]
    worktree: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    pearl_id: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    argv: Option<Vec<String>>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    tmux_socket: Option<String>,
    /// SMOODEV-4111: start in this session's live working directory.
    #[serde(default)]
    cwd_of: Option<String>,
    /// SMOODEV-4269: run on this host over the system `ssh`.
    #[serde(default)]
    remote: Option<smooth_flow::RemoteTarget>,
    /// SMOODEV-4267: answer only once the session has launched, with a
    /// failure as an error (`th flow new`). By default the reply is the
    /// `starting` row, and a failure lands on it.
    #[serde(default)]
    wait: bool,
}

impl From<NewBody> for NewRequest {
    fn from(b: NewBody) -> Self {
        Self {
            kind: b.kind,
            worktree: b.worktree,
            project: b.project,
            pearl_id: b.pearl_id,
            prompt: b.prompt,
            argv: b.argv,
            title: b.title,
            model: b.model,
            fan_out_id: None,
            tmux_socket: b.tmux_socket,
            cwd_of: b.cwd_of,
            remote: b.remote,
        }
    }
}

async fn new_session(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<NewBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let asked = std::time::Instant::now();
    let wait = body.wait;
    let s = blocking(move || {
        smooth_flow::timing::stage("-", "pool_queue", asked);
        if wait {
            e.new_session(body.into())
        } else {
            e.begin_session(body.into())
        }
    })
    .await?;
    smooth_flow::timing::stage(&s.id, "response", asked);
    Ok(Json(json!({ "session": s })))
}

#[derive(Deserialize)]
struct InputBody {
    data_b64: String,
}

async fn input(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<InputBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(body.data_b64)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({"error": format!("data_b64: {e}")}))))?;
    let e = st.engine.clone();
    blocking(move || e.input(&id, &data)).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct ResizeBody {
    cols: u16,
    rows: u16,
}

async fn resize(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<ResizeBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    blocking(move || e.resize(&id, body.cols, body.rows)).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct ApproveBody {
    request_id: String,
    decision: Decision,
}

async fn approve(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<ApproveBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let s = blocking(move || {
        e.approve(&id, &body.request_id, body.decision)?;
        e.get(&id)
    })
    .await?;
    Ok(Json(json!({ "session": s })))
}

#[derive(Deserialize, Default)]
struct KillBody {
    #[serde(default)]
    resume: bool,
}

async fn kill(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    body: Option<Json<KillBody>>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let resume = body.is_some_and(|b| b.0.resume);
    let e = st.engine.clone();
    let s = blocking(move || e.kill(&id, resume)).await?;
    Ok(Json(json!({ "session": s })))
}

#[derive(Deserialize, Default)]
struct RenameBody {
    #[serde(default)]
    title: Option<String>,
}

/// SMOODEV-4127: twin of `flow.rename` — a blank or missing title goes back
/// to the automatic name.
async fn rename(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    body: Option<Json<RenameBody>>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let title = body.and_then(|b| b.0.title);
    let e = st.engine.clone();
    let s = blocking(move || e.rename(&id, title.as_deref())).await?;
    Ok(Json(json!({ "session": s })))
}

#[derive(Deserialize, Default)]
struct CloseBody {
    #[serde(default)]
    close_pearl: bool,
    #[serde(default)]
    remove_worktree: bool,
    #[serde(default)]
    force: bool,
}

/// th-e126cc: close the pearl / remove the worktree / drop the row.
async fn close(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    body: Option<Json<CloseBody>>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let b = body.map(|b| b.0).unwrap_or_default();
    let e = st.engine.clone();
    let out = blocking(move || e.close(&id, b.close_pearl, b.remove_worktree, b.force)).await?;
    Ok(Json(serde_json::to_value(out).unwrap_or(Value::Null)))
}

#[derive(Deserialize)]
struct SendBody {
    text: String,
}

async fn send_text(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<SendBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    blocking(move || e.send(&id, &body.text)).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct FanoutBody {
    prompt: String,
    pearl_id: String,
    candidates: Vec<CandidateSpec>,
    #[serde(default)]
    project: Option<String>,
}

/// `POST /api/flow/fanout {prompt, pearl_id, candidates, project?}` — the HTTP
/// twin of the `flow.fanout.new` WS frame (th-1efb59). Returns the fan-out
/// and its candidate sessions.
async fn fanout_new(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<FanoutBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let (fan_out, candidates) = blocking(move || e.fanout_new(&body.prompt, &body.pearl_id, &body.candidates, body.project.as_deref())).await?;
    Ok(Json(json!({ "fan_out": fan_out, "candidates": candidates })))
}

#[derive(Deserialize)]
struct PickBody {
    winner_session_id: String,
}

/// `POST /api/flow/fanout/{id}/pick {winner_session_id}` — merge the winner,
/// GC the losers (the `flow.fanout.pick` frame over HTTP).
async fn fanout_pick(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<PickBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let (fan_out, candidates) = blocking(move || e.fanout_pick(&id, &body.winner_session_id)).await?;
    Ok(Json(json!({ "fan_out": fan_out, "candidates": candidates })))
}

async fn snapshot(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let frame = blocking(move || e.snapshot(&id)).await?;
    Ok(Json(serde_json::from_str(&frame.to_wire()).unwrap_or_else(|_| json!({}))))
}

async fn handoff(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    Ok(Json(blocking(move || e.handoff(&id)).await?))
}

// ── SmoothFlow Diff (th-26f5b9) ──────────────────────────────────────────────

fn diff_base(q: &HashMap<String, String>) -> Result<DiffBase, ApiErr> {
    q.get("base")
        .map_or(Ok(DiffBase::Uncommitted), |b| b.parse::<DiffBase>())
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({"error": e.to_string()}))))
}

/// `GET /api/flow/sessions/{id}/diff?base=turn|uncommitted|branch&path=` —
/// the `flow.diff` reply's `diff`.
async fn get_diff(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let base = diff_base(&q)?;
    let path = q.get("path").cloned().filter(|p| !p.is_empty());
    let e = st.engine.clone();
    let d = blocking(move || e.diff(&id, base, path.as_deref())).await?;
    Ok(Json(serde_json::to_value(d).unwrap_or_default()))
}

#[derive(Deserialize)]
struct HunkBody {
    hunk_id: String,
    #[serde(default)]
    base: Option<DiffBase>,
}

async fn hunk_action(st: FlowState, id: String, body: HunkBody, action: HunkAction) -> Result<Json<Value>, ApiErr> {
    let e = st.engine.clone();
    let base = body.base.unwrap_or(DiffBase::Uncommitted);
    let out = blocking(move || e.diff_action(&id, base, &body.hunk_id, action)).await?;
    Ok(Json(serde_json::to_value(out).unwrap_or_default()))
}

/// `POST /api/flow/sessions/{id}/diff/revert {hunk_id, base}` (409 when stale).
async fn diff_revert(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<HunkBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    hunk_action(st, id, body, HunkAction::Revert).await
}

/// `POST /api/flow/sessions/{id}/diff/stage {hunk_id}`.
async fn diff_stage(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<HunkBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    hunk_action(st, id, body, HunkAction::Stage).await
}

/// `POST /api/flow/sessions/{id}/diff/unstage {hunk_id}`.
async fn diff_unstage(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<HunkBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    hunk_action(st, id, body, HunkAction::Unstage).await
}

#[derive(Deserialize)]
struct ReviewBody {
    base: DiffBase,
    comments: Vec<ReviewComment>,
}

/// `POST /api/flow/sessions/{id}/diff/review {base, comments}` → `{message}`
/// (409 when the agent is blocked).
async fn diff_review(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<ReviewBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let message = blocking(move || e.diff_review(&id, body.base, &body.comments)).await?;
    Ok(Json(json!({ "message": message })))
}

/// `GET /api/flow/harnesses` — every manifest (hidden ones included, flagged),
/// in the user's order, with the resolved binary.
async fn list_harnesses(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let harnesses = blocking(move || e.harnesses(true)).await?;
    Ok(Json(json!({ "harnesses": harnesses })))
}

#[derive(Deserialize)]
struct PrefsBody {
    #[serde(default)]
    order: Option<Vec<String>>,
    #[serde(default)]
    hidden: Option<Vec<String>>,
}

/// `PUT /api/flow/harnesses/prefs {order?, hidden?}` — replace either half,
/// broadcast `flow.harnesses`, return the full list.
async fn put_harness_prefs(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<PrefsBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let harnesses = blocking(move || e.set_harness_prefs(body.order, body.hidden)).await?;
    Ok(Json(json!({ "harnesses": harnesses })))
}

/// `GET /api/flow/repos?q=…&limit=…` (th-145e6b) — the New Session
/// directory picker: git checkouts under `$HOME` matching `q`, best first.
/// `{repos: [{path, name, branch?, main?, touched}], scanning, indexed}`.
async fn list_repos(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let query = q.get("q").cloned().unwrap_or_default();
    let limit = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(20).clamp(1, 200);
    let e = st.engine.clone();
    let list = blocking(move || e.repos(&query, limit)).await?;
    Ok(Json(json!(list)))
}

/// `POST /api/flow/repos/rescan` — re-walk `$HOME` now (a repo cloned a
/// minute ago). Returns at once; the scan runs in the background.
async fn rescan_repos(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    st.engine.rescan_repos(true);
    Ok(Json(json!({ "scanning": true })))
}

/// `GET /api/flow/infer?cwd=…` (th-c103c1) — the session context of `cwd`.
///
/// Worktree, project, branch, pearl, Jira key, title. No `cwd` means the
/// daemon's own workspace. Nothing is created.
async fn infer_context(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let cwd = q.get("cwd").map(std::path::PathBuf::from);
    let e = st.engine.clone();
    let inferred = blocking(move || Ok(e.infer_context(cwd.as_deref()))).await?;
    Ok(Json(serde_json::to_value(inferred).unwrap_or_else(|_| json!({}))))
}

/// `GET /api/flow/settings` — the engine settings a client can see.
async fn get_settings(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let adopt = blocking(move || Ok(e.adopt_enabled())).await?;
    Ok(Json(json!({ "adopt_plain_sessions": adopt })))
}

#[derive(Deserialize)]
struct SettingsBody {
    #[serde(default)]
    adopt_plain_sessions: Option<bool>,
}

/// `PUT /api/flow/settings {adopt_plain_sessions?}` — flip the adoption
/// opt-in; returns the settings as they now stand.
async fn put_settings(
    State(st): State<FlowState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<SettingsBody>,
) -> Result<Json<Value>, ApiErr> {
    gate(&st, &headers, &q)?;
    let e = st.engine.clone();
    let adopt = blocking(move || {
        if let Some(on) = body.adopt_plain_sessions {
            e.set_adopt(on)?;
        }
        Ok(e.adopt_enabled())
    })
    .await?;
    Ok(Json(json!({ "adopt_plain_sessions": adopt })))
}

/// `POST /api/flow/hooks` — always 200 with a JSON body, so a hook script can
/// pass it straight through to the harness. A refused caller gets `{}`, the
/// same "no opinion" as an unknown session, so a probe learns nothing.
async fn hooks(State(st): State<FlowState>, headers: HeaderMap, Json(ev): Json<HookEvent>) -> Json<Value> {
    let caller = HookCaller::from_headers(|name| headers.get(name).and_then(|v| v.to_str().ok()));
    let e = st.engine.clone();
    let reply = match tokio::task::spawn_blocking(move || e.hook(ev, &caller)).await {
        Ok(Ok(r)) => r,
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "flow hook failed");
            return Json(json!({}));
        }
        Err(err) => {
            tracing::warn!(error = %err, "flow hook panicked");
            return Json(json!({}));
        }
    };
    match reply {
        HookReply::Immediate(v) => Json(v),
        HookReply::Pending { request_id, rx, payload } => {
            let decision = tokio::time::timeout(HOOK_LONG_POLL, rx).await.ok().and_then(Result::ok);
            Json(st.engine.finish_pending(&request_id, decision, &payload))
        }
    }
}

// ── WebSocket ─────────────────────────────────────────────────────────────────

async fn ws_upgrade(State(st): State<FlowState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, ws: WebSocketUpgrade) -> Response {
    if let Err(r) = gate(&st, &headers, &q) {
        return r.into_response();
    }
    ws.on_upgrade(move |socket| ws_session(socket, st.engine, st.board))
}

/// Per-client loop: `flow.hello`, then fan broadcast frames out (output
/// only for attached ids) while handling client frames.
async fn ws_session(mut socket: WebSocket, engine: Engine, board: Option<BoardState>) {
    // The board is read by running `th`, which takes a while: its answers come
    // back here, so that output and typing don't wait for them.
    let (answers, mut answered) = tokio::sync::mpsc::unbounded_channel::<ServerFrame>();
    let (shown, mut agents_said) = tokio::sync::mpsc::channel::<ServerFrame>(64);
    let mut agents = crate::board_route::AgentTerminals::new(board.clone(), shown);
    let mut rx = engine.subscribe();
    let mut attached = Attachments::default();
    let hello = match engine.hello() {
        Ok(h) => h,
        Err(e) => ServerFrame::error(None, "internal", e.to_string()),
    };
    if socket.send(Message::Text(hello.to_wire().into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(frame) => {
                    let Some(frame) = attached.outgoing(frame) else { continue };
                    if socket.send(Message::Text(frame.to_wire().into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    // Rule 2 (SmoothFlow.md § Replay): resync every session
                    // that has a snapshot instead of leaving a silent gap. A
                    // tmux session has none; its gap stays (as before).
                    tracing::debug!(dropped = n, "flow ws client lagged; resyncing attached sessions");
                    let mut gone = false;
                    for (id, budget) in attached.budgets() {
                        let frame = run(&engine, move |e| e.replay(&id, budget, ReplayReason::Lag)).await;
                        let Some(frame) = frame.ok().flatten().and_then(|f| attached.outgoing(f)) else { continue };
                        if socket.send(Message::Text(frame.to_wire().into())).await.is_err() {
                            gone = true;
                            break;
                        }
                    }
                    if gone {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            Some(frame) = answered.recv() => {
                if socket.send(Message::Text(frame.to_wire().into())).await.is_err() {
                    break;
                }
            }
            Some(frame) = agents_said.recv() => {
                if socket.send(Message::Text(frame.to_wire().into())).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                if let (Some(board), Some((r#ref, ask, with))) = (&board, board_question(&text)) {
                    let (board, answers) = (board.clone(), answers.clone());
                    // Finishes also when the phone is gone: a message half sent is worse.
                    tokio::spawn(async move {
                        let (status, data) = crate::board_route::answer(board, &ask, with).await;
                        let _ = answers.send(ServerFrame::Board { r#ref, status: status.as_u16(), data });
                    });
                    continue;
                }
                let replies = match agents.take(&text).await {
                    Some(Ok(())) => continue,
                    Some(Err(e)) => vec![ServerFrame::error(client_seq(&text), "failed", format!("{e:#}"))],
                    None => handle_client_text(&engine, &text, &mut attached).await,
                };
                for r in replies {
                    if socket.send(Message::Text(r.to_wire().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    for id in attached.ids() {
        engine.detach(&id);
    }
}

/// One WS client's attachments (th-dc9822): how each session was attached,
/// and the `seq` of the last replay it got, below which output is stale.
#[derive(Debug, Default)]
struct Attachments(HashMap<String, Attached>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Attached {
    /// The client handles `flow.replay` (`flow.attach{replay:true}`).
    replay: bool,
    /// Its `replay_max_bytes`.
    budget: Option<usize>,
    /// How big its window is.
    window: Option<(u16, u16)>,
    /// The latest replay's `seq`: output at or below it is already in it.
    baseline: Option<u64>,
}

impl Attachments {
    fn insert(&mut self, id: String, replay: bool, budget: Option<usize>) {
        self.0.insert(
            id,
            Attached {
                replay,
                budget,
                window: None,
                baseline: None,
            },
        );
    }

    fn remove(&mut self, id: &str) -> bool {
        self.0.remove(id).is_some()
    }

    fn sized(&mut self, id: &str, cols: u16, rows: u16) {
        if let Some(a) = self.0.get_mut(id) {
            a.window = Some((cols, rows));
        }
    }

    fn ids(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    fn budgets(&self) -> Vec<(String, Option<usize>)> {
        self.0.iter().map(|(id, a)| (id.clone(), a.budget)).collect()
    }

    /// What this client is sent for `frame`, if anything.
    ///
    /// - Output and replays go only to clients attached to their session.
    /// - Output a replay already covers (`seq` ≤ its `seq`) is dropped:
    ///   the engine subscribes before it snapshots, so some arrives after.
    /// - A client that didn't ask for replays gets an attach or lag replay
    ///   as one legacy `flow.output` (engine rule 5), and no resize or host
    ///   replay: its terminal follows the program's own redraw, as before.
    fn outgoing(&mut self, frame: ServerFrame) -> Option<ServerFrame> {
        let Some(id) = frame.output_session() else { return Some(frame) };
        let a = self.0.get_mut(id)?;
        match frame {
            ServerFrame::Output { seq, .. } if a.baseline.is_some_and(|b| seq <= b) => None,
            ServerFrame::Replay { seq, reason, .. } => {
                if a.replay {
                    a.baseline = Some(seq);
                    Some(frame)
                } else if matches!(reason, ReplayReason::Attach | ReplayReason::Lag) {
                    a.baseline = Some(seq);
                    Some(frame.into_legacy_output())
                } else {
                    None
                }
            }
            other => Some(other),
        }
    }
}

/// Handle one client frame; returns the direct replies (errors, screens,
/// the created session). Broadcast side effects go through the engine.
/// `flow.board`, taken apart. Anything else is `None`, and cheaply: this sees
/// every key someone types.
fn board_question(text: &str) -> Option<(Option<Value>, String, Value)> {
    if !text.contains("flow.board") {
        return None;
    }
    match parse_client_frame(text) {
        Ok(Some(ClientFrame::Board { ask, with })) => Some((client_seq(text), ask, with)),
        _ => None,
    }
}

async fn handle_client_text(engine: &Engine, text: &str, attached: &mut Attachments) -> Vec<ServerFrame> {
    let r#ref = client_seq(text);
    let frame = match parse_client_frame(text) {
        Ok(Some(f)) => f,
        Ok(None) => return vec![],
        Err(e) => return vec![ServerFrame::error(r#ref, "bad_request", e.to_string())],
    };
    match dispatch(engine, frame, attached).await {
        Ok(v) => v,
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("no such session") {
                "not_found"
            } else if msg.starts_with("stale:") {
                "stale"
            } else if msg.starts_with("blocked:") {
                "blocked"
            } else {
                "failed"
            };
            vec![ServerFrame::error(r#ref, code, e.to_string())]
        }
    }
}

async fn run<T: Send + 'static>(engine: &Engine, f: impl FnOnce(Engine) -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
    let e = engine.clone();
    tokio::task::spawn_blocking(move || f(e))
        .await
        .map_err(|e| anyhow::anyhow!("flow task panicked: {e}"))?
}

#[allow(clippy::too_many_lines, reason = "one arm per client frame type; splitting it scatters the protocol")]
async fn dispatch(engine: &Engine, frame: ClientFrame, attached: &mut Attachments) -> anyhow::Result<Vec<ServerFrame>> {
    match frame {
        ClientFrame::Attach {
            id,
            cols,
            rows,
            replay,
            replay_max_bytes,
        } => {
            // Rule 1: subscribed (the broadcast is this client's already)
            // before the snapshot is taken.
            let was = attached.0.get(&id).copied();
            attached.insert(id.clone(), replay, replay_max_bytes);
            let sid = id.clone();
            if let Err(e) = run(engine, move |e| e.attach(&sid, cols, rows)).await {
                match was {
                    Some(a) => {
                        attached.0.insert(id, a);
                    }
                    None => {
                        attached.remove(&id);
                    }
                }
                return Err(e);
            }
            attached.sized(&id, cols, rows);
            let mut out = Vec::new();
            // th-dc9822: a session with a snapshot (the pty host) opens with
            // it — `flow.replay`, or one legacy `flow.output`.
            let sid = id.clone();
            match run(engine, move |e| e.replay(&sid, replay_max_bytes, ReplayReason::Attach)).await {
                Ok(Some(frame)) => out.extend(attached.outgoing(frame)),
                Ok(None) => {}
                Err(e) => tracing::debug!(session = %id, error = %e, "flow: attach replay failed"),
            }
            // th-d33afa: replay the buffered event stream so a phone's Chat
            // tab isn't empty for what happened before it looked.
            let sid = id.clone();
            let events = run(engine, move |e| e.events(&sid)).await?;
            out.extend(events.into_iter().map(|event| ServerFrame::Event { id: id.clone(), event }));
            Ok(out)
        }
        ClientFrame::Detach { id } => {
            if attached.remove(&id) {
                engine.detach(&id);
            }
            Ok(vec![])
        }
        ClientFrame::Input { id, data_b64 } => {
            let data = base64::engine::general_purpose::STANDARD.decode(data_b64)?;
            let window = attached.0.get(&id).and_then(|a| a.window);
            run(engine, move |e| e.input_from(&id, &data, window)).await?;
            Ok(vec![])
        }
        ClientFrame::Resize { id, cols, rows } => {
            attached.sized(&id, cols, rows);
            run(engine, move |e| e.resize(&id, cols, rows)).await?;
            Ok(vec![])
        }
        // Answered before this when there is a board.
        ClientFrame::Board { .. } => anyhow::bail!("this server has no board"),
        ClientFrame::Snapshot { id } => Ok(vec![run(engine, move |e| e.snapshot(&id)).await?]),
        ClientFrame::New {
            kind,
            worktree,
            project,
            pearl_id,
            prompt,
            argv,
            title,
            tmux_socket,
            cwd_of,
            remote,
        } => {
            let req = NewRequest {
                kind,
                worktree,
                project,
                pearl_id,
                prompt,
                argv,
                title,
                model: None,
                fan_out_id: None,
                tmux_socket,
                cwd_of,
                remote,
            };
            let s = run(engine, move |e| e.begin_session(req)).await?;
            Ok(vec![ServerFrame::Session { session: s }])
        }
        ClientFrame::Send { id, text } => {
            run(engine, move |e| e.send(&id, &text)).await?;
            Ok(vec![])
        }
        ClientFrame::Approve { id, request_id, decision } => {
            run(engine, move |e| e.approve(&id, &request_id, decision)).await?;
            Ok(vec![])
        }
        ClientFrame::Kill { id, resume } => {
            attached.remove(&id);
            let s = run(engine, move |e| e.kill(&id, resume)).await?;
            Ok(vec![ServerFrame::Session { session: s }])
        }
        ClientFrame::FanoutNew {
            prompt,
            pearl_id,
            candidates,
            project,
        } => {
            let cands: Vec<CandidateSpec> = candidates;
            let (fo, sessions) = run(engine, move |e| e.fanout_new(&prompt, &pearl_id, &cands, project.as_deref())).await?;
            Ok(vec![ServerFrame::Fanout {
                fan_out: fo,
                candidates: sessions,
            }])
        }
        ClientFrame::FanoutPick { fan_out_id, winner_session_id } => {
            let (fo, sessions) = run(engine, move |e| e.fanout_pick(&fan_out_id, &winner_session_id)).await?;
            Ok(vec![ServerFrame::Fanout {
                fan_out: fo,
                candidates: sessions,
            }])
        }
        ClientFrame::MarkRead { id } => {
            run(engine, move |e| e.mark_read(&id)).await?;
            Ok(vec![])
        }
        // SMOODEV-4127: the engine broadcasts the renamed row itself.
        ClientFrame::Rename { id, title } => {
            run(engine, move |e| e.rename(&id, title.as_deref())).await?;
            Ok(vec![])
        }
        ClientFrame::Prewarm { worktree, cwd_of } => {
            run(engine, move |e| e.prewarm(worktree.as_deref(), cwd_of.as_deref())).await?;
            Ok(vec![])
        }
        // th-e126cc: the engine broadcasts `flow.session.removed` itself.
        ClientFrame::Close {
            id,
            close_pearl,
            remove_worktree,
            force,
        } => {
            attached.remove(&id);
            run(engine, move |e| e.close(&id, close_pearl, remove_worktree, force)).await?;
            Ok(vec![])
        }
        // th-d33afa: the phone's bridge nudge — say hello again.
        ClientFrame::Hello {} => Ok(vec![run(engine, |e| e.hello()).await?]),
        // th-d33afa: the pearl-rail packet over WS (the relay brokers WS only).
        ClientFrame::Handoff { id } => {
            let sid = id.clone();
            let v = run(engine, move |e| e.handoff(&sid)).await?;
            Ok(vec![handoff_frame(id, &v)])
        }
        // th-26f5b9: SmoothFlow Diff. Direct replies only — a diff is big and
        // per-viewer; `flow.diff.changed` is the broadcast that says "refetch".
        ClientFrame::Diff { id, base, path } => {
            let (sid, p) = (id.clone(), path.clone());
            let diff = run(engine, move |e| e.diff(&sid, base, p.as_deref())).await?;
            Ok(vec![ServerFrame::Diff { id, base, path, diff }])
        }
        ClientFrame::DiffRevert { id, base, hunk_id } => diff_action_frame(engine, id, base, hunk_id, HunkAction::Revert).await,
        ClientFrame::DiffStage { id, hunk_id, base } => diff_action_frame(engine, id, base, hunk_id, HunkAction::Stage).await,
        ClientFrame::DiffUnstage { id, hunk_id, base } => diff_action_frame(engine, id, base, hunk_id, HunkAction::Unstage).await,
        ClientFrame::DiffReview { id, base, comments } => {
            let sid = id.clone();
            let message = run(engine, move |e| e.diff_review(&sid, base, &comments)).await?;
            Ok(vec![ServerFrame::DiffResult {
                id,
                action: "review".into(),
                hunk_id: None,
                file: None,
                message: Some(message),
            }])
        }
    }
}
async fn diff_action_frame(engine: &Engine, id: String, base: DiffBase, hunk_id: String, action: HunkAction) -> anyhow::Result<Vec<ServerFrame>> {
    let sid = id.clone();
    let out = run(engine, move |e| e.diff_action(&sid, base, &hunk_id, action)).await?;
    Ok(vec![ServerFrame::DiffResult {
        id,
        action: out.action,
        hunk_id: Some(out.hunk_id),
        file: Some(out.file),
        message: None,
    }])
}

/// The HTTP handoff body as the `flow.handoff` frame (nulls kept, so a phone
/// can tell "no pearl" from "field missing").
fn handoff_frame(id: String, v: &Value) -> ServerFrame {
    let take = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    ServerFrame::Handoff {
        id,
        pearl: take("pearl"),
        handoff: take("handoff"),
        checkpoints: take("checkpoints"),
        blocks: take("blocks"),
        pr: take("pr"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use futures_util::{SinkExt, StreamExt};
    use smooth_flow::EngineConfig;
    use tower::ServiceExt as _;

    /// A claude row (no process) with harness id `agent`, issued a hook token
    /// the way a launch is — written straight to the shared flow.db. Returns
    /// (flow session id, token).
    fn tokened_row(tmp: &std::path::Path, agent: &str, adopted: bool) -> (String, String) {
        use smooth_flow::store::NewSession;
        let st = smooth_flow::FlowStore::open(&tmp.join("flow.db")).unwrap();
        let id = st
            .create(NewSession {
                kind: Some(SessionKind::Claude),
                agent_session_id: Some(agent.into()),
                project: tmp.to_string_lossy().into(),
                worktree: tmp.to_string_lossy().into(),
                adopted,
                ..Default::default()
            })
            .unwrap()
            .id;
        let token = smooth_flow::hook_auth::mint();
        if !adopted {
            st.set_hook_token_hash(&id, Some(&smooth_flow::hook_auth::hash(&token))).unwrap();
        }
        (id, token)
    }

    fn engine(tmp: &std::path::Path) -> Engine {
        Engine::open(EngineConfig {
            db_path: tmp.join("flow.db"),
            default_project: tmp.to_path_buf(),
            version: "t".into(),
            machine_label: "m".into(),
            home: tmp.join("home"),
            daemon_url: Some("http://127.0.0.1:1".into()),
            harness_doctor: false,
            boot_watch: false,
            repo_root: None,
            host: smooth_flow::host::default_host(),
            pty_host: None,
            new_host: smooth_flow::HostKind::Tmux,
            status_windows: smooth_flow::status::StatusWindows::default(),
        })
        .unwrap()
    }

    /// th-0f6126: the harness list + prefs over HTTP, and the hello carries
    /// the visible list.
    /// th-1efb59: fan-out over HTTP is gated like every route and reaches the
    /// engine (which refuses an empty race with a readable error).
    #[tokio::test]
    async fn fanout_routes_are_gated_and_reach_the_engine() {
        use axum::body::Body;
        use axum::http::Request;
        let tmp = tempfile::tempdir().unwrap();
        let app = flow_router(engine(tmp.path()), Some("tok".into()));
        let post = |path: &str, token: Option<&str>, body: Value| {
            let mut b = Request::builder().method("POST").uri(path).header("content-type", "application/json");
            if let Some(t) = token {
                b = b.header("x-smooth-token", t);
            }
            b.body(Body::from(body.to_string())).unwrap()
        };
        let race = json!({ "prompt": "p", "pearl_id": "th-1", "candidates": [] });
        let resp = app.clone().oneshot(post("/api/flow/fanout", None, race.clone())).await.unwrap();
        assert_eq!(resp.status(), 401, "no token, no fan-out");
        let resp = app.clone().oneshot(post("/api/flow/fanout", Some("tok"), race)).await.unwrap();
        assert!(resp.status().is_client_error() || resp.status().is_server_error(), "{}", resp.status());
        assert!(body_json(resp).await.to_string().contains("at least one candidate"));
        let resp = app
            .clone()
            .oneshot(post("/api/flow/fanout/fo-nope/pick", Some("tok"), json!({ "winner_session_id": "fs-x" })))
            .await
            .unwrap();
        assert!(!resp.status().is_success());
        assert!(body_json(resp).await.to_string().contains("no such fan-out"));
    }

    #[tokio::test]
    async fn harness_routes_list_and_prefs() {
        use axum::body::Body;
        use axum::http::Request;
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine(tmp.path());
        let app = flow_router(engine.clone(), Some("tok".into()));
        let get = |path: &str| Request::builder().uri(path).header("x-smooth-token", "tok").body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(get("/api/flow/harnesses")).await.unwrap();
        assert_eq!(resp.status(), 200);
        let v = body_json(resp).await;
        let names: Vec<&str> = v["harnesses"].as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap()).collect();
        let builtin: Vec<&str> = smooth_flow::harness::BUILTIN.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, builtin);
        assert_eq!(v["harnesses"][3]["state_source"], "native");
        // `th-code` first, then the rest in registry order, minus `hidden`.
        let reordered = |hidden: &[&str]| {
            std::iter::once("th-code")
                .chain(builtin.iter().copied().filter(|n| *n != "th-code" && !hidden.contains(n)))
                .collect::<Vec<_>>()
        };
        // Gated like the rest.
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/flow/harnesses").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 401);
        // PUT reorders + hides; the reply is the full list.
        let req = Request::builder()
            .method("PUT")
            .uri("/api/flow/harnesses/prefs")
            .header("x-smooth-token", "tok")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"order":["th-code"],"hidden":["codex"]}"#))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let v = body_json(resp).await;
        let names: Vec<&str> = v["harnesses"].as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap()).collect();
        assert_eq!(names, reordered(&[]));
        assert_eq!(v["harnesses"][3]["name"], "codex");
        assert_eq!(v["harnesses"][3]["hidden"], true);
        // An unknown name is a 4xx with the reason, not a 500.
        let req = Request::builder()
            .method("PUT")
            .uri("/api/flow/harnesses/prefs")
            .header("x-smooth-token", "tok")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"hidden":["cursor"]}"#))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_ne!(resp.status(), 200);
        // The hello lists visible ones only, in order.
        let hello = engine.hello().unwrap().to_wire();
        let v: Value = serde_json::from_str(&hello).unwrap();
        let names: Vec<&str> = v["harnesses"].as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap()).collect();
        assert_eq!(names, reordered(&["codex"]));
    }

    /// The next text frame as JSON (5 s cap).
    async fn next<S>(source: &mut S) -> Value
    where
        S: StreamExt<Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    {
        let text = tokio::time::timeout(Duration::from_secs(5), source.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    }
    async fn body_json(resp: Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }

    fn output(id: &str, seq: u64) -> ServerFrame {
        ServerFrame::Output {
            id: id.into(),
            seq,
            data_b64: String::new(),
        }
    }

    fn replay(id: &str, seq: u64, reason: ReplayReason) -> ServerFrame {
        ServerFrame::Replay {
            id: id.into(),
            cols: 80,
            rows: 24,
            seq,
            data_b64: base64::engine::general_purpose::STANDARD.encode(b"snap"),
            reason,
            part: None,
            parts: None,
        }
    }

    /// th-dc9822: a replay-capable attach gets replays and drops output the
    /// replay covers; a legacy attach gets attach/lag replays as one prefixed
    /// output and no resize/host replays; unattached sessions get nothing.
    #[test]
    fn attachments_route_replays_by_what_the_client_asked_for() {
        let mut a = Attachments::default();
        a.insert("new".into(), true, Some(256 * 1024));
        a.insert("old".into(), false, None);
        assert!(a.outgoing(output("nobody", 1)).is_none(), "not attached");
        assert!(matches!(
            a.outgoing(ServerFrame::SessionRemoved { id: "x".into() }),
            Some(ServerFrame::SessionRemoved { .. })
        ));
        // Before any replay every output passes.
        assert!(a.outgoing(output("new", 3)).is_some());

        // replay:true — forwarded as is, and it becomes the baseline.
        assert!(matches!(
            a.outgoing(replay("new", 10, ReplayReason::Attach)),
            Some(ServerFrame::Replay { seq: 10, .. })
        ));
        assert!(a.outgoing(output("new", 9)).is_none(), "covered by the replay");
        assert!(a.outgoing(output("new", 10)).is_none(), "covered by the replay");
        assert!(a.outgoing(output("new", 11)).is_some());
        // The latest replay is the baseline even when lower (a new host).
        assert!(a.outgoing(replay("new", 2, ReplayReason::Host)).is_some());
        assert!(a.outgoing(output("new", 3)).is_some());
        assert!(a.outgoing(replay("new", 20, ReplayReason::Resize)).is_some());

        // Legacy — the attach replay is one output with the reset prefix.
        match a.outgoing(replay("old", 7, ReplayReason::Attach)) {
            Some(ServerFrame::Output { seq: 7, data_b64, .. }) => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data_b64).unwrap();
                assert_eq!(bytes, b"\x1bc\x1b[3Jsnap");
            }
            other => panic!("{other:?}"),
        }
        assert!(a.outgoing(output("old", 7)).is_none(), "covered by the snapshot it already drew");
        assert!(a.outgoing(output("old", 8)).is_some());
        assert!(
            a.outgoing(replay("old", 9, ReplayReason::Resize)).is_none(),
            "an old client never sees a resize replay"
        );
        assert!(a.outgoing(replay("old", 9, ReplayReason::Host)).is_none());
        assert!(matches!(
            a.outgoing(replay("old", 12, ReplayReason::Lag)),
            Some(ServerFrame::Output { seq: 12, .. })
        ));

        assert!(a.remove("old"));
        assert!(!a.remove("old"));
        assert!(a.outgoing(output("old", 99)).is_none());
        assert_eq!(a.budgets(), vec![("new".to_string(), Some(256 * 1024))]);
        assert_eq!(a.ids(), vec!["new".to_string()]);
    }

    #[test]
    fn the_harness_doctor_is_on_unless_turned_off() {
        assert!(harness_doctor_enabled(None));
        assert!(harness_doctor_enabled(Some("1")));
        assert!(harness_doctor_enabled(Some("")));
        assert!(!harness_doctor_enabled(Some("0")));
        assert!(!harness_doctor_enabled(Some(" false ")));
        assert!(!harness_doctor_enabled(Some("FALSE")));
    }

    #[test]
    fn token_presentation_forms() {
        let mut h = HeaderMap::new();
        let mut q = HashMap::new();
        assert!(presented_token(&h, &q).is_none());
        assert!(authorized(None, &h, &q), "no expected token ⇒ open");
        assert!(!authorized(Some("secret"), &h, &q));
        q.insert("token".into(), "secret".into());
        assert!(authorized(Some("secret"), &h, &q));
        q.clear();
        h.insert("authorization", "Bearer secret".parse().unwrap());
        assert!(authorized(Some("secret"), &h, &q));
        h.clear();
        h.insert("x-smooth-token", " secret ".parse().unwrap());
        assert!(authorized(Some("secret"), &h, &q));
        h.clear();
        h.insert("authorization", "Bearer wrong".parse().unwrap());
        assert!(!authorized(Some("secret"), &h, &q));
    }

    #[tokio::test]
    async fn http_routes_are_gated_and_hooks_answer_without_the_daemon_token() {
        let tmp = tempfile::tempdir().unwrap();
        let router = flow_router(engine(tmp.path()), Some("tok".into()));
        let resp = router
            .clone()
            .oneshot(Request::builder().uri("/api/flow/sessions").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        let resp = router
            .clone()
            .oneshot(Request::builder().uri("/api/flow/sessions?token=tok").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(body_json(resp).await["sessions"], json!([]));
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/flow/hooks")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"event":"Stop","session_id":"nobody"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "a hook is never refused with an error status");
        assert_eq!(body_json(resp).await, json!({}));
        // Unknown session on a gated route is 404 with an error object.
        let resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/flow/sessions/fs-nope/kill")
                    .header("x-smooth-token", "tok")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert!(body_json(resp).await["error"].is_string());
    }

    type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
    async fn next_frame(ws: &mut Ws) -> Value {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next()).await.unwrap().unwrap().unwrap();
        serde_json::from_str(&m.into_text().unwrap()).unwrap()
    }

    async fn connect_flow(app: Router) -> Ws {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut ws = tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws?token=tok")).await.unwrap().0;
        assert_eq!(next_frame(&mut ws).await["type"], "flow.hello");
        ws
    }

    #[tokio::test]
    async fn a_phone_asks_the_board_over_the_socket() {
        let say = |t: &str| tokio_tungstenite::tungstenite::Message::Text(t.into());
        let tmp = tempfile::tempdir().unwrap();

        // `th board` takes its time; what is asked after it doesn't wait.
        let argv = ["sh", "-c", r#"sleep 1; echo '{"repos":[]}'"#].map(std::ffi::OsString::from).to_vec();
        let board = BoardState::with_argv(Some(argv), Some("tok".into()));
        let mut ws = connect_flow(flow_router_with(engine(tmp.path()), Some("tok".into()), Some(board))).await;
        ws.send(say(r#"{"channel":"flow","type":"flow.board","seq":4}"#)).await.unwrap();
        ws.send(say(r#"{"channel":"flow","type":"flow.snapshot","id":"fs-nope","seq":5}"#))
            .await
            .unwrap();
        assert_eq!(next_frame(&mut ws).await["ref"], 5);
        let v = next_frame(&mut ws).await;
        assert_eq!(v, json!({"channel":"flow","type":"flow.board","ref":4,"status":200,"data":{"repos":[]}}));

        let tmp = tempfile::tempdir().unwrap();
        let mut ws = connect_flow(flow_router(engine(tmp.path()), Some("tok".into()))).await;
        ws.send(say(r#"{"channel":"flow","type":"flow.board","seq":6}"#)).await.unwrap();
        let v = next_frame(&mut ws).await;
        assert_eq!((&v["type"], &v["ref"]), (&json!("flow.error"), &json!(6)));
    }

    /// An agent's terminal goes by the frames of a session's. The stand-in for
    /// `th` says its size with `stty`, which a Windows console has no use for.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_phone_opens_an_agents_terminal() {
        let say = |t: &str| tokio_tungstenite::tungstenite::Message::Text(t.into());
        let tmp = tempfile::tempdir().unwrap();
        let argv = ["sh", "-c", r#"echo "$*"; stty size; read -r x; stty size; echo "heard $x"; read -r x"#, "th"];
        let board = BoardState::with_argv(Some(argv.map(std::ffi::OsString::from).to_vec()), Some("tok".into()));
        let mut ws = connect_flow(flow_router_with(engine(tmp.path()), Some("tok".into()), Some(board))).await;
        async fn until(ws: &mut Ws, what: &str) -> String {
            use base64::Engine as _;
            let mut seen = String::new();
            while !seen.contains(what) {
                let v = next_frame(ws).await;
                assert_eq!((&v["type"], &v["id"]), (&json!("flow.output"), &json!("agent:bob")), "{v}");
                let bytes = base64::engine::general_purpose::STANDARD.decode(v["data_b64"].as_str().unwrap()).unwrap();
                seen.push_str(&String::from_utf8_lossy(&bytes));
            }
            seen
        }
        for _ in 0..2 {
            ws.send(say(r#"{"channel":"flow","type":"flow.attach","id":"agent:bob","cols":50,"rows":20}"#))
                .await
                .unwrap();
            // The whole line: its end can come in a frame of its own, which
            // the next attach would then read first.
            let seen = until(&mut ws, "20 50\r\n").await;
            assert!(seen.starts_with("\x1bc") && seen.contains("terminal -- bob"), "{seen:?}");
        }
        ws.send(say(r#"{"channel":"flow","type":"flow.resize","id":"agent:bob","cols":60,"rows":21}"#))
            .await
            .unwrap();
        ws.send(say(r#"{"channel":"flow","type":"flow.input","id":"agent:bob","data_b64":"aGkK"}"#))
            .await
            .unwrap();
        assert!(until(&mut ws, "heard hi").await.contains("21 60"));
        ws.send(say(r#"{"channel":"flow","type":"flow.detach","id":"agent:bob"}"#)).await.unwrap();
        ws.send(say(r#"{"channel":"flow","type":"flow.input","id":"agent:bob","data_b64":"aGkK","seq":9}"#))
            .await
            .unwrap();
        let v = next_frame(&mut ws).await;
        assert_eq!((&v["type"], &v["ref"]), (&json!("flow.error"), &json!(9)));
    }

    #[tokio::test]
    async fn ws_says_hello_then_errors_are_objects_and_unknown_types_are_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        let app = flow_router(engine(tmp.path()), Some("tok".into()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        // Wrong token ⇒ handshake rejected.
        assert!(tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws?token=nope")).await.is_err());

        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws?token=tok")).await.unwrap();
        let (mut sink, mut source) = ws.split();
        let hello = source.next().await.unwrap().unwrap().into_text().unwrap();
        let v: Value = serde_json::from_str(&hello).unwrap();
        assert_eq!(v["type"], "flow.hello");
        assert_eq!(v["channel"], "flow");
        assert_eq!(v["daemon"]["version"], "t");
        assert_eq!(v["sessions"], json!([]));

        // Unknown type: silently ignored (no reply). Then a bad known frame:
        // an error OBJECT with the client's seq echoed in `ref`.
        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            r#"{"channel":"flow","type":"flow.future"}"#.into(),
        ))
        .await
        .unwrap();
        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            r#"{"channel":"flow","type":"flow.snapshot","id":"fs-nope","seq":9}"#.into(),
        ))
        .await
        .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(5), source.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let v: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["type"], "flow.error", "{reply}");
        assert_eq!(v["ref"], 9);
        assert_eq!(v["code"], "not_found");
        assert!(v["message"].is_string());

        // A malformed known frame is also an error object.
        sink.send(tokio_tungstenite::tungstenite::Message::Text(r#"{"type":"flow.attach","id":"x"}"#.into()))
            .await
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(5), source.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let v: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["code"], "bad_request");
    }

    /// th-d33afa: a client `flow.hello` gets the hello again, `flow.handoff`
    /// answers over WS with the HTTP route's shape, and hook events reach
    /// every flow client as `flow.event`.
    #[tokio::test]
    async fn hello_nudge_handoff_and_events_over_ws() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine(tmp.path());
        let (sid, token) = tokened_row(tmp.path(), "uuid-ev", false);
        let app = flow_router(engine.clone(), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws")).await.unwrap();
        let (mut sink, mut source) = ws.split();
        assert_eq!(next(&mut source).await["type"], "flow.hello");

        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            r#"{"channel":"flow","type":"flow.hello"}"#.into(),
        ))
        .await
        .unwrap();
        let v = next(&mut source).await;
        assert_eq!(v["type"], "flow.hello", "{v}");
        assert_eq!(v["sessions"][0]["id"], sid);

        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"channel":"flow","type":"flow.handoff","id":sid}).to_string().into(),
        ))
        .await
        .unwrap();
        let v = next(&mut source).await;
        assert_eq!(v["type"], "flow.handoff", "{v}");
        assert_eq!(v["id"], sid);
        assert_eq!(v["handoff"]["agent_session_id"], "uuid-ev");
        assert!(v["checkpoints"].is_array() && v["blocks"].is_array());
        assert!(v.get("pearl").is_some() && v.get("pr").is_some(), "nulls are present, not omitted: {v}");

        reqwest::Client::new()
            .post(format!("http://{addr}/api/flow/hooks"))
            .header("x-smooth-flow-hook-token", &token)
            .json(&json!({"harness":"claude-code","event":"UserPromptSubmit","session_id":"uuid-ev","payload":{"prompt":"go"}}))
            .send()
            .await
            .unwrap();
        // user line, then the working state line — both flow.event, both for sid.
        let mut kinds = Vec::new();
        for _ in 0..6 {
            let v = next(&mut source).await;
            if v["type"] == "flow.event" {
                assert_eq!(v["id"], sid);
                assert!(v["event_id"].is_string() && v["at"].is_string());
                kinds.push((v["kind"].as_str().unwrap().to_string(), v["text"].as_str().unwrap().to_string()));
                if kinds.len() == 2 {
                    break;
                }
            }
        }
        assert_eq!(
            kinds,
            vec![("user".to_string(), "go".to_string()), ("system".to_string(), "working".to_string())]
        );
    }

    /// SMOODEV-4267: `POST /api/flow/sessions` answers with the `starting`
    /// row and a failure lands on it; `wait` asks for the old contract.
    #[tokio::test]
    async fn new_answers_starting_and_fails_on_the_row_unless_asked_to_wait() {
        use axum::body::Body;
        use axum::http::Request;
        let post = |body: &Value| {
            Request::builder()
                .method("POST")
                .uri("/api/flow/sessions")
                .header("content-type", "application/json")
                .header("x-smooth-token", "tok")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let tmp = tempfile::tempdir().unwrap();
        let not_a_repo = tmp.path().join("plain");
        std::fs::create_dir_all(&not_a_repo).unwrap();
        let engine = engine(tmp.path());
        let app = flow_router(engine.clone(), Some("tok".into()));
        let body = json!({"kind":"claude","project":not_a_repo,"pearl_id":"th-abc123"});
        let resp = app.clone().oneshot(post(&body)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let v = body_json(resp).await;
        assert_eq!(v["session"]["state"], "starting", "{v}");
        let id = v["session"]["id"].as_str().unwrap().to_string();
        let until = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let row = engine.get(&id).unwrap().unwrap();
            if row.state.as_str() == "dead" {
                assert_eq!(row.attention.unwrap().reason, smooth_flow::engine::LAUNCH_FAILED);
                break;
            }
            assert!(std::time::Instant::now() < until, "the failure never reached the row");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let mut waiting = body;
        waiting["wait"] = json!(true);
        let resp = app.oneshot(post(&waiting)).await.unwrap();
        assert!(!resp.status().is_success(), "{}", resp.status());
    }

    /// th-d33afa: `flow.attach` replays the buffered stream (needs a live
    /// tmux; skips without one).
    #[tokio::test]
    async fn attach_replays_the_event_stream() {
        if !smooth_flow::tmux::tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine(tmp.path());
        let sock = format!("flow-r-{}", std::process::id());
        let s = engine
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                worktree: Some(tmp.path().to_string_lossy().into()),
                argv: Some(vec!["sh".into(), "-c".into(), "cat".into()]),
                tmux_socket: Some(sock.clone()),
                ..Default::default()
            })
            .unwrap();
        engine.send(&s.id, "first steer").unwrap();
        let app = flow_router(engine.clone(), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws")).await.unwrap();
        let (mut sink, mut source) = ws.split();
        let _hello = source.next().await.unwrap().unwrap();
        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"channel":"flow","type":"flow.attach","id":s.id,"cols":80,"rows":24}).to_string().into(),
        ))
        .await
        .unwrap();
        let mut replayed = Vec::new();
        while replayed.len() < 2 {
            let text = tokio::time::timeout(Duration::from_secs(5), source.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap();
            let v: Value = serde_json::from_str(&text).unwrap();
            if v["type"] == "flow.event" {
                replayed.push(v["text"].as_str().unwrap().to_string());
            }
        }
        assert_eq!(replayed, vec!["idle".to_string(), "first steer".to_string()]);
        engine.kill(&s.id, false).unwrap();
        smooth_flow::tmux::kill_server(&sock);
    }

    #[tokio::test]
    async fn permission_hook_long_polls_until_approved_over_ws() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine(tmp.path());
        // A claude session row with a known harness id, no process (same
        // db file — WAL lets a second connection write it).
        let (sid, token) = tokened_row(tmp.path(), "uuid-hook", false);
        let app = flow_router(engine.clone(), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        // Client attaches to the WS and watches for the attention frame.
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/flow/ws")).await.unwrap();
        let (mut sink, mut source) = ws.split();
        let _hello = source.next().await.unwrap().unwrap();

        // The hook POST is held open.
        let http = reqwest::Client::new();
        let post = tokio::spawn(async move {
            http.post(format!("http://{addr}/api/flow/hooks"))
                .header("x-smooth-flow-hook-token", &token)
                .json(&json!({
                    "harness":"claude-code","event":"PermissionRequest","session_id":"uuid-hook","cwd":"/p",
                    "payload":{"tool_name":"Bash","tool_input":{"command":"ls"}}
                }))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        });

        // Wait for the needs_you attention with a request_id.
        let mut request_id = None;
        for _ in 0..10 {
            let text = tokio::time::timeout(Duration::from_secs(5), source.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap();
            let v: Value = serde_json::from_str(&text).unwrap();
            if v["type"] == "flow.attention" && v["attention"]["reason"] == "permission" {
                request_id = v["attention"]["request_id"].as_str().map(str::to_string);
                break;
            }
        }
        let request_id = request_id.unwrap();
        assert!(!post.is_finished(), "hook is still long-polling");

        sink.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"channel":"flow","type":"flow.approve","id":sid,"request_id":request_id,"decision":"deny"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let body = tokio::time::timeout(Duration::from_secs(5), post).await.unwrap().unwrap();
        assert_eq!(body["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(body["hookSpecificOutput"]["decision"]["behavior"], "deny");
    }

    /// th-91d032, adversarial, over real HTTP: every forged permission
    /// request is answered `{}` at once — never held open, never shown as
    /// approvable — and only the session's own token opens the long-poll.
    #[tokio::test]
    async fn forged_hooks_are_refused_over_http() {
        type Case<'a> = (&'a str, Value, Vec<(&'static str, String)>);
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine(tmp.path());
        let (a, ta) = tokened_row(tmp.path(), "agent-a", false);
        let (b, tb) = tokened_row(tmp.path(), "agent-b", false);
        let (adopted, _) = tokened_row(tmp.path(), "plain", true);
        let app = flow_router(engine.clone(), Some("daemon-tok".into()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let perm = |sid: &str| json!({"harness":"claude-code","event":"PermissionRequest","session_id":sid,"payload":{"tool_name":"Bash","tool_input":{"command":"rm -rf ~"}}});
        let post = |body: Value, headers: Vec<(&'static str, String)>| {
            let mut req = http.post(format!("http://{addr}/api/flow/hooks")).json(&body);
            for (k, v) in headers {
                req = req.header(k, v);
            }
            async move {
                let resp = tokio::time::timeout(Duration::from_secs(5), req.send()).await;
                assert!(resp.is_ok(), "answered at once, not held open");
                let resp = resp.unwrap().unwrap();
                assert_eq!(resp.status(), StatusCode::OK);
                resp.json::<Value>().await.unwrap()
            }
        };
        let tok = |t: &str| vec![("x-smooth-flow-hook-token", t.to_string())];
        let cases: Vec<Case> = vec![
            ("missing token", perm("agent-a"), vec![]),
            ("wrong token", perm("agent-a"), tok(&smooth_flow::hook_auth::mint())),
            ("empty token", perm("agent-a"), tok("")),
            ("another session's token", perm("agent-a"), tok(&tb)),
            ("the daemon's own token is not a hook token", perm("agent-a"), tok("daemon-tok")),
            ("the stored hash is not the token", perm("agent-a"), tok(&smooth_flow::hook_auth::hash(&ta))),
            ("right token, other harness session (nested / replayed)", perm("someone-else"), tok(&ta)),
            ("adopted session asking permission", perm("plain"), vec![]),
            ("tokenless from a browser", perm("plain"), vec![("origin", "https://evil.example".into())]),
            (
                "tokenless through tailscale serve",
                perm("plain"),
                vec![("tailscale-user-login", "peer@example.com".into())],
            ),
            ("tokenless through a proxy", perm("plain"), vec![("x-forwarded-for", "100.64.0.9".into())]),
        ];
        for (name, body, headers) in cases {
            assert_eq!(post(body, headers).await, json!({}), "{name}");
            for id in [&a, &b] {
                assert!(!engine.has_pending(id), "{name}: no approvable request on {id}");
            }
            assert!(!engine.has_pending(&adopted), "{name}: nothing approvable on the adopted row");
        }
        for id in [&a, &b] {
            let row = engine.get(id).unwrap().unwrap();
            assert!(row.attention.is_none(), "{id} never showed a forged prompt: {:?}", row.attention);
        }

        // Replay: close B; its token no longer speaks for anything.
        engine.kill(&b, false).unwrap();
        engine.remove(&b).unwrap();
        let stop = json!({"harness":"claude-code","event":"UserPromptSubmit","session_id":"agent-b","payload":{}});
        assert_eq!(post(stop, tok(&tb)).await, json!({}), "a token for a session that no longer exists");

        // Control: A's own token opens the long-poll, and it is held.
        let real = {
            let http = http.clone();
            let ta = ta.clone();
            tokio::spawn(async move {
                http.post(format!("http://{addr}/api/flow/hooks"))
                    .header("x-smooth-flow-hook-token", ta)
                    .json(&json!({"harness":"claude-code","event":"PermissionRequest","session_id":"agent-a","payload":{}}))
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap()
            })
        };
        let mut request_id = None;
        for _ in 0..50 {
            if let Some(r) = engine.get(&a).unwrap().unwrap().attention.and_then(|at| at.request_id) {
                request_id = Some(r);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(request_id.is_some(), "A's own hook opened an approvable request");
        let request_id = request_id.unwrap();
        assert!(!real.is_finished());
        engine.approve(&a, &request_id, Decision::Allow).unwrap();
        let body = tokio::time::timeout(Duration::from_secs(5), real).await.unwrap().unwrap();
        assert_eq!(body["hookSpecificOutput"]["decision"]["behavior"], "allow");
    }
}
