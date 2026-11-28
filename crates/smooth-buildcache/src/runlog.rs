//! The per-build event log: one JSON line per unit, appended by every wrapper
//! process, read back for the summary and `th cargo cache explain`.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Restored from the store.
    Hit,
    /// Compiled (or run) and stored.
    Miss,
    /// Not cacheable: ran untouched.
    Pass,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// `rustc` or `script`.
    pub kind: String,
    /// The crate (or the package, for a build-script run).
    pub name: String,
    pub outcome: Outcome,
    /// Why: `new`, `changed: <file>`, `env: <VAR>`, `incremental`, …
    pub reason: String,
    /// Time this unit took now.
    pub ms: u64,
    /// For a hit: what producing it cost originally.
    #[serde(default)]
    pub saved_ms: u64,
    /// The stored output names its target directory, so only that directory can reuse it.
    #[serde(default)]
    pub bound: bool,
}

/// Append `event` to the log at `path`. Best effort: a build never fails
/// because its log could not be written.
pub fn append(path: &Path, event: &Event) {
    let Ok(mut line) = serde_json::to_vec(event) else { return };
    line.push(b'\n');
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        // One write per line: appends from concurrent wrappers do not interleave.
        let _ = file.write_all(&line);
    }
}

/// Every well-formed event in the log at `path`.
#[must_use]
pub fn read(path: &Path) -> Vec<Event> {
    fs::read_to_string(path)
        .map(|text| text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect())
        .unwrap_or_default()
}

/// Totals over one build's events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub hits: u64,
    pub misses: u64,
    pub passed: u64,
    pub saved_ms: u64,
    pub bound: u64,
}

impl Summary {
    #[must_use]
    pub fn of(events: &[Event]) -> Self {
        let mut s = Self::default();
        for e in events {
            match e.outcome {
                Outcome::Hit => {
                    s.hits += 1;
                    s.saved_ms += e.saved_ms.saturating_sub(e.ms);
                }
                Outcome::Miss => s.misses += 1,
                Outcome::Pass => s.passed += 1,
            }
            s.bound += u64::from(e.bound);
        }
        s
    }

    /// One line for the end of a build; `None` when the wrapper saw nothing.
    #[must_use]
    pub fn line(&self) -> Option<String> {
        if self.hits + self.misses + self.passed == 0 {
            return None;
        }
        let mut line = format!("th cache: {} restored, {} compiled, {} not cacheable", self.hits, self.misses, self.passed);
        if self.saved_ms >= 1000 {
            let _ = write!(line, " · saved ~{}", human_duration(self.saved_ms));
        }
        Some(line)
    }
}

/// `850ms`, `12.3s`, `4m 05s`.
#[must_use]
pub fn human_duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{}.{}s", ms / 1000, (ms % 1000) / 100)
    } else {
        format!("{}m {:02}s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// The table `th cargo cache explain` prints: one line per unit, misses first.
#[must_use]
pub fn explain(events: &[Event], filter: Option<&str>) -> String {
    let mut rows: Vec<&Event> = events.iter().filter(|e| filter.is_none_or(|f| e.name.contains(f))).collect();
    rows.sort_by_key(|e| (matches!(e.outcome, Outcome::Hit), e.kind.clone(), e.name.clone()));
    let mut out = String::new();
    for e in rows {
        let outcome = match e.outcome {
            Outcome::Hit => "hit ",
            Outcome::Miss => "miss",
            Outcome::Pass => "pass",
        };
        let bound = if e.bound { " [bound to this target dir]" } else { "" };
        let _ = writeln!(out, "{outcome}  {:<6} {:<40} {:>8}  {}{bound}", e.kind, e.name, human_duration(e.ms), e.reason);
    }
    if out.is_empty() {
        out.push_str("no matching units in the last build\n");
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn event(name: &str, outcome: Outcome, ms: u64, saved_ms: u64) -> Event {
        Event {
            kind: "rustc".into(),
            name: name.into(),
            outcome,
            reason: "new".into(),
            ms,
            saved_ms,
            bound: false,
        }
    }

    #[test]
    fn append_and_read_round_trip_and_skip_garbage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("run.jsonl");
        assert!(read(&path).is_empty());
        append(&path, &event("serde", Outcome::Hit, 3, 900));
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open")
            .write_all(b"not json\n")
            .expect("write");
        append(&path, &event("syn", Outcome::Miss, 1200, 0));
        let events = read(&path);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].name, "syn");
    }

    #[test]
    fn summary_counts_and_nets_out_restore_time() {
        let events = [
            event("a", Outcome::Hit, 100, 2100),
            event("b", Outcome::Hit, 50, 10),
            event("c", Outcome::Miss, 500, 0),
            event("d", Outcome::Pass, 5, 0),
        ];
        let s = Summary::of(&events);
        assert_eq!((s.hits, s.misses, s.passed, s.saved_ms), (2, 1, 1, 2000));
        assert_eq!(s.line().expect("line"), "th cache: 2 restored, 1 compiled, 1 not cacheable · saved ~2.0s");
        assert_eq!(Summary::default().line(), None);
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(human_duration(850), "850ms");
        assert_eq!(human_duration(12_340), "12.3s");
        assert_eq!(human_duration(245_000), "4m 05s");
    }

    #[test]
    fn explain_lists_misses_first_and_filters() {
        let events = [event("zeta", Outcome::Hit, 1, 1), event("alpha", Outcome::Miss, 1, 0)];
        let table = explain(&events, None);
        assert!(table.find("alpha").expect("alpha") < table.find("zeta").expect("zeta"));
        assert!(!explain(&events, Some("zet")).contains("alpha"));
        assert_eq!(explain(&events, Some("nope")), "no matching units in the last build\n");
    }
}
