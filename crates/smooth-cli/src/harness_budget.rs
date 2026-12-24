//! `th harness budget` — the context meter and the notes around
//! auto-compaction (SMOODEV-3759, SMOODEV-3891).
//!
//! Hooked on PostToolUse / UserPromptSubmit, it reads the session's context
//! size (Claude Code: the last main-thread assistant `usage` in
//! `transcript_path`) and only ever adds context — it never blocks. The
//! harness auto-compacts at the budget ([`crate::harness_compact`]);
//! `harness.context_budget_warn` says that is near, so the agent checkpoints
//! its pearl first. `--statusline` prints the context segment for the
//! statusline.
//!
//! Every hook path is silent and exits 0 on any failure — a hook never breaks
//! the harness.

use std::fs;
use std::io::{IsTerminal, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::harness_compact::Budgets;

/// How much of the transcript tail the budget meter reads.
const TRANSCRIPT_TAIL_BYTES: u64 = 512 * 1024;

// ── storage ────────────────────────────────────────────────────────

/// `$SMOOTH_HOME` or `~/.smooth`.
fn smooth_dir() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("SMOOTH_HOME").filter(|h| !h.is_empty()) {
        return Ok(PathBuf::from(h));
    }
    Ok(dirs_next::home_dir().context("no home dir")?.join(".smooth"))
}

fn budget_dir() -> Result<PathBuf> {
    Ok(smooth_dir()?.join("handoff").join("budget"))
}

// ── hook payload ───────────────────────────────────────────────────

/// The harness hook payload on stdin, or `Null` for an interactive terminal.
fn read_payload() -> Value {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Value::Null;
    }
    let mut s = String::new();
    let _ = stdin.lock().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or(Value::Null)
}

fn pstr<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn default_format(harness: &str) -> &'static str {
    if matches!(harness, "claude-code" | "claude") {
        "json"
    } else {
        "text"
    }
}

// ── budget ─────────────────────────────────────────────────────────

/// Context size of the latest main-thread assistant turn in a Claude Code
/// transcript (JSONL) — input + cache-creation + cache-read tokens — and the
/// model it ran on (for per-model budgets). Reads only the tail of the file.
/// `None` when nothing usable is found.
#[must_use]
pub fn transcript_context(path: &Path) -> Option<(u64, Option<String>)> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(TRANSCRIPT_TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // partial first line
    }
    lines.iter().rev().find_map(|l| usage_context(l))
}

/// Context tokens (and `model`) from one transcript line, when it is a
/// main-thread assistant message carrying `usage`.
#[must_use]
pub fn usage_context(line: &str) -> Option<(u64, Option<String>)> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("assistant") || v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let msg = v.get("message")?;
    let u = msg.get("usage")?;
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let total = n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens");
    let model = msg
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty() && !m.starts_with('<'))
        .map(str::to_string);
    (total > 0).then_some((total, model))
}

/// Per-session flags, so each nudge fires once per segment (a compaction
/// starts a new segment).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetState {
    #[serde(default)]
    pub warned: bool,
    #[serde(default)]
    pub over_noted: bool,
    /// Largest context seen since a flag was set. A context under half of it
    /// means the session compacted, which re-arms every nudge.
    #[serde(default)]
    pub peak: u64,
}

impl BudgetState {
    const fn flagged(&self) -> bool {
        self.warned || self.over_noted
    }
}

/// What the budget hook says for one event. It only ever adds context —
/// nothing blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Quiet,
    /// Inject as context (PostToolUse / UserPromptSubmit).
    Context(String),
}

fn k(n: u64) -> String {
    format!("{}k", n / 1000)
}

/// A session's lines: who it is and where each one sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits<'a> {
    pub harness: &'a str,
    /// Past this, one note: auto-compaction is near, checkpoint the pearl.
    pub warn: u64,
    /// Where the harness auto-compacts.
    pub hard: u64,
}

/// The budget decision for one hook event. Never blocks; at most one note.
///
/// - **Warn** — once, past `warn`: auto-compaction is near, checkpoint the
///   pearl.
/// - **Over** — once, past `hard` + 10%: the harness should have compacted at
///   `hard` by itself. Its native compaction still comes, so the agent only
///   checkpoints and keeps going.
///
/// A context under half of the flagged peak means the session compacted (or
/// was cleared), so the flags re-arm for the next segment.
#[must_use]
pub fn decide_session(limits: &Limits<'_>, event: &str, tokens: u64, state: &BudgetState) -> (Verdict, BudgetState) {
    let mut next = if state.flagged() && tokens.saturating_mul(2) < state.peak {
        BudgetState::default()
    } else {
        state.clone()
    };
    let verdict = if matches!(event, "PostToolUse" | "UserPromptSubmit") {
        note(limits, tokens, &mut next)
    } else {
        Verdict::Quiet
    };
    if next.flagged() {
        next.peak = next.peak.max(tokens);
    }
    (verdict, next)
}

fn note(limits: &Limits<'_>, tokens: u64, s: &mut BudgetState) -> Verdict {
    let Limits { harness, warn, hard } = *limits;
    if hard > 0 && tokens >= hard + hard / 10 && !s.over_noted {
        s.over_noted = true;
        s.warned = true;
        return Verdict::Context(format!(
            "Context is at {} and this harness has not auto-compacted at the {} budget — it reads the threshold at launch, so this \
             session predates `th harness enable {harness}`; it still auto-compacts near its full window. Keep working: checkpoint \
             the pearl you are on (`th pearls checkpoint <id> --note \"…\" --next \"…\"`) so the handoff survives the compaction. \
             No /clear needed.",
            k(tokens),
            k(hard)
        ));
    }
    if warn > 0 && tokens >= warn && !s.warned {
        s.warned = true;
        return Verdict::Context(format!(
            "Context is at {}; this session auto-compacts at about {} (harness.context_budget). At the next clean stopping point — \
             a commit, green tests, the end of this step — checkpoint the pearl you are on: `th pearls checkpoint <id> --note \"…\" --next \"…\"`. \
             That handoff is re-injected after the compaction, so make `next` concrete. Then keep working; no /clear needed.",
            k(tokens),
            k(hard.max(warn))
        ));
    }
    Verdict::Quiet
}

/// Render a verdict as hook stdout for `event`.
#[must_use]
pub fn verdict_output(v: &Verdict, event: &str, format: &str) -> Option<String> {
    match v {
        Verdict::Quiet => None,
        Verdict::Context(msg) if format == "text" => Some(msg.clone()),
        Verdict::Context(msg) => Some(json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": msg}}).to_string()),
    }
}

/// Context tokens and model from a Claude Code statusline payload:
/// `context_window.current_usage` when present, else the transcript tail.
#[must_use]
pub fn statusline_context(payload: &Value) -> Option<(u64, Option<String>)> {
    let model = payload
        .pointer("/model/id")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    if let Some(u) = payload.pointer("/context_window/current_usage").filter(|u| u.is_object()) {
        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        let total = n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens");
        if total > 0 {
            return Some((total, model));
        }
    }
    let (tokens, seen) = transcript_context(Path::new(pstr(payload, "transcript_path")?))?;
    Some((tokens, model.or(seen)))
}

/// The statusline segment: `◔ 162k/300k 54%`, dim under `warn`, yellow from
/// `warn` (auto-compaction is near), red from `hard` (it is due).
#[must_use]
pub fn statusline_segment(tokens: u64, warn: u64, hard: u64) -> String {
    const DIM: &str = "\x1b[2m";
    const YELLOW: &str = "\x1b[33m";
    const RED: &str = "\x1b[31m";
    const RESET: &str = "\x1b[0m";
    let color = if hard > 0 && tokens >= hard {
        RED
    } else if warn > 0 && tokens >= warn {
        YELLOW
    } else {
        DIM
    };
    if hard == 0 {
        return format!("{color}◔ {}{RESET}", k(tokens));
    }
    let pct = tokens.saturating_mul(100) / hard;
    format!("{color}◔ {}/{} {pct}%{RESET}", k(tokens), k(hard))
}

/// `th harness budget --statusline`: read a statusline payload on stdin and
/// print the context segment (nothing when the size is unknown).
pub fn statusline_cmd(harness: &str) {
    let payload = read_payload();
    let Some((tokens, model)) = statusline_context(&payload) else { return };
    let (hard, warn) = Budgets::from_settings().for_session(harness, model.as_deref());
    print!("{}", statusline_segment(tokens, warn, hard));
}

fn safe_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(80).collect()
}

/// `th harness budget`: the hook entry. Silent unless a note is due; never fails, never blocks.
pub fn budget_cmd(harness: &str, event: Option<String>, tokens: Option<u64>, model: Option<String>, format: Option<String>) {
    let payload = read_payload();
    let event = event.or_else(|| pstr(&payload, "hook_event_name").map(str::to_string));
    let seen = pstr(&payload, "transcript_path").and_then(|p| transcript_context(Path::new(p)));
    let tokens = tokens.or_else(|| seen.as_ref().map(|(n, _)| *n));
    let model = model.or_else(|| seen.and_then(|(_, m)| m));
    let (hard, warn) = Budgets::from_settings().for_session(harness, model.as_deref());
    let Some(event) = event else {
        let off = |n: u64| if n == 0 { "off".into() } else { k(n) };
        println!(
            "warn {} · auto-compact {} · {harness}{} · current {}",
            off(warn),
            off(hard),
            model.as_deref().map(|m| format!(" / {m}")).unwrap_or_default(),
            tokens.map_or_else(|| "unknown (no hook payload)".into(), k)
        );
        return;
    };
    let Some(tokens) = tokens else { return };
    let session = pstr(&payload, "session_id").map(safe_id).filter(|s| !s.is_empty());
    let state_path = session.as_ref().and_then(|s| budget_dir().ok().map(|d| d.join(format!("{s}.json"))));
    let state: BudgetState = state_path
        .as_ref()
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let (verdict, next) = decide_session(&Limits { harness, warn, hard }, &event, tokens, &state);
    if next != state {
        if let Some(p) = &state_path {
            if let Some(dir) = p.parent() {
                let _ = fs::create_dir_all(dir);
            }
            let _ = fs::write(p, serde_json::to_vec(&next).unwrap_or_default());
        }
    }
    let fmt = format.unwrap_or_else(|| default_format(harness).to_string());
    if let Some(out) = verdict_output(&verdict, &event, &fmt) {
        println!("{out}");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn usage_tokens_sums_main_thread_assistant_usage() {
        let l = r#"{"type":"assistant","message":{"usage":{"input_tokens":10,"cache_creation_input_tokens":200,"cache_read_input_tokens":3000,"output_tokens":99}}}"#;
        assert_eq!(usage_context(l).map(|(n, _)| n), Some(3210));
        let side = r#"{"type":"assistant","isSidechain":true,"message":{"usage":{"input_tokens":10}}}"#;
        assert_eq!(usage_context(side).map(|(n, _)| n), None);
        assert_eq!(usage_context(r#"{"type":"user","message":{}}"#).map(|(n, _)| n), None);
        assert_eq!(usage_context("not json").map(|(n, _)| n), None);
        assert_eq!(usage_context(r#"{"type":"assistant","message":{"usage":{}}}"#).map(|(n, _)| n), None);
    }

    #[test]
    fn transcript_context_tokens_reads_latest() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let lines = [
            r#"{"type":"assistant","message":{"usage":{"input_tokens":1,"cache_read_input_tokens":1000}}}"#,
            r#"{"type":"user","message":{"content":"hi"}}"#,
            r#"{"type":"assistant","message":{"usage":{"input_tokens":2,"cache_read_input_tokens":5000}}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"usage":{"input_tokens":9,"cache_read_input_tokens":90000}}}"#,
        ];
        fs::write(&p, lines.join("\n")).unwrap();
        assert_eq!(transcript_context(&p).map(|(n, _)| n), Some(5002));
        assert_eq!(transcript_context(&dir.path().join("missing.jsonl")), None);
    }

    #[test]
    fn transcript_context_tokens_handles_large_file_tail() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.jsonl");
        let filler = format!(r#"{{"type":"user","message":{{"content":"{}"}}}}"#, "y".repeat(1000));
        let mut body = String::new();
        body.push_str(r#"{"type":"assistant","message":{"usage":{"input_tokens":1,"cache_read_input_tokens":7}}}"#);
        body.push('\n');
        for _ in 0..800 {
            body.push_str(&filler);
            body.push('\n');
        }
        body.push_str(r#"{"type":"assistant","message":{"usage":{"input_tokens":4,"cache_read_input_tokens":240000}}}"#);
        fs::write(&p, body).unwrap();
        assert_eq!(transcript_context(&p).map(|(n, _)| n), Some(240_004));
    }

    const LIMITS: Limits<'static> = Limits {
        harness: "claude-code",
        warn: 270_000,
        hard: 300_000,
    };

    fn session(event: &str, tokens: u64, state: &BudgetState) -> (Verdict, BudgetState) {
        decide_session(&LIMITS, event, tokens, state)
    }

    #[test]
    fn quiet_under_every_line() {
        let (v, s) = session("PostToolUse", 200_000, &BudgetState::default());
        assert_eq!(v, Verdict::Quiet);
        assert_eq!(s, BudgetState::default(), "no flag → no peak → no file write");
    }

    #[test]
    fn nothing_ever_blocks() {
        for tokens in [100_000, 280_000, 320_000, 900_000] {
            let (v, s) = session("Stop", tokens, &BudgetState::default());
            assert_eq!(v, Verdict::Quiet, "{tokens}: Stop says nothing");
            assert_eq!(s, BudgetState::default());
        }
    }

    #[test]
    fn warns_once_with_a_checkpoint_not_a_clear() {
        let (v, s) = session("PostToolUse", 275_000, &BudgetState::default());
        let Verdict::Context(m) = v else { panic!("expected a nudge") };
        assert!(
            m.contains("th pearls checkpoint") && m.contains("auto-compacts") && m.contains("no /clear"),
            "{m}"
        );
        assert!(s.warned && s.peak == 275_000);
        assert_eq!(session("PostToolUse", 280_000, &s).0, Verdict::Quiet, "once");
    }

    #[test]
    fn notes_only_past_budget_plus_ten_percent_and_keeps_working() {
        let warned = session("PostToolUse", 275_000, &BudgetState::default()).1;
        assert_eq!(
            session("PostToolUse", 320_000, &warned).0,
            Verdict::Quiet,
            "inside the slack the harness compacts"
        );
        let (v, s) = session("PostToolUse", 335_000, &warned);
        let Verdict::Context(m) = v else {
            panic!("expected a note past budget + 10%")
        };
        assert!(
            m.contains("has not auto-compacted") && m.contains("th harness enable claude-code") && m.contains("Keep working"),
            "{m}"
        );
        assert!(s.over_noted);
        assert_eq!(session("PostToolUse", 345_000, &s).0, Verdict::Quiet, "once");
    }

    #[test]
    fn a_compaction_re_arms_the_nudges() {
        let (_, warned) = session("PostToolUse", 285_000, &BudgetState::default());
        assert!(warned.warned);
        // Compacted to 60k: under half the peak → fresh flags, and nothing to say yet.
        let (v, s) = session("PostToolUse", 60_000, &warned);
        assert_eq!(v, Verdict::Quiet);
        assert_eq!(s, BudgetState::default());
        // Back past the warn line, it warns again.
        assert!(matches!(session("PostToolUse", 275_000, &s).0, Verdict::Context(_)));
        // A dip that is not a compaction keeps the flags.
        let (_, kept) = session("PostToolUse", 200_000, &warned);
        assert!(kept.warned);
    }

    #[test]
    fn verdict_output_shapes() {
        let c: Value = serde_json::from_str(&verdict_output(&Verdict::Context("m".into()), "PostToolUse", "json").unwrap()).unwrap();
        assert_eq!(c["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        assert_eq!(c["hookSpecificOutput"]["additionalContext"], "m");
        assert_eq!(verdict_output(&Verdict::Context("m".into()), "PostToolUse", "text").as_deref(), Some("m"));
        assert!(verdict_output(&Verdict::Quiet, "Stop", "json").is_none());
    }

    #[test]
    fn old_state_files_still_load() {
        let s: BudgetState = serde_json::from_str(r#"{"warned":true,"over_noted":false,"suggested_at":160000,"peak":5}"#).unwrap();
        assert!(s.warned && s.peak == 5);
    }

    #[test]
    fn statusline_reads_the_payload_then_the_transcript() {
        let p = json!({"model": {"id": "claude-opus-5-5"}, "context_window": {"current_usage": {"input_tokens": 10, "cache_read_input_tokens": 161_990}}});
        assert_eq!(statusline_context(&p), Some((162_000, Some("claude-opus-5-5".into()))));
        let dir = tempfile::TempDir::new().unwrap();
        let t = dir.path().join("t.jsonl");
        fs::write(&t, r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":7}}}"#).unwrap();
        let p = json!({"transcript_path": t.to_str().unwrap(), "context_window": {"current_usage": null}});
        assert_eq!(statusline_context(&p), Some((7, Some("claude-sonnet-5-5".into()))));
        assert_eq!(statusline_context(&json!({})), None);
    }

    #[test]
    fn statusline_segment_colors_by_line() {
        let dim = statusline_segment(100_000, 270_000, 300_000);
        assert!(dim.contains("\x1b[2m") && dim.contains("100k/300k 33%"), "{dim:?}");
        assert!(statusline_segment(280_000, 270_000, 300_000).contains("\x1b[33m"));
        assert!(statusline_segment(310_000, 270_000, 300_000).contains("\x1b[31m"));
        let off = statusline_segment(50_000, 0, 0);
        assert!(off.contains("◔ 50k") && !off.contains('%'), "{off:?}");
    }

    #[test]
    fn budget_settings_fall_back_to_registry_defaults() {
        use smooth_policy::settings::{Resolver, SettingsFile};
        let none = Budgets::from_resolver(&Resolver::new(|_| None, SettingsFile::empty()));
        assert_eq!((none.global, none.warn), (300_000, 270_000));
        let env = Budgets::from_resolver(&Resolver::new(
            |k| match k {
                "SMOOTH_CONTEXT_BUDGET" => Some("0".into()),
                "SMOOTH_CONTEXT_BUDGET_WARN" => Some("-5".into()),
                _ => None,
            },
            SettingsFile::empty(),
        ));
        assert_eq!(env.global, 0, "0 disables");
        assert_eq!(env.warn, 0, "negative is disabled");
    }

    #[test]
    fn usage_context_carries_the_model() {
        let l = r#"{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":90}}}"#;
        assert_eq!(usage_context(l), Some((100, Some("claude-opus-5-5".into()))));
        let synthetic = r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":5}}}"#;
        assert_eq!(usage_context(synthetic), Some((5, None)));
        let none = r#"{"type":"assistant","message":{"usage":{"input_tokens":5}}}"#;
        assert_eq!(usage_context(none), Some((5, None)));
    }

    #[test]
    fn safe_id_strips_path_chars() {
        assert_eq!(safe_id("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_id("abc-123_X"), "abc-123_X");
    }
}
