//! What a tab or row calls a session (spec §5).

use crate::session::Session;

/// A title that is only a path — inference titles a session by its directory.
#[must_use]
pub fn looks_like_path(s: &str) -> bool {
    s.starts_with('/') || s.starts_with('~')
}

/// `/a/b/c` → `c`, `~` or `home` → `~`, `/` → `/`; `None` for a blank path.
/// A trailing slash is ignored.
#[must_use]
pub fn folder_name(path: &str, home: &str) -> Option<String> {
    let p = path.trim();
    if p.is_empty() {
        return None;
    }
    let trimmed = p.trim_end_matches('/');
    if p == "~" || (!home.is_empty() && trimmed == home.trim_end_matches('/')) {
        return Some("~".to_string());
    }
    if trimmed.is_empty() {
        return Some("/".to_string());
    }
    Some(trimmed.rsplit('/').next().unwrap_or(trimmed).to_string())
}

/// Split "SMOODEV-12: Fix the login" into its reference, `SMOODEV-12: `, and
/// what the work is.
///
/// The reference is a pearl id or issue key (or several) at
/// the start: before a colon, or a pearl id before a space or dash, or either
/// before a dash in a branch name. It is empty when there is none, or when the
/// title is nothing else.
#[must_use]
pub fn split_reference(title: &str) -> (&str, &str) {
    let is_branch = !title.contains(char::is_whitespace);
    let mut rest = title;
    loop {
        let mut at = rest;
        let after = loop {
            let Some((is_pearl, tail)) = after_reference(at) else { break None };
            if let Some(more) = tail.strip_prefix(',') {
                at = more.trim_start();
            } else if let Some(name) = tail.strip_prefix(':') {
                break Some(name);
            } else if (is_pearl || is_branch) && tail.starts_with('-') {
                break Some(&tail[1..]);
            } else {
                break Some(tail).filter(|t| is_pearl && t.starts_with(char::is_whitespace));
            }
        };
        match after.map(|a| a.trim_start_matches(|c: char| c.is_whitespace() || c == '·')) {
            Some(name) if !name.is_empty() => rest = name,
            _ => return title.split_at(title.len() - rest.len()),
        }
    }
}

/// What follows the pearl id (`true`) or issue key (`false`) `s` starts with.
fn after_reference(s: &str) -> Option<(bool, &str)> {
    let run = |s: &str, is: fn(&char) -> bool| s.chars().take_while(is).count();
    if let Some(id) = s.strip_prefix("th-") {
        let n = run(id, char::is_ascii_hexdigit);
        return (n >= 6).then(|| (true, &id[n..]));
    }
    let n = run(s, |c| c.is_ascii_uppercase() || c.is_ascii_digit());
    let number = s[n..].strip_prefix('-').filter(|_| s.starts_with(|c: char| c.is_ascii_uppercase()))?;
    let n = run(number, char::is_ascii_digit);
    (n > 0).then(|| (false, &number[n..]))
}

/// The tab title. Never a whole path.
///
/// A name someone gave it (`title_pinned`); else a title that isn't just a
/// path, without the reference it starts with: a name says what the work is,
/// and the pearl id is shown beside it as a detail. With neither, an agent has
/// its pearl id, and anything else the folder name (of the path title, or of
/// the worktree, or the project), else the kind.
#[must_use]
pub fn tab_title(s: &Session, home: &str) -> String {
    let t = s.title.trim();
    if s.title_pinned && !t.is_empty() {
        return t.to_string();
    }
    if !t.is_empty() && !looks_like_path(t) {
        return split_reference(t).1.to_string();
    }
    if s.kind != "shell" {
        if let Some(p) = s.pearl_id.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            return p.to_string();
        }
    }
    let dir = if !t.is_empty() {
        t
    } else if !s.worktree.is_empty() {
        &s.worktree
    } else {
        &s.project
    };
    folder_name(dir, home).unwrap_or_else(|| s.kind.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionState;

    fn s(title: &str, pearl: Option<&str>, worktree: &str) -> Session {
        Session {
            title: title.into(),
            pearl_id: pearl.map(Into::into),
            worktree: worktree.into(),
            ..Session::new("x", "claude", SessionState::Idle)
        }
    }

    #[test]
    fn a_tab_is_never_a_whole_path() {
        assert_eq!(tab_title(&s("fix the parser", Some("th-1"), ""), "/Users/me"), "fix the parser");
        assert_eq!(tab_title(&s("fix the parser", Some("  "), ""), "/Users/me"), "fix the parser");
        assert_eq!(tab_title(&s("~/dev/smooai/smooai", None, ""), "/Users/me"), "smooai");
        assert_eq!(tab_title(&s("/", None, ""), "/Users/me"), "/");
        assert_eq!(tab_title(&s("", None, "/Users/me/dev/x/"), "/Users/me"), "x");
        assert_eq!(tab_title(&s("", None, "/Users/me"), "/Users/me"), "~");
        assert_eq!(tab_title(&s("", None, ""), "/Users/me"), "claude", "nothing else: the kind");
    }

    #[test]
    fn a_name_starts_with_the_work_not_its_reference() {
        for (title, reference, name) in [
            ("SMOODEV-12: Fix the login", "SMOODEV-12: ", "Fix the login"),
            ("SMOODEV-4300, SMOODEV-4301: Web app", "SMOODEV-4300, SMOODEV-4301: ", "Web app"),
            ("SMOODEV-1: th-aa788a: Panes", "SMOODEV-1: th-aa788a: ", "Panes"),
            ("th-d3e842 pearls → sqlite", "th-d3e842 ", "pearls → sqlite"),
            ("th-d3e842 · A", "th-d3e842 · ", "A"),
            ("th-d3e842-pearls", "th-d3e842-", "pearls"),
            ("SMOODEV-12-fix-login", "SMOODEV-12-", "fix-login"),
            // Nothing to take away.
            ("Fix: the login", "", "Fix: the login"),
            ("UTF-8 in the parser", "", "UTF-8 in the parser"),
            ("SMOODEV-12:", "", "SMOODEV-12:"),
            ("th-d3e842", "", "th-d3e842"),
            ("th-cache is slow", "", "th-cache is slow"),
            ("", "", ""),
        ] {
            assert_eq!(split_reference(title), (reference, name), "{title}");
        }
        assert_eq!(tab_title(&s("SMOODEV-12: Fix the login", Some("th-1"), ""), "/Users/me"), "Fix the login");
        assert_eq!(
            tab_title(&s("~/dev/x", Some("th-1"), ""), "/Users/me"),
            "th-1",
            "a path says less than the pearl"
        );
    }

    #[test]
    fn a_given_name_wins_and_a_shell_keeps_its_live_name() {
        let pinned = Session {
            title_pinned: true,
            ..s("deploys", Some("th-1"), "/w/x")
        };
        assert_eq!(tab_title(&pinned, "/Users/me"), "deploys");
        let blank = Session {
            title_pinned: true,
            ..s("  ", Some("th-1"), "/w/x")
        };
        assert_eq!(tab_title(&blank, "/Users/me"), "th-1", "a blank pinned name is no name");
        let shell = Session {
            kind: "shell".into(),
            ..s("cargo", Some("th-1"), "/w/x")
        };
        assert_eq!(tab_title(&shell, "/Users/me"), "cargo");
    }
}
