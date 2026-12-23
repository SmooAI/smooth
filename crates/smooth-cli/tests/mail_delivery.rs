//! Agent mail reaches the agent without the agent doing anything (SMOODEV-4291).
//! Drives the real `th` binary the way the harness hooks do.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const SESSION: &str = "01a2a112-47e2-79b2-b5bf-25a813da1860";

fn th(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_th"));
    c.args(args)
        .env("SMOOTH_MAIL_DB", dir.join("mail.db"))
        .env("SMOOTH_AGENT_SESSIONS_DIR", dir.join("sessions"))
        .env("HOME", dir)
        .env("SMOOTH_CODEX_BIN", dir.join("no-codex-here"));
    for v in [
        "SMOOTH_AGENT_HANDLE",
        "SMOOTH_AGENT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_SESSION_ID",
        "CODEX_THREAD_ID",
        "CLAUDE_CODE_ENTRYPOINT",
        "SMOOTH_MAIL_WATCH",
    ] {
        c.env_remove(v);
    }
    c
}

fn run(dir: &Path, args: &[&str]) -> String {
    let o = th(dir, args).output().unwrap();
    assert!(o.status.success(), "th {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

/// Start a hook with `event` on stdin, as a harness would.
fn hook(mut cmd: Command, event: &str) -> std::process::Child {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let payload = serde_json::json!({"session_id": SESSION, "cwd": "/tmp", "hook_event_name": event});
    child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
    child
}

/// Wait for a hook that must end by itself.
fn finish(mut child: std::process::Child) -> Output {
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            panic!("the hook never returned");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

fn unread(dir: &Path) -> String {
    run(dir, &["msg", "unread-count", "--agent", "me"]).trim().to_string()
}

fn claude_session() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("sessions")).unwrap();
    std::fs::write(tmp.path().join("sessions").join(SESSION), "me").unwrap();
    run(tmp.path(), &["agent", "register", "--name", "me", "--harness", "claude-code"]);
    tmp
}

#[test]
fn a_waiting_claude_session_is_woken_with_the_text_then_marked_read() {
    let tmp = claude_session();
    let d = tmp.path();
    let waiting = hook(th(d, &["msg", "hook", "claude-code"]), "SessionStart");
    std::thread::sleep(Duration::from_millis(500));
    run(d, &["msg", "send", "th:me", "the token is ready", "--from", "fix-auth"]);

    let out = finish(waiting);
    let text = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(2), "exit 2 is what wakes Claude Code: {text}");
    assert!(text.contains("the token is ready") && text.contains("fix-auth"), "{text}");
    assert_eq!(unread(d), "1", "not read until the session is seen working again");

    // A restart proves nothing was seen, so the same mail comes back.
    let again = finish(hook(th(d, &["msg", "hook", "claude-code"]), "SessionStart"));
    assert_eq!(again.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&again.stderr).contains("the token is ready"));

    // The next hook of a working session marks it read, then waits for more.
    let mut next = hook(th(d, &["msg", "hook", "claude-code"]), "PostToolUse");
    let started = Instant::now();
    while unread(d) != "0" {
        assert!(started.elapsed() < Duration::from_secs(20), "never marked read");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(next.try_wait().unwrap().is_none(), "keeps waiting");
    // One waiter per session: a second one leaves at once, without waking it.
    let second = finish(hook(th(d, &["msg", "hook", "claude-code"]), "Stop"));
    assert_eq!(second.status.code(), Some(0));
    next.kill().unwrap();
    next.wait().unwrap();
}

#[test]
fn delivery_can_be_turned_off_and_skips_headless_claude() {
    let tmp = claude_session();
    let d = tmp.path();
    run(d, &["msg", "send", "me", "hi", "--from", "fix-auth"]);
    for (var, value) in [("SMOOTH_MAIL_WATCH", "0"), ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli")] {
        let mut c = th(d, &["msg", "hook", "claude-code"]);
        c.env(var, value);
        let out = finish(hook(c, "SessionStart"));
        assert_eq!(out.status.code(), Some(0), "{var}");
        assert!(out.stderr.is_empty(), "{var}");
    }
    assert_eq!(unread(d), "1");
}

#[test]
fn a_codex_session_registers_itself_and_picks_up_missed_mail_once() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let start = finish(hook(th(d, &["msg", "hook", "codex"]), "SessionStart"));
    let v: serde_json::Value = serde_json::from_slice(&start.stdout).unwrap();
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("cx-tmp-1860"), "{v}");

    let sent = run(d, &["msg", "send", "cx-tmp-1860", "main is green", "--from", "fix-auth"]);
    assert!(!sent.contains("(delivered)"), "codex is missing, so it must not claim delivery: {sent}");
    let got = finish(hook(th(d, &["msg", "hook", "codex"]), "PostToolUse"));
    let v: serde_json::Value = serde_json::from_slice(&got.stdout).unwrap();
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("main is green"), "{v}");
    assert_eq!(v["systemMessage"], "✉ 1 agent message from fix-auth");
    let twice = finish(hook(th(d, &["msg", "hook", "codex"]), "PostToolUse"));
    assert!(twice.stdout.is_empty(), "delivered once only");
}

#[cfg(unix)]
#[test]
fn mail_is_pushed_into_an_idle_codex_session() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    finish(hook(th(d, &["msg", "hook", "codex"]), "SessionStart"));
    let fake = d.join("codex");
    std::fs::write(&fake, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", d.join("args").display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = th(d, &["msg", "send", "cx-tmp-1860", "$(touch pwned) hello", "--from", "fix-auth"])
        .env("SMOOTH_CODEX_BIN", &fake)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("(delivered)"));
    let args = std::fs::read_to_string(d.join("args")).unwrap();
    assert!(args.starts_with(&format!("queue\n--thread\n{SESSION}\n--message\n")), "{args}");
    assert!(args.contains("$(touch pwned) hello"), "passed as one argument, never through a shell");
    assert!(args.contains("not by your user"), "Codex shows this as the user's own words");
    let n = run(d, &["msg", "unread-count", "--agent", "cx-tmp-1860"]);
    assert_eq!(n.trim(), "0");
}

#[test]
fn a_message_to_nobody_is_refused() {
    let tmp = claude_session();
    let o = th(tmp.path(), &["msg", "send", "mee", "hi", "--from", "fix-auth"]).output().unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(err.contains("nothing was sent") && err.contains("me"), "{err}");
}
