//! `th limits`: how much of each harness's plan is used, and when it resets.
//!
//! Nothing here signs in anywhere or reads a stored token. Each harness is read
//! from what it already gives out:
//!
//! - **Claude Code** puts `rate_limits` in the JSON it hands its status line, so
//!   the Smooth status line records it on the way past ([`record_claude`]).
//! - **Codex** writes `rate_limits` into its session logs after each reply.
//! - **Antigravity** has a command, `agy usage --json`. It asks Google, and it is
//!   not clear that Google allows a tool to poll it, so it runs only when a
//!   person asks (`th limits` in a terminal, or `--refresh`), never on a timer.
//! - **OpenCode** gives out nothing.
//!
//! The numbers are therefore as old as each harness's last reply. Every view says
//! how old, and a window whose reset time has passed is never shown as used.

use std::collections::BTreeMap;
use std::io::{BufRead as _, IsTerminal as _, Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local, Utc};
use clap::Args;
use owo_colors::OwoColorize as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const HARNESSES: [(&str, &str); 4] = [
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("antigravity", "Antigravity"),
    ("opencode", "OpenCode"),
];
/// How much of the end of a Codex log to search. A reply's own output can be long.
const TAIL_BYTES: u64 = 512 * 1024;
const CODEX_FILES: usize = 6;
const SESSIONS_KEPT: usize = 60;
const AGY_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Args, Debug)]
pub struct LimitsArgs {
    #[arg(long)]
    json: bool,
    /// Ask Antigravity for current numbers (a terminal always does)
    #[arg(long)]
    refresh: bool,
    /// Read Claude Code's status line JSON on stdin and print one short line
    #[arg(long, hide = true, conflicts_with_all = ["json", "refresh"])]
    statusline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Set when a harness has separate limits for groups of models.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub minutes: u64,
    pub used_percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Seen {
    /// Unix seconds.
    at: i64,
    windows: Vec<Window>,
    /// What each Claude Code session last reported, and when it changed. An idle
    /// session keeps repeating old numbers, which must not replace newer ones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sessions: BTreeMap<String, (i64, Vec<Window>)>,
}

fn dir() -> PathBuf {
    std::env::var_os("SMOOTH_HOME")
        .filter(|h| !h.is_empty())
        .map_or_else(|| dirs_next::home_dir().unwrap_or_default().join(".smooth"), PathBuf::from)
        .join("limits")
}

fn load(dir: &Path, harness: &str) -> Seen {
    std::fs::read(dir.join(format!("{harness}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(dir: &Path, harness: &str, seen: &Seen) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, seen)?;
    tmp.persist(dir.join(format!("{harness}.json")))?;
    Ok(())
}

// ── Claude Code ────────────────────────────────────────────────────

fn claude_windows(payload: &Value) -> Vec<Window> {
    [("five_hour", 300), ("seven_day", 10_080)]
        .into_iter()
        .filter_map(|(key, minutes)| {
            let w = payload.get("rate_limits")?.get(key)?;
            Some(Window {
                group: String::new(),
                minutes,
                used_percent: w.get("used_percentage")?.as_f64()?,
                resets_at: w.get("resets_at").and_then(Value::as_i64),
            })
        })
        .collect()
}

fn record_claude(dir: &Path, payload: &Value, now: i64) -> Result<()> {
    let windows = claude_windows(payload);
    let Some(session) = payload.get("session_id").and_then(Value::as_str) else {
        return Ok(());
    };
    if windows.is_empty() {
        return Ok(());
    }
    let mut seen = load(dir, "claude-code");
    if seen.sessions.get(session).is_some_and(|(_, last)| *last == windows) {
        return Ok(());
    }
    seen.sessions.insert(session.to_string(), (now, windows.clone()));
    while seen.sessions.len() > SESSIONS_KEPT {
        let Some(oldest) = seen.sessions.iter().min_by_key(|(_, (at, _))| *at).map(|(id, _)| id.clone()) else {
            break;
        };
        seen.sessions.remove(&oldest);
    }
    seen.at = now;
    seen.windows = windows;
    save(dir, "claude-code", &seen)
}

// ── Codex ──────────────────────────────────────────────────────────

/// The newest logs, found by walking `YYYY/MM/DD` from the latest day back.
fn codex_logs(home: &Path) -> Vec<PathBuf> {
    fn newest_first(dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found
    }
    let mut files = Vec::new();
    // A resumed session keeps writing to the log of the day it started, so look
    // at some days further back too.
    for day in newest_first(&home.join("sessions"))
        .iter()
        .flat_map(|y| newest_first(y))
        .flat_map(|m| newest_first(&m))
        .take(14)
    {
        files.extend(newest_first(&day).into_iter().filter(|f| f.extension().is_some_and(|e| e == "jsonl")));
    }
    files.sort_by_cached_key(|f| std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok()));
    files.truncate(CODEX_FILES);
    files
}

fn codex_line(line: &str) -> Option<Seen> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let entry: Value = serde_json::from_str(line).ok()?;
    let at = DateTime::parse_from_rfc3339(entry.get("timestamp")?.as_str()?).ok()?.timestamp();
    let limits = entry.pointer("/payload/rate_limits")?;
    let windows: Vec<Window> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|key| {
            let w = limits.get(key)?;
            Some(Window {
                group: String::new(),
                minutes: w.get("window_minutes")?.as_u64()?,
                used_percent: w.get("used_percent")?.as_f64()?,
                resets_at: w.get("resets_at").and_then(Value::as_i64),
            })
        })
        .collect();
    (!windows.is_empty()).then(|| Seen {
        at,
        windows,
        ..Seen::default()
    })
}

fn codex(home: &Path) -> Option<Seen> {
    codex_logs(home)
        .iter()
        .filter_map(|path| {
            let mut file = std::fs::File::open(path).ok()?;
            let from = file.metadata().ok()?.len().saturating_sub(TAIL_BYTES);
            file.seek(std::io::SeekFrom::Start(from)).ok()?;
            let mut last = None;
            for line in std::io::BufReader::new(file).split(b'\n').map_while(Result::ok) {
                last = codex_line(&String::from_utf8_lossy(&line)).or(last);
            }
            last
        })
        .max_by_key(|s| s.at)
}

fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|h| !h.is_empty())
        .map_or_else(|| dirs_next::home_dir().unwrap_or_default().join(".codex"), PathBuf::from)
}

// ── Antigravity ────────────────────────────────────────────────────

fn agy_windows(out: &Value) -> Vec<Window> {
    let mut found = Vec::new();
    for group in out.pointer("/command/data/groups").and_then(Value::as_array).into_iter().flatten() {
        let name = group.get("name").and_then(Value::as_str).unwrap_or_default();
        for b in group.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            let minutes = match b.get("window").and_then(Value::as_str) {
                Some("5h") => 300,
                Some("daily") => 1440,
                Some("weekly") => 10_080,
                _ => continue,
            };
            let Some(left) = b.get("remaining_fraction").and_then(Value::as_f64) else {
                continue;
            };
            found.push(Window {
                group: name.trim_end_matches(" models").trim_end_matches(" Models").to_string(),
                minutes,
                used_percent: (1.0 - left).clamp(0.0, 1.0) * 100.0,
                resets_at: b
                    .get("reset_time")
                    .and_then(Value::as_str)
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.timestamp()),
            });
        }
    }
    found.sort_by(|a, b| a.group.cmp(&b.group).then(a.minutes.cmp(&b.minutes)));
    found
}

async fn ask_antigravity(dir: &Path, now: i64) -> Result<()> {
    let agy = crate::agent_session::installed(&crate::agent_session::harness_of("antigravity")?)?;
    let run = tokio::process::Command::new(agy)
        .args(["usage", "--json"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(AGY_TIMEOUT, run).await.context("Antigravity didn't answer")??;
    let windows = serde_json::from_slice(&out.stdout).map(|v| agy_windows(&v)).unwrap_or_default();
    anyhow::ensure!(!windows.is_empty(), "Antigravity gave no limits. Is it signed in? Try: agy usage");
    save(
        dir,
        "antigravity",
        &Seen {
            at: now,
            windows,
            ..Seen::default()
        },
    )
}

// ── Showing it ─────────────────────────────────────────────────────

fn window_name(minutes: u64) -> String {
    match minutes {
        1440 => "daily".into(),
        10_080 => "weekly".into(),
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-min"),
    }
}

fn short_name(minutes: u64) -> String {
    match minutes {
        1440 => "day".into(),
        10_080 => "wk".into(),
        m if m % 1440 == 0 => format!("{}d", m / 1440),
        m if m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}m"),
    }
}

fn span(seconds: i64) -> String {
    let m = (seconds.max(0) + 59) / 60;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h{m:02}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d{h}h"),
    }
}

fn as_of(seconds: i64) -> String {
    if seconds < 60 {
        "just now".into()
    } else {
        format!("as of {} ago", span(seconds))
    }
}

/// Used now: a window that has reset since it was reported counts as unused.
fn used_now(w: &Window, now: i64) -> f64 {
    if w.resets_at.is_some_and(|t| t <= now) {
        0.0
    } else {
        w.used_percent
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn percent(used: f64) -> u8 {
    used.clamp(0.0, 100.0).round() as u8
}

fn resets(w: &Window, now: i64) -> String {
    match w.resets_at {
        Some(t) if t <= now => "has reset since".into(),
        Some(t) => {
            let at = DateTime::<Utc>::from_timestamp(t, 0).unwrap_or_default().with_timezone(&Local);
            let format = if t - now < 20 * 3600 { "%-I:%M %p" } else { "%a %-I:%M %p" };
            format!("resets {} (in {})", at.format(format), span(t - now))
        }
        None => String::new(),
    }
}

/// `◷ Claude 5h 42% 2h10m · wk 61% 3d │ Codex …`. Only windows still running, and
/// for a harness with several groups the fullest of each length.
fn statusline(all: &[(&str, Seen)], now: i64) -> String {
    const DIM: &str = "\x1b[2m";
    const RESET: &str = "\x1b[0m";
    let mut parts = Vec::new();
    for (harness, seen) in all {
        let mut fullest: BTreeMap<u64, &Window> = BTreeMap::new();
        for w in seen.windows.iter().filter(|w| w.resets_at.is_some_and(|t| t > now)) {
            let best = fullest.entry(w.minutes).or_insert(w);
            if w.used_percent > best.used_percent {
                *best = w;
            }
        }
        if fullest.is_empty() {
            continue;
        }
        let shown: Vec<String> = fullest
            .values()
            .map(|w| {
                let used = percent(w.used_percent);
                let color = match used {
                    90.. => "\x1b[31m",
                    70..=89 => "\x1b[33m",
                    _ => "",
                };
                let left = span(w.resets_at.unwrap_or(now) - now);
                format!("{DIM}{}{RESET} {color}{used}%{RESET} {DIM}{left}{RESET}", short_name(w.minutes))
            })
            .collect();
        let name = match *harness {
            "claude-code" => "Claude",
            "codex" => "Codex",
            other => HARNESSES.iter().find(|(id, _)| *id == other).map_or(other, |(_, l)| l),
        };
        parts.push(format!("{DIM}{name}{RESET} {}", shown.join(&format!(" {DIM}·{RESET} "))));
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("{DIM}◷{RESET} {}", parts.join(&format!(" {DIM}│{RESET} ")))
}

fn why_empty(harness: &str) -> &'static str {
    match harness {
        "claude-code" => "nothing yet. It appears after a reply, with the Smooth status line on: th doctor --setup-statusline",
        "codex" => "nothing yet. It appears after a reply in Codex",
        "antigravity" => "nothing yet. Run th limits --refresh",
        _ => "doesn't report limits. A ChatGPT sign-in shares that account's Codex limits",
    }
}

fn is_installed(harness: &str) -> bool {
    crate::agent_session::harness_of(harness).is_ok_and(|h| crate::agent_session::installed(&h).is_ok())
}

fn all(dir: &Path) -> Vec<(&'static str, Seen)> {
    HARNESSES
        .iter()
        .map(|(id, _)| {
            let seen = if *id == "codex" {
                codex(&codex_home()).unwrap_or_default()
            } else {
                load(dir, id)
            };
            (*id, seen)
        })
        .collect()
}

fn to_json(all: &[(&'static str, Seen)], now: i64) -> Value {
    let rows: Vec<Value> = all
        .iter()
        .map(|(id, seen)| {
            let label = HARNESSES.iter().find(|(h, _)| h == id).map_or(*id, |(_, l)| l);
            let windows: Vec<Value> = seen
                .windows
                .iter()
                .map(|w| {
                    serde_json::json!({
                        "group": w.group,
                        "name": window_name(w.minutes),
                        "minutes": w.minutes,
                        "used_percent": percent(used_now(w, now)),
                        "resets_at": w.resets_at,
                        "resets": resets(w, now),
                    })
                })
                .collect();
            serde_json::json!({
                "harness": id,
                "label": label,
                "as_of": (!windows.is_empty()).then_some(seen.at),
                "ago": if windows.is_empty() { String::new() } else { as_of(now - seen.at) },
                "note": if windows.is_empty() { why_empty(id) } else { "" },
                "windows": windows,
            })
        })
        .collect();
    Value::Array(rows)
}

fn print(all: &[(&'static str, Seen)], now: i64) {
    for (id, seen) in all {
        let label = HARNESSES.iter().find(|(h, _)| h == id).map_or(*id, |(_, l)| l);
        if seen.windows.is_empty() {
            println!("{}  {}", label.bold(), why_empty(id).dimmed());
            println!();
            continue;
        }
        println!("{}  {}", label.bold(), as_of(now - seen.at).dimmed());
        let mut group = "";
        for w in &seen.windows {
            if w.group != group {
                group = &w.group;
                println!("  {}", group.dimmed());
            }
            let used = percent(used_now(w, now));
            let filled = usize::from(used).div_ceil(5);
            let bar = format!("{}{}", "█".repeat(filled), "░".repeat(20 - filled));
            let bar = match used {
                90.. => bar.red().to_string(),
                70..=89 => bar.yellow().to_string(),
                _ => bar.cyan().to_string(),
            };
            println!("  {:<8} {bar} {used:>3}%  {}", window_name(w.minutes), resets(w, now).dimmed());
        }
        println!();
    }
}

pub async fn cmd(args: LimitsArgs) -> Result<()> {
    let dir = dir();
    let now = Utc::now().timestamp();
    if args.statusline {
        // Runs on every redraw: no errors, no network, nothing when there is
        // nothing to say.
        let mut input = String::new();
        if !std::io::stdin().is_terminal() {
            let _ = std::io::stdin().lock().read_to_string(&mut input);
        }
        if let Ok(payload) = serde_json::from_str(&input) {
            let _ = record_claude(&dir, &payload, now);
        }
        print!("{}", statusline(&all(&dir), now));
        return Ok(());
    }
    let has_person = crate::agent_session::has_person();
    if (args.refresh || (has_person && !args.json)) && is_installed("antigravity") {
        if let Err(e) = ask_antigravity(&dir, now).await {
            eprintln!("{} {e:#}", "!".yellow());
        }
    }
    let shown: Vec<_> = all(&dir)
        .into_iter()
        .filter(|(id, seen)| !seen.windows.is_empty() || is_installed(id))
        .collect();
    if args.json {
        println!("{}", to_json(&shown, now));
    } else {
        print(&shown, now);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_798_080_000;

    fn window(minutes: u64, used: f64, resets_in: i64) -> Window {
        Window {
            group: String::new(),
            minutes,
            used_percent: used,
            resets_at: Some(NOW + resets_in),
        }
    }

    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut in_code = false;
        for c in s.chars() {
            match c {
                '\x1b' => in_code = true,
                'm' if in_code => in_code = false,
                _ if in_code => {}
                c => out.push(c),
            }
        }
        out
    }

    fn payload(session: &str, five: f64, week: f64) -> Value {
        json!({"session_id": session, "rate_limits": {
            "five_hour": {"used_percentage": five, "resets_at": NOW + 7800},
            "seven_day": {"used_percentage": week, "resets_at": NOW + 3 * 86_400},
        }})
    }

    #[test]
    fn an_idle_claude_session_does_not_bring_back_old_numbers() {
        let tmp = tempfile::tempdir().unwrap();
        record_claude(tmp.path(), &payload("idle", 10.0, 60.0), NOW).unwrap();
        record_claude(tmp.path(), &payload("busy", 42.0, 61.0), NOW + 60).unwrap();
        record_claude(tmp.path(), &payload("idle", 10.0, 60.0), NOW + 120).unwrap();
        let seen = load(tmp.path(), "claude-code");
        assert!((seen.windows[0].used_percent - 42.0).abs() < 0.01);
        assert_eq!(seen.at, NOW + 60);
        // The idle session replies again: its numbers are news.
        record_claude(tmp.path(), &payload("idle", 43.0, 61.0), NOW + 180).unwrap();
        assert!((load(tmp.path(), "claude-code").windows[0].used_percent - 43.0).abs() < 0.01);
        // No limits in the payload (an API key, or before the first reply).
        record_claude(tmp.path(), &json!({"session_id": "x"}), NOW + 200).unwrap();
        assert_eq!(load(tmp.path(), "claude-code").at, NOW + 180);
        for i in 0..100 {
            record_claude(tmp.path(), &payload(&format!("s{i}"), f64::from(i), 1.0), NOW + 300 + i64::from(i)).unwrap();
        }
        assert_eq!(load(tmp.path(), "claude-code").sessions.len(), SESSIONS_KEPT);
    }

    #[test]
    fn codex_limits_come_from_the_newest_reply_in_any_log() {
        let tmp = tempfile::tempdir().unwrap();
        let line = |at: &str, used: f64| {
            json!({"timestamp": at, "payload": {"type": "token_count", "rate_limits": {
                "primary": {"used_percent": used, "window_minutes": 300, "resets_at": NOW},
                "secondary": {"used_percent": 22.0, "window_minutes": 10_080, "resets_at": NOW},
            }}})
            .to_string()
        };
        let old = tmp.path().join("sessions/2026/11/30");
        let new = tmp.path().join("sessions/2026/12/24");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        // A resumed session writes the newest reply into an older day's log.
        std::fs::write(
            old.join("a.jsonl"),
            format!("{}\nnot json \"rate_limits\"\n", line("2026-12-24T10:00:00Z", 30.0)),
        )
        .unwrap();
        std::fs::write(
            new.join("b.jsonl"),
            format!("{}\n{}\n", line("2026-12-24T08:00:00Z", 5.0), line("2026-12-24T09:00:00Z", 21.0)),
        )
        .unwrap();
        let seen = codex(tmp.path()).unwrap();
        assert!((seen.windows[0].used_percent - 30.0).abs() < 0.01);
        assert_eq!(seen.windows.iter().map(|w| w.minutes).collect::<Vec<_>>(), [300, 10_080]);
        assert!(codex(&tmp.path().join("missing")).is_none());
        assert!(codex_line(r#"{"timestamp":"2026-12-24T09:00:00Z","payload":{"rate_limits":{"primary":null,"secondary":null}}}"#).is_none());
    }

    #[test]
    fn antigravity_reports_what_is_left_per_group() {
        let out = json!({"command": {"data": {"groups": [
            {"name": "Gemini Models", "buckets": [
                {"window": "weekly", "remaining_fraction": 0.9, "reset_time": "2026-12-31T02:22:45Z"},
                {"window": "5h", "remaining_fraction": 1}, {"window": "new-kind", "remaining_fraction": 0.5}]},
            {"name": "Claude and GPT models", "buckets": [{"window": "5h", "remaining_fraction": 0.25}, {"window": "weekly"}]},
        ]}}});
        let got: Vec<_> = agy_windows(&out).into_iter().map(|w| (w.group, w.minutes, percent(w.used_percent))).collect();
        assert_eq!(
            got,
            [
                ("Claude and GPT".into(), 300, 75),
                ("Gemini".to_string(), 300, 0),
                ("Gemini".into(), 10_080, 10)
            ]
        );
        assert!(agy_windows(&json!({})).is_empty());
    }

    #[test]
    fn the_status_line_shows_running_windows_and_the_fullest_group() {
        let seen = |windows| Seen {
            at: NOW,
            windows,
            ..Seen::default()
        };
        let gemini = Window {
            group: "Gemini".into(),
            ..window(300, 5.0, 60)
        };
        let all = [
            ("claude-code", seen(vec![window(300, 42.4, 7800), window(10_080, 91.0, 3 * 86_400)])),
            ("codex", seen(vec![window(300, 99.0, -5), window(10_080, 22.0, 90_000)])),
            ("antigravity", seen(vec![gemini, window(300, 75.0, 3600)])),
            ("opencode", Seen::default()),
        ];
        let line = statusline(&all, NOW);
        assert_eq!(plain(&line), "◷ Claude 5h 42% 2h10m · wk 91% 3d │ Codex wk 22% 1d1h │ Antigravity 5h 75% 1h");
        assert!(line.contains("\x1b[31m91%") && line.contains("\x1b[33m75%"));
        assert_eq!(statusline(&[("codex", seen(vec![window(300, 99.0, -5)]))], NOW), "");
    }

    #[test]
    fn a_window_that_has_reset_counts_as_unused() {
        let all = [(
            "codex",
            Seen {
                at: NOW - 3 * 3600,
                windows: vec![window(300, 99.0, -5)],
                ..Seen::default()
            },
        )];
        let row = &to_json(&all, NOW)[0];
        assert_eq!(row["windows"][0]["used_percent"], 0);
        assert_eq!(row["windows"][0]["resets"], "has reset since");
        assert_eq!(row["ago"], "as of 3h ago");
        assert_eq!(as_of(5), "just now");
        let empty = to_json(&[("opencode", Seen::default())], NOW);
        assert!(empty[0]["note"].as_str().unwrap().contains("doesn't report"));
    }
}
