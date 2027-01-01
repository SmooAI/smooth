//! `/api/board`: every repo's projects and agents, for the web app (th-aa788a).
//!
//! The board is worked out by `th board`, and smooth-daemon can't link
//! smooth-cli, so this runs `th` and relays its JSON, as `ci_queue_route` does.
//! Nothing runs unless someone is looking, and never two overviews at once.
//!
//! `GET /api/board/terminal` is a WebSocket on an agent's terminal: binary both
//! ways for what is shown and typed, and a text frame `{"cols":…,"rows":…}` when
//! the window changes. Closing it leaves the agent running.
//!
//! Every route needs the daemon's token: this can start agents and type into them.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_flow::protocol::{parse_client_frame, ClientFrame, ServerFrame};
use smooth_flow::pty::PtyAttach;
use tokio::sync::Mutex;

/// An overview this young is served without running `th` again.
const FRESH: Duration = Duration::from_millis(2500);
const FOLDER_FRESH: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(30);
/// For a clone. `th` gives up a little earlier and says why.
const CLONE_TIMEOUT: Duration = Duration::from_secs(300);

type Failure = (StatusCode, Json<Value>);

#[derive(Clone)]
pub struct BoardState {
    /// `th board`, before what is asked of it. `None` = no `th` found.
    argv: Option<Vec<OsString>>,
    token: Option<Arc<str>>,
    /// The pearls themselves, for the graph.
    db: Arc<Path>,
    /// Where SmoothFlow Guard listens on a Mac.
    guard: Arc<Path>,
    /// Where files from a phone go.
    files: Arc<Path>,
    /// The key and the phones for notifications.
    push: Arc<Path>,
    overview: Arc<Mutex<Option<(Instant, Value)>>>,
    folders: Arc<Mutex<HashMap<String, (Instant, Value)>>>,
}

impl BoardState {
    #[must_use]
    pub fn from_th(token: Option<String>) -> Self {
        Self::with_argv(smooth_tools::th::resolve_th().map(|th| vec![th.into_os_string(), "board".into()]), token)
    }

    /// Any command that answers like `th board` (tests use `sh -c`).
    #[must_use]
    pub fn with_argv(argv: Option<Vec<OsString>>, token: Option<String>) -> Self {
        Self {
            argv,
            token: token.map(Into::into),
            db: smooth_pearls::default_db_path().into(),
            guard: dirs_next::home_dir().unwrap_or_default().join(".smooth/computer/app.sock").into(),
            files: crate::flow_files::folder().into(),
            push: crate::flow_push::folder().into(),
            overview: Arc::default(),
            folders: Arc::default(),
        }
    }

    async fn overview(&self) -> Result<Value, Failure> {
        // Held across the read, so a second viewer waits for the first one's `th`.
        let mut kept = self.overview.lock().await;
        if let Some((at, v)) = kept.as_ref() {
            if at.elapsed() < FRESH {
                return Ok(v.clone());
            }
        }
        let v = self.run(None, &["all"]).await?;
        *kept = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    /// The board as a client gets it, for the daemon itself. `None` when it can't be read.
    pub(crate) async fn now(&self) -> Option<Value> {
        self.overview().await.ok()
    }

    pub(crate) fn push_folder(&self) -> &Path {
        &self.push
    }

    /// All that SmoothFlow Guard says about what goes on; null when it isn't there.
    pub(crate) async fn guard_now(&self) -> Value {
        ask_guard(&self.guard, &json!({"method": "now", "agent": "phone", "params": {}}))
            .await
            .map_or(Value::Null, |v| v["result"].clone())
    }

    /// Only repos the overview lists: a path from the page is not run in as is.
    async fn repo(&self, root: &str) -> Result<(), Failure> {
        let known = |v: &Value| v["repos"].as_array().is_some_and(|r| r.iter().any(|r| r["root"] == root));
        if self.overview.lock().await.as_ref().is_some_and(|(_, v)| known(v)) || known(&self.overview().await?) {
            return Ok(());
        }
        Err(failure(StatusCode::NOT_FOUND, "no such repo on the board"))
    }

    /// A folder the person named for a new project. Any folder will do: they can
    /// type in the agents' terminals as well.
    fn folder(named: &str) -> Result<String, Failure> {
        let home = std::env::var("HOME").unwrap_or_default();
        let path = match named.trim().strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
            _ => named.trim().to_string(),
        };
        if path.starts_with('/') && std::path::Path::new(&path).is_dir() {
            return Ok(path);
        }
        Err(failure(
            StatusCode::BAD_REQUEST,
            "There is no such folder. Write its whole path, or start with ~/",
        ))
    }

    async fn run(&self, dir: Option<&str>, args: &[&str]) -> Result<Value, Failure> {
        self.run_for(TIMEOUT, dir, args).await
    }

    async fn run_for(&self, limit: Duration, dir: Option<&str>, args: &[&str]) -> Result<Value, Failure> {
        let Some((bin, first)) = self.argv.as_deref().and_then(<[OsString]>::split_first) else {
            return Err(failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "No `th` found for this daemon (set SMOOTH_TH_BIN, or install th).",
            ));
        };
        let mut cmd = tokio::process::Command::new(bin);
        cmd.args(first).args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        // The person is asking, also when this daemon was started from an agent's shell.
        for var in [
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDECODE",
            "CODEX_THREAD_ID",
            "CMUX_SURFACE_ID",
            "TMUX",
            "TMUX_PANE",
        ] {
            cmd.env_remove(var);
        }
        if let Some(dir) = dir {
            cmd.current_dir(Path::new(dir));
        }
        let out = match tokio::time::timeout(limit, cmd.output()).await {
            Err(_) => {
                return Err(failure(
                    StatusCode::GATEWAY_TIMEOUT,
                    &format!("th board took over {}s; the machine may be swamped.", limit.as_secs()),
                ))
            }
            Ok(Err(e)) => return Err(failure(StatusCode::BAD_GATEWAY, &format!("could not run th: {e}"))),
            Ok(Ok(out)) => out,
        };
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("unrecognized subcommand") || stderr.contains("unexpected argument") {
                return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "This th is too old for the board. Update it."));
            }
            let said = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("th board failed");
            return Err(failure(StatusCode::BAD_REQUEST, said.trim_start_matches("Error: ")));
        }
        serde_json::from_slice(&out.stdout).map_err(|_| failure(StatusCode::BAD_GATEWAY, "th board did not print JSON"))
    }

    /// Something changed, so the next look is a new one.
    async fn act(&self, root: &str, args: &[&str]) -> Result<Json<Value>, Failure> {
        self.repo(root).await?;
        let done = self.run(Some(root), args).await?;
        *self.overview.lock().await = None;
        Ok(Json(done))
    }
}

fn failure(status: StatusCode, said: &str) -> Failure {
    (status, Json(json!({ "error": said })))
}

pub fn board_router(state: BoardState) -> Router {
    Router::new()
        .route("/api/board", get(overview))
        .route("/api/board/card", get(card))
        .route("/api/board/graph", get(graph))
        .route("/api/board/folder", get(folder))
        .route("/api/board/file", get(file))
        .route("/api/board/send", post(send))
        .route("/api/board/start", post(start))
        .route("/api/board/begin", post(begin))
        .route("/api/board/create", post(create))
        .route("/api/board/rename", post(rename))
        .route("/api/board/resume", post(resume))
        .route("/api/board/talk", get(talk))
        .route("/api/board/say", post(say))
        .route("/api/board/stop", post(stop))
        .route("/api/board/answer", post(choose))
        .route("/api/board/teams", get(teams))
        .route("/api/board/team", post(team))
        .route("/api/board/template", post(template))
        .route("/api/board/terminal", get(terminal))
        .route_layer(middleware::from_fn_with_state(state.clone(), gate))
        .with_state(state)
}

/// What a client asks over the flow socket instead of HTTP: a phone behind the
/// relay has nothing else. `what` is the path below `/api/board/`. For the
/// terminals see [`AgentTerminals`].
pub async fn answer(st: BoardState, what: &str, with: Value) -> (StatusCode, Value) {
    fn read<T: serde::de::DeserializeOwned>(with: Value) -> Result<T, Failure> {
        serde_json::from_value(with).map_err(|e| failure(StatusCode::BAD_REQUEST, &e.to_string()))
    }
    let st = State(st);
    let done = async move {
        match what {
            "" => overview(st).await,
            "card" => card(st, Query(read(with)?)).await,
            "folder" => folder(st, Query(read(with)?)).await,
            "file" => file(st, Query(read(with)?)).await,
            "graph" => {
                let Json(g) = graph(st).await?;
                serde_json::to_value(g)
                    .map(Json)
                    .map_err(|e| failure(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))
            }
            "teams" => teams(st, Query(read(with)?)).await,
            "send" => send(st, Json(read(with)?)).await,
            "start" => start(st, Json(read(with)?)).await,
            "begin" => begin(st, Json(read(with)?)).await,
            "create" => create(st, Json(read(with)?)).await,
            "rename" => rename(st, Json(read(with)?)).await,
            "resume" => resume(st, Json(read(with)?)).await,
            // No more than an agent's terminal gives, which is on this line too.
            "talk" => talk(st, Query(read(with)?)).await,
            "say" => say(st, Json(read(with)?)).await,
            "stop" => stop(st, Json(read(with)?)).await,
            "answer" => choose(st, Json(read(with)?)).await,
            "team" => team(st, Json(read(with)?)).await,
            "template" => template(st, Json(read(with)?)).await,
            "vault" => vault(&st.guard, with).await,
            // Only to be read. Answers and Stop go over the screen's sealed line: an agent can reach this one.
            "agents" => agents(&st.guard).await,
            "attach" => tokio::task::spawn_blocking(move || crate::flow_files::take(&st.files, with))
                .await
                .map_err(|e| failure(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?
                .map(Json)
                .map_err(|why| failure(StatusCode::BAD_REQUEST, &why)),
            // Where Apple reaches this phone, for "Approval needed" on its lock screen.
            "push" => crate::flow_push::register(&st.push, with)
                .map(Json)
                .map_err(|why| failure(StatusCode::BAD_REQUEST, &why)),
            // The screen itself has its own socket: `flow_screen`.
            "screen" => Ok(Json(json!({"ticket": crate::flow_screen::issue_ticket()}))),
            _ => Err(failure(StatusCode::NOT_FOUND, "This Mac can't do that yet. Update Smooth on it.")),
        }
    };
    match done.await {
        Ok(Json(v)) => (StatusCode::OK, v),
        Err((status, Json(v))) => (status, v),
    }
}

/// A phone and SmoothFlow Guard, about sign-ins (SMOODEV-4325). Carried and not read:
/// they sign and seal it between themselves. Only what a phone says goes through here.
#[cfg(unix)]
async fn vault(guard: &Path, with: Value) -> Result<Json<Value>, Failure> {
    let what = with["do"].as_str().unwrap_or_default();
    if !["hello", "questions", "yes", "no"].contains(&what) {
        return Err(failure(StatusCode::NOT_FOUND, "This Mac can't do that yet. Update Smooth on it."));
    }
    let answer = ask_guard(guard, &json!({"method": format!("vault.phone.{what}"), "agent": "phone", "params": with})).await?;
    if let Some(why) = answer["error"]["message"].as_str() {
        return Err(failure(StatusCode::BAD_REQUEST, why));
    }
    Ok(Json(answer["result"].clone()))
}

/// Which agent uses the Mac or wants to, for the phone's Home (SMOODEV-4324): names from
/// SmoothFlow Guard and nothing else, whatever it may say besides.
#[cfg(unix)]
async fn agents(guard: &Path) -> Result<Json<Value>, Failure> {
    let answer = ask_guard(guard, &json!({"method": "now", "agent": "phone", "params": {}})).await?;
    let now = &answer["result"];
    // One from before this knows no such question.
    let Some(held) = now["held"].as_bool() else {
        return Err(failure(StatusCode::NOT_FOUND, "This Mac can't do that yet. Update SmoothFlow on it."));
    };
    let names = |v: &Value| match (v["agent"].as_str(), v["app"].as_str()) {
        (Some(agent), Some(app)) => json!({"agent": agent, "app": app}),
        _ => Value::Null,
    };
    Ok(Json(json!({"work": names(&now["work"]), "question": names(&now["question"]), "held": held})))
}

/// One line there, one line back.
#[cfg(unix)]
async fn ask_guard(guard: &Path, line: &Value) -> Result<Value, Failure> {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
    let shut = || failure(StatusCode::SERVICE_UNAVAILABLE, "SmoothFlow isn't open on your Mac, or needs an update there.");
    let ask = async {
        let mut stream = tokio::net::UnixStream::connect(guard).await?;
        stream.write_all(format!("{line}\n").as_bytes()).await?;
        let mut said = String::new();
        tokio::io::BufReader::new(stream).read_line(&mut said).await?;
        Ok::<_, std::io::Error>(said)
    };
    let Ok(Ok(said)) = tokio::time::timeout(TIMEOUT, ask).await else {
        return Err(shut());
    };
    serde_json::from_str(&said).map_err(|_| shut())
}

#[cfg(not(unix))]
#[allow(clippy::unused_async, reason = "the same call as on a Mac")]
async fn ask_guard(_: &Path, _: &Value) -> Result<Value, Failure> {
    Err(failure(StatusCode::NOT_FOUND, "Only a Mac has SmoothFlow Guard for now."))
}

#[cfg(not(unix))]
#[allow(clippy::unused_async, reason = "the same call as on a Mac")]
async fn vault(_: &Path, _: Value) -> Result<Json<Value>, Failure> {
    Err(failure(StatusCode::NOT_FOUND, "Only a Mac has the vault for now."))
}

#[cfg(not(unix))]
#[allow(clippy::unused_async, reason = "the same call as on a Mac")]
async fn agents(_: &Path) -> Result<Json<Value>, Failure> {
    Err(failure(StatusCode::NOT_FOUND, "Agents only use the apps of a Mac for now."))
}

async fn gate(State(st): State<BoardState>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, req: Request, next: Next) -> Response {
    if crate::flow_route::authorized(st.token.as_deref(), &headers, &q) {
        next.run(req).await
    } else {
        failure(StatusCode::UNAUTHORIZED, "missing or invalid local token").into_response()
    }
}

async fn overview(State(st): State<BoardState>) -> Result<Json<Value>, Failure> {
    st.overview().await.map(Json)
}

/// Every pearl on the machine and what connects them, for the view to fly through.
/// Read here, not through `th`: it is only data.
async fn graph(State(st): State<BoardState>) -> Result<Json<smooth_pearls::links::PearlGraph>, Failure> {
    let db = st.db.clone();
    let read = move || smooth_pearls::PearlStore::open_with_db(&db, Path::new("/"))?.graph();
    match tokio::task::spawn_blocking(read).await {
        Ok(Ok(g)) => Ok(Json(g)),
        Ok(Err(e)) => Err(failure(StatusCode::INTERNAL_SERVER_ERROR, &format!("could not read the pearls: {e:#}"))),
        Err(e) => Err(failure(StatusCode::INTERNAL_SERVER_ERROR, &format!("could not read the pearls: {e}"))),
    }
}

#[derive(Deserialize)]
struct CardQuery {
    root: String,
    id: String,
}

async fn card(State(st): State<BoardState>, Query(q): Query<CardQuery>) -> Result<Json<Value>, Failure> {
    st.repo(&q.root).await?;
    st.run(Some(&q.root), &["show", "--", &q.id]).await.map(Json)
}

#[derive(Deserialize)]
struct FolderQuery {
    root: String,
}

/// What a folder's page says. It asks git, GitHub and the agents' logs, so it is
/// kept a little longer than the overview.
async fn folder(State(st): State<BoardState>, Query(q): Query<FolderQuery>) -> Result<Json<Value>, Failure> {
    st.repo(&q.root).await?;
    if let Some((at, v)) = st.folders.lock().await.get(&q.root) {
        if at.elapsed() < FOLDER_FRESH {
            return Ok(Json(v.clone()));
        }
    }
    let v = st.run(Some(&q.root), &["folder"]).await?;
    st.folders.lock().await.insert(q.root, (Instant::now(), v.clone()));
    Ok(Json(v))
}

#[derive(Deserialize)]
struct FileQuery {
    root: String,
    path: String,
}

/// `th` only gives out files that the folder's page lists.
async fn file(State(st): State<BoardState>, Query(q): Query<FileQuery>) -> Result<Json<Value>, Failure> {
    st.repo(&q.root).await?;
    st.run(Some(&q.root), &["file", "--", &q.path]).await.map(Json)
}

#[derive(Deserialize)]
struct SendBody {
    root: String,
    to: String,
    body: String,
    #[serde(default)]
    about: Option<String>,
}

async fn send(State(st): State<BoardState>, Json(b): Json<SendBody>) -> Result<Json<Value>, Failure> {
    let about = b.about.as_deref().map(|id| format!("--about={id}"));
    let mut args = vec!["send"];
    args.extend(about.as_deref());
    // After `--`, a message that starts with a dash is still a message.
    args.extend(["--", &b.to, &b.body]);
    st.act(&b.root, &args).await
}

#[derive(Deserialize)]
struct StartBody {
    root: String,
    id: String,
    said: String,
    /// Left out: the project's own leader.
    #[serde(default)]
    on: Option<String>,
}

async fn start(State(st): State<BoardState>, Json(b): Json<StartBody>) -> Result<Json<Value>, Failure> {
    let on = b.on.as_deref().map(|on| format!("--on={on}"));
    let mut args = vec!["start"];
    args.extend(on.as_deref());
    args.extend(["--", &b.id, &b.said]);
    st.act(&b.root, &args).await
}

/// Something new, from what the person wrote. Where: a folder there is, one to
/// make, or a repository to clone.
#[derive(Deserialize)]
struct BeginBody {
    said: String,
    #[serde(default)]
    root: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    clone: Option<String>,
    /// Who works on it: one agent, or a team. Left out: the usual one.
    #[serde(default)]
    on: Option<String>,
    #[serde(default)]
    team: Option<Value>,
    #[serde(default)]
    trust: bool,
}

async fn begin(State(st): State<BoardState>, Json(b): Json<BeginBody>) -> Result<Json<Value>, Failure> {
    let flag = |name: &str, v: Option<String>| v.map(|v| format!("--{name}={v}"));
    let limit = if b.clone.is_some() { CLONE_TIMEOUT } else { TIMEOUT };
    let dir = match (&b.root, &b.folder, &b.clone) {
        (Some(root), None, None) => Some(BoardState::folder(root)?),
        (None, Some(_), None) | (None, None, Some(_)) => None,
        _ => return Err(failure(StatusCode::BAD_REQUEST, "Choose one place to work in.")),
    };
    let flags = [
        flag("folder", b.folder),
        flag("clone", b.clone),
        flag("on", b.on),
        flag("team", b.team.map(|t| t.to_string())),
        b.trust.then(|| "--trust".to_string()),
    ];
    let mut args = vec!["begin"];
    args.extend(flags.iter().flatten().map(String::as_str));
    args.extend(["--", &b.said]);
    let made = st.run_for(limit, dir.as_deref(), &args).await?;
    *st.overview.lock().await = None;
    Ok(Json(made))
}

#[derive(Deserialize)]
struct CreateBody {
    root: String,
    title: String,
    #[serde(default)]
    about: String,
    /// Who works on it. `th` checks it.
    #[serde(default)]
    team: Option<Value>,
}

async fn create(State(st): State<BoardState>, Json(b): Json<CreateBody>) -> Result<Json<Value>, Failure> {
    let about = format!("--about={}", b.about);
    let team = b.team.map(|t| format!("--team={t}"));
    let mut args = vec!["create", &about];
    args.extend(team.as_deref());
    args.extend(["--", &b.title]);
    let made = st.run(Some(&BoardState::folder(&b.root)?), &args).await?;
    *st.overview.lock().await = None;
    Ok(Json(made))
}

#[derive(Deserialize)]
struct RenameBody {
    root: String,
    id: String,
    name: String,
}

async fn rename(State(st): State<BoardState>, Json(b): Json<RenameBody>) -> Result<Json<Value>, Failure> {
    st.act(&b.root, &["rename", "--", &b.id, &b.name]).await
}

/// Agents are known by name on the whole machine, so this needs no repo.
#[derive(Deserialize)]
struct ResumeBody {
    agent: String,
}

async fn resume(State(st): State<BoardState>, Json(b): Json<ResumeBody>) -> Result<Json<Value>, Failure> {
    let done = st.run(None, &["resume", "--", &b.agent]).await?;
    *st.overview.lock().await = None;
    Ok(Json(done))
}

/// An agent's conversation, a page at a time: the end, what came before a place,
/// what came after one, or all of a single step (SMOODEV-4341).
#[derive(Deserialize)]
struct TalkQuery {
    agent: String,
    #[serde(default)]
    before: Option<u64>,
    #[serde(default)]
    after: Option<u64>,
    #[serde(default)]
    step: Option<String>,
}

async fn talk(State(st): State<BoardState>, Query(q): Query<TalkQuery>) -> Result<Json<Value>, Failure> {
    let flags = [
        q.before.map(|n| format!("--before={n}")),
        q.after.map(|n| format!("--after={n}")),
        q.step.map(|s| format!("--step={s}")),
    ];
    let mut args = vec!["talk"];
    args.extend(flags.iter().flatten().map(String::as_str));
    args.extend(["--", &q.agent]);
    st.run(None, &args).await.map(Json)
}

#[derive(Deserialize)]
struct SayBody {
    agent: String,
    text: String,
}

async fn say(State(st): State<BoardState>, Json(b): Json<SayBody>) -> Result<Json<Value>, Failure> {
    st.run(None, &["say", "--", &b.agent, &b.text]).await.map(Json)
}

async fn stop(State(st): State<BoardState>, Json(b): Json<ResumeBody>) -> Result<Json<Value>, Failure> {
    st.run(None, &["stop", "--", &b.agent]).await.map(Json)
}

#[derive(Deserialize)]
struct ChooseBody {
    agent: String,
    question: String,
    /// From 0.
    option: usize,
}

async fn choose(State(st): State<BoardState>, Json(b): Json<ChooseBody>) -> Result<Json<Value>, Failure> {
    st.run(None, &["answer", "--", &b.agent, &b.question, &b.option.to_string()]).await.map(Json)
}

#[derive(Deserialize)]
struct RepoQuery {
    /// Left out while the board has no repo yet.
    root: Option<String>,
}

async fn teams(State(st): State<BoardState>, Query(q): Query<RepoQuery>) -> Result<Json<Value>, Failure> {
    if let Some(root) = &q.root {
        st.repo(root).await?;
    }
    st.run(q.root.as_deref(), &["teams"]).await.map(Json)
}

#[derive(Deserialize)]
struct TeamBody {
    root: String,
    id: String,
    team: Value,
}

async fn team(State(st): State<BoardState>, Json(b): Json<TeamBody>) -> Result<Json<Value>, Failure> {
    st.act(&b.root, &["team", "--", &b.id, &b.team.to_string()]).await
}

#[derive(Deserialize)]
struct TemplateBody {
    root: String,
    name: String,
    /// Left out: delete the template.
    #[serde(default)]
    team: Option<Value>,
}

async fn template(State(st): State<BoardState>, Json(b): Json<TemplateBody>) -> Result<Json<Value>, Failure> {
    let team = b.team.map(|t| t.to_string());
    let mut args = vec!["template", "--", &b.name];
    args.extend(team.as_deref());
    st.act(&b.root, &args).await
}

// ── An agent's terminal ───────────────────────────────────────────────

#[derive(Deserialize)]
struct TerminalQuery {
    agent: String,
    #[serde(default = "default_cols")]
    cols: u16,
    #[serde(default = "default_rows")]
    rows: u16,
}

const fn default_cols() -> u16 {
    80
}

const fn default_rows() -> u16 {
    24
}

#[derive(Deserialize)]
struct Size {
    cols: u16,
    rows: u16,
}

impl BoardState {
    fn terminal_of(&self, agent: String) -> Option<Vec<String>> {
        let mut argv: Vec<String> = self.argv.as_ref()?.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        argv.extend(["terminal".into(), "--".into(), agent]);
        Some(argv)
    }
}

async fn terminal(State(st): State<BoardState>, Query(q): Query<TerminalQuery>, ws: WebSocketUpgrade) -> Response {
    let Some(argv) = st.terminal_of(q.agent) else {
        return failure(StatusCode::SERVICE_UNAVAILABLE, "No `th` found for this daemon.").into_response();
    };
    ws.on_upgrade(move |socket| show(socket, argv, q.cols, q.rows))
}

async fn show(mut socket: WebSocket, argv: Vec<String>, cols: u16, rows: u16) {
    let (tx, mut shown) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    // Blocking the reader when the browser is slow makes tmux wait, and it then
    // draws the latest screen instead of queueing every step.
    let on_output = Arc::new(move |_, bytes| {
        let _ = tx.blocking_send(bytes);
    });
    let pty = match tokio::task::spawn_blocking(move || PtyAttach::spawn(&argv, cols, rows, on_output)).await {
        Ok(Ok(pty)) => pty,
        Ok(Err(e)) => {
            let _ = socket.send(Message::Binary(format!("{e:#}\r\n").into_bytes().into())).await;
            return;
        }
        Err(_) => return,
    };
    loop {
        tokio::select! {
            bytes = shown.recv() => match bytes {
                // An empty chunk is the end.
                Some(b) if !b.is_empty() => {
                    if socket.send(Message::Binary(b.into())).await.is_err() {
                        break;
                    }
                }
                _ => break,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Binary(typed))) => {
                    if pty.write(&typed).is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Text(t))) => {
                    if let Ok(s) = serde_json::from_str::<Size>(&t) {
                        let _ = pty.resize(s.cols, s.rows);
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    pty.close();
    let _ = socket.send(Message::Close(None)).await;
}

/// The agents' terminals one client of the flow socket has open. They go by
/// the frames of a session's terminal, with `agent:<name>` as the session.
pub struct AgentTerminals {
    board: Option<BoardState>,
    shown: tokio::sync::mpsc::Sender<ServerFrame>,
    open: HashMap<String, Arc<PtyAttach>>,
}

impl AgentTerminals {
    pub fn new(board: Option<BoardState>, shown: tokio::sync::mpsc::Sender<ServerFrame>) -> Self {
        Self {
            board,
            shown,
            open: HashMap::new(),
        }
    }

    /// `None`: this frame is about something else.
    pub async fn take(&mut self, text: &str) -> Option<anyhow::Result<()>> {
        // This sees every key someone types, so look before reading it.
        if !text.contains("\"agent:") {
            return None;
        }
        let frame = parse_client_frame(text).ok()??;
        let (ClientFrame::Attach { id, .. } | ClientFrame::Detach { id } | ClientFrame::Input { id, .. } | ClientFrame::Resize { id, .. }) = &frame else {
            return None;
        };
        let agent = id.strip_prefix("agent:")?.to_string();
        Some(self.act(agent, frame).await)
    }

    async fn act(&mut self, agent: String, frame: ClientFrame) -> anyhow::Result<()> {
        match frame {
            ClientFrame::Attach { id, cols, rows, .. } => {
                let argv = self
                    .board
                    .as_ref()
                    .and_then(|b| b.terminal_of(agent))
                    .context("No `th` found for this daemon.")?;
                // The client starts over with an empty screen, so draw it all.
                self.open.remove(&id);
                let (shown, of) = (self.shown.clone(), id.clone());
                let on_output = Arc::new(move |seq, bytes: Vec<u8>| {
                    // An empty chunk is the end; the last screen says why.
                    if !bytes.is_empty() {
                        let data_b64 = BASE64.encode(if seq == 0 { [b"\x1bc\x1b[3J", &bytes[..]].concat() } else { bytes });
                        let _ = shown.blocking_send(ServerFrame::Output { id: of.clone(), seq, data_b64 });
                    }
                });
                let pty = tokio::task::spawn_blocking(move || PtyAttach::spawn(&argv, cols, rows, on_output)).await??;
                self.open.insert(id, pty);
            }
            ClientFrame::Detach { id } => {
                self.open.remove(&id);
            }
            ClientFrame::Input { id, data_b64 } => {
                let typed = BASE64.decode(data_b64)?;
                self.open.get(&id).context("that terminal isn't open")?.write(&typed)?;
            }
            ClientFrame::Resize { id, cols, rows } => {
                self.open.get(&id).context("that terminal isn't open")?.resize(cols, rows)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use axum::body::Body;
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tower::ServiceExt as _;

    /// Stands in for `th board`: prints the overview, or its arguments.
    fn state(root: &str) -> BoardState {
        let script = format!(
            r#"case "$1" in
                all) echo '{{"repos":[{{"root":"{root}"}}]}}' ;;
                start) echo "Error: bob is on it already" >&2; exit 1 ;;
                terminal) stty size; cat ;;
                *) printf '{{"dir":"%s","args":"%s"}}' "$(basename "$PWD")" "$(echo "$*" | tr -d '"')" ;;
            esac"#
        );
        let argv = ["sh", "-c", &script, "th"].map(OsString::from).to_vec();
        BoardState::with_argv(Some(argv), Some("tok".into()))
    }

    fn app(root: &str) -> Router {
        board_router(state(root))
    }

    async fn ask(app: Router, method: &str, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
        let req = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn nothing_answers_without_the_token() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        for (method, uri) in [
            ("GET", "/api/board"),
            ("GET", "/api/board/card?root=x&id=y"),
            ("GET", "/api/board/graph"),
            ("GET", "/api/board/folder?root=x"),
            ("GET", "/api/board/file?root=x&path=y"),
            ("GET", "/api/board/terminal?agent=bob"),
            ("POST", "/api/board/send"),
            ("POST", "/api/board/start"),
            ("POST", "/api/board/begin"),
            ("POST", "/api/board/create"),
            ("POST", "/api/board/rename"),
            ("POST", "/api/board/resume"),
            ("GET", "/api/board/teams?root=x"),
            ("POST", "/api/board/team"),
            ("POST", "/api/board/template"),
        ] {
            assert_eq!(ask(app(root), method, uri, "wrong", json!({})).await.0, StatusCode::UNAUTHORIZED, "{uri}");
        }
        assert_eq!(ask(app(root), "GET", "/api/board", "tok", json!({})).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn the_graph_has_the_pearls_of_every_project() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("pearls.db");
        for project in ["one", "two"] {
            let store = smooth_pearls::PearlStore::open_with_db(&db, &tmp.path().join(project)).unwrap();
            store
                .create(&smooth_pearls::NewPearl {
                    title: format!("in {project}"),
                    description: "not sent".into(),
                    pearl_type: smooth_pearls::PearlType::Task,
                    priority: smooth_pearls::Priority::Medium,
                    assigned_to: None,
                    parent_id: None,
                    labels: vec![],
                })
                .unwrap();
        }
        let mut state = BoardState::with_argv(None, Some("tok".into()));
        state.db = db.into();
        let over_the_socket = answer(state.clone(), "graph", Value::Null).await;
        let (status, said) = ask(board_router(state), "GET", "/api/board/graph", "tok", json!({})).await;
        assert_eq!(over_the_socket, (StatusCode::OK, said.clone()), "a phone gets the same");
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(said["pearls"].as_array().unwrap().len(), 2);
        assert_eq!(said["projects"][1]["name"], "two");
        assert!(!said.to_string().contains("not sent"), "titles are enough to fly past");
    }

    #[tokio::test]
    async fn a_message_reaches_th_whole_and_in_its_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let body = json!({ "root": root, "to": "bob", "body": "--help me; $(rm x)", "about": "th-1" });
        let (status, said) = ask(app(root), "POST", "/api/board/send", "tok", body).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(said["args"], "send --about=th-1 -- bob --help me; $(rm x)");
        assert_eq!(said["dir"], tmp.path().file_name().unwrap().to_str().unwrap());
    }

    #[tokio::test]
    async fn a_team_reaches_th_as_it_was_chosen() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let team = json!({ "lead": 1 });
        for (path, body, want) in [
            (
                "create",
                json!({ "root": root, "title": "T", "team": team }),
                "create --about= --team={lead:1} -- T",
            ),
            ("create", json!({ "root": root, "title": "T" }), "create --about= -- T"),
            (
                "begin",
                json!({ "said": "-x y", "root": root, "team": team, "trust": true }),
                "begin --team={lead:1} --trust -- -x y",
            ),
            (
                "begin",
                json!({ "said": "x", "folder": "-n", "on": "codex" }),
                "begin --folder=-n --on=codex -- x",
            ),
            ("begin", json!({ "said": "x", "clone": "a/b" }), "begin --clone=a/b -- x"),
            ("rename", json!({ "root": root, "id": "th-1", "name": "-x y" }), "rename -- th-1 -x y"),
            ("resume", json!({ "agent": "-ada" }), "resume -- -ada"),
            ("say", json!({ "agent": "ada", "text": "-x y" }), "say -- ada -x y"),
            ("stop", json!({ "agent": "-ada" }), "stop -- -ada"),
            ("answer", json!({ "agent": "ada", "question": "ab12", "option": 1 }), "answer -- ada ab12 1"),
            ("team", json!({ "root": root, "id": "th-1", "team": team }), "team -- th-1 {lead:1}"),
            ("template", json!({ "root": root, "name": "Mine", "team": team }), "template -- Mine {lead:1}"),
            ("template", json!({ "root": root, "name": "Mine" }), "template -- Mine"),
        ] {
            let (status, said) = ask(app(root), "POST", &format!("/api/board/{path}"), "tok", body).await;
            assert_eq!((status, said["args"].as_str()), (StatusCode::OK, Some(want)), "{said}");
        }
    }

    #[tokio::test]
    async fn something_new_needs_one_place() {
        for body in [
            json!({ "said": "x" }),
            json!({ "said": "x", "folder": "a", "clone": "b/c" }),
            json!({ "said": "x", "root": "/", "folder": "a" }),
            json!({ "said": "x", "root": "/no/such/folder" }),
        ] {
            assert_eq!(
                ask(app("/r"), "POST", "/api/board/begin", "tok", body.clone()).await.0,
                StatusCode::BAD_REQUEST,
                "{body}"
            );
        }
    }

    #[tokio::test]
    async fn only_repos_on_the_board_and_what_th_refused_is_told() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let (status, _) = ask(app(root), "GET", "/api/board/card?root=/etc&id=th-1", "tok", json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let body = json!({ "root": root, "id": "th-1", "said": "go", "on": "claude" });
        let (status, said) = ask(app(root), "POST", "/api/board/start", "tok", body).await;
        assert_eq!((status, &said["error"]), (StatusCode::BAD_REQUEST, &json!("bob is on it already")));
    }

    #[tokio::test]
    async fn a_folders_page_and_its_files_come_from_a_folder_on_the_board() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        for (what, with, want) in [
            ("folder", json!({ "root": root }), "folder"),
            ("file", json!({ "root": root, "path": "-x.pdf" }), "file -- -x.pdf"),
        ] {
            let (status, said) = answer(state(root), what, with).await;
            assert_eq!((status, said["args"].as_str()), (StatusCode::OK, Some(want)), "{said}");
            let (status, _) = answer(state(root), what, json!({ "root": "/etc", "path": "/etc/passwd" })).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn a_conversation_comes_a_page_at_a_time() {
        for (with, want) in [
            (json!({ "agent": "-ada" }), "talk -- -ada"),
            (json!({ "agent": "ada", "before": 12 }), "talk --before=12 -- ada"),
            (json!({ "agent": "ada", "after": 0 }), "talk --after=0 -- ada"),
            (json!({ "agent": "ada", "step": "12.0" }), "talk --step=12.0 -- ada"),
        ] {
            let (status, said) = answer(state("/r"), "talk", with).await;
            assert_eq!((status, said["args"].as_str()), (StatusCode::OK, Some(want)), "{said}");
        }
        let (status, said) = ask(app("/r"), "GET", "/api/board/talk?agent=ada&after=7", "tok", json!({})).await;
        assert_eq!((status, said["args"].as_str()), (StatusCode::OK, Some("talk --after=7 -- ada")));
        for (what, with) in [
            ("talk", json!({ "agent": "ada", "after": -1 })),
            ("say", json!({ "agent": "ada" })),
            ("answer", json!({ "agent": "ada", "question": "x", "option": -1 })),
        ] {
            assert_eq!(answer(state("/r"), what, with).await.0, StatusCode::BAD_REQUEST, "{what}");
        }
    }

    #[test]
    fn a_new_project_can_go_in_any_folder_there_is() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_str().unwrap();
        assert_eq!(BoardState::folder(&format!(" {dir} ")).ok().as_deref(), Some(dir));
        assert_eq!(BoardState::folder("~").ok(), std::env::var("HOME").ok());
        for bad in ["", "relative", "/no/such/folder", "~nobody"] {
            assert!(BoardState::folder(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn the_flow_socket_gets_the_same_answers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let ask = |what: &'static str, with: Value| answer(state(root), what, with);
        assert_eq!(ask("", Value::Null).await, (StatusCode::OK, json!({ "repos": [{ "root": root }] })));
        let (status, said) = ask("send", json!({ "root": root, "to": "bob", "body": "hi" })).await;
        assert_eq!((status, &said["args"]), (StatusCode::OK, &json!("send -- bob hi")));
        let (status, said) = ask("start", json!({ "root": root, "id": "th-1", "said": "go" })).await;
        assert_eq!((status, &said["error"]), (StatusCode::BAD_REQUEST, &json!("bob is on it already")));
        assert_eq!(ask("card", json!({ "root": "/etc", "id": "th-1" })).await.0, StatusCode::NOT_FOUND);
        assert_eq!(ask("card", json!({ "root": root })).await.0, StatusCode::BAD_REQUEST, "no id");
        for what in ["terminal", "../flow/sessions"] {
            assert_eq!(ask(what, json!({ "agent": "bob" })).await.0, StatusCode::NOT_FOUND, "{what}");
        }
    }

    #[tokio::test]
    async fn a_terminal_shows_types_and_resizes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app("/x")).await });
        let url = format!("ws://{addr}/api/board/terminal?agent=bob&cols=91&rows=17&token=tok");
        let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        ws.send(WsMessage::Text(r#"{"cols":100,"rows":30}"#.into())).await.unwrap();
        ws.send(WsMessage::Binary(b"hello bob\n".to_vec().into())).await.unwrap();
        let mut seen = String::new();
        while !(seen.contains("hello bob") && seen.contains("17 91") | seen.contains("30 100")) {
            let msg = tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect(&seen).unwrap().unwrap();
            seen.push_str(&String::from_utf8_lossy(&msg.into_data()));
        }
    }

    #[tokio::test]
    async fn a_file_from_the_phone_gets_a_path_here() {
        let tmp = tempfile::tempdir().unwrap();
        let mut st = state("/r");
        st.files = tmp.path().into();
        let piece = json!({ "id": "abcdefgh", "name": "a b.txt", "at": 0, "data": "aGk=", "done": true });
        let (status, said) = answer(st.clone(), "attach", piece).await;
        assert_eq!((status, &said), (StatusCode::OK, &json!({ "path": tmp.path().join("abcdefgh/a-b.txt") })));
        let (status, said) = answer(st, "attach", json!({ "id": "../x", "name": "a", "at": 0, "data": "" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(said["error"].is_string(), "{said}");
    }

    /// SMOODEV-4325: the daemon carries what a phone and SmoothFlow Guard say, and nothing else.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_phone_reaches_the_vault_only_as_a_phone() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
        let tmp = tempfile::tempdir().unwrap();
        let mut st = state(tmp.path().to_str().unwrap());
        st.guard = tmp.path().join("app.sock").into();
        let (status, v) = answer(st.clone(), "vault", json!({"do": "questions"})).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{v}");

        let listener = tokio::net::UnixListener::bind(&st.guard).unwrap();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = listener.accept().await {
                let (r, mut w) = c.split();
                let mut line = String::new();
                tokio::io::BufReader::new(r).read_line(&mut line).await.unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let said = if req["params"]["phone"] == "gone" {
                    json!({"error": {"message": "this phone isn't connected to the vault"}})
                } else {
                    json!({"result": {"heard": req["method"], "phone": req["params"]["phone"]}})
                };
                w.write_all(format!("{said}\n").as_bytes()).await.unwrap();
            }
        });
        let (status, v) = answer(st.clone(), "vault", json!({"do": "yes", "phone": "p"})).await;
        assert_eq!((status, v), (StatusCode::OK, json!({"heard": "vault.phone.yes", "phone": "p"})));
        let (status, v) = answer(st.clone(), "vault", json!({"do": "no", "phone": "gone"})).await;
        assert_eq!(
            (status, &v["error"]),
            (StatusCode::BAD_REQUEST, &json!("this phone isn't connected to the vault"))
        );
        for other in ["fill", "../vault.fill", "", "click"] {
            assert_eq!(answer(st.clone(), "vault", json!({"do": other})).await.0, StatusCode::NOT_FOUND, "{other}");
        }
    }

    /// SMOODEV-4324: names to read. Nothing a client sends gets through, so nothing can be answered this way.
    #[cfg(unix)]
    #[tokio::test]
    async fn who_uses_the_mac_is_only_read() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
        let tmp = tempfile::tempdir().unwrap();
        let mut st = state(tmp.path().to_str().unwrap());
        st.guard = tmp.path().join("app.sock").into();
        let (status, v) = answer(st.clone(), "agents", json!({})).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{v}");

        let listener = tokio::net::UnixListener::bind(&st.guard).unwrap();
        let guard = tokio::spawn(async move {
            let mut heard = vec![];
            for said in [
                json!({"result": {"held": false, "work": {"agent": "ivy", "app": "Notes", "pid": 5}, "question": {"id": "x", "agent": "bob", "app": "Mail"}, "text": "secret"}}),
                json!({"result": {"held": true}}),
                json!({"error": {"message": "app is missing"}}),
            ] {
                let (mut c, _) = listener.accept().await.unwrap();
                let (r, mut w) = c.split();
                let mut line = String::new();
                tokio::io::BufReader::new(r).read_line(&mut line).await.unwrap();
                heard.push(serde_json::from_str::<Value>(&line).unwrap());
                w.write_all(format!("{said}\n").as_bytes()).await.unwrap();
            }
            heard
        });
        let (status, v) = answer(st.clone(), "agents", json!({"method": "answer", "do": "stop", "id": "x"})).await;
        assert_eq!(
            (status, v),
            (
                StatusCode::OK,
                json!({"held": false, "work": {"agent": "ivy", "app": "Notes"}, "question": {"agent": "bob", "app": "Mail"}})
            )
        );
        let (_, v) = answer(st.clone(), "agents", Value::Null).await;
        assert_eq!(v, json!({"held": true, "work": null, "question": null}));
        let (status, _) = answer(st.clone(), "agents", Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "a Guard from before this");
        for asked in guard.await.unwrap() {
            assert_eq!(asked, json!({"method": "now", "agent": "phone", "params": {}}));
        }
    }

    #[tokio::test]
    async fn a_phone_says_where_notifications_reach_it() {
        let tmp = tempfile::tempdir().unwrap();
        let mut st = state(tmp.path().to_str().unwrap());
        st.push = tmp.path().into();
        let with = json!({"device": "phone", "token": "a".repeat(64)});
        let (status, v) = answer(st.clone(), "push", with.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no key: {v}");
        std::fs::write(tmp.path().join("AuthKey_X.p8"), "").unwrap();
        assert_eq!(answer(st.clone(), "push", with).await, (StatusCode::OK, json!({"on": true})));
        st.guard = tmp.path().join("nobody").into();
        assert_eq!(st.guard_now().await, Value::Null);
    }
}
