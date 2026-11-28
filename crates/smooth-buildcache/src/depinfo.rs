//! rustc's dep-info (`.d`) file: the files a compile read and the environment
//! variables it read through `env!` / `option_env!`.

/// What one compile depended on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DepInfo {
    /// Paths as rustc wrote them: absolute, or relative to the compiler's cwd.
    pub files: Vec<String>,
    /// `(variable, value)`; `None` when the compile saw it unset.
    pub env: Vec<(String, Option<String>)>,
}

/// Parse a dep-info file.
///
/// The first rule's prerequisites are the inputs (every rule lists the same
/// ones). `# env-dep:NAME=value` lines carry the tracked environment.
#[must_use]
pub fn parse(text: &str) -> DepInfo {
    let mut info = DepInfo::default();
    let mut seen_rule = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# env-dep:") {
            let (name, value) = rest.split_once('=').map_or((rest, None), |(n, v)| (n, Some(unescape_env(v))));
            info.env.push((unescape_env(name), value));
        } else if !seen_rule && !line.starts_with('#') {
            if let Some((_, deps)) = split_rule(line) {
                seen_rule = true;
                info.files = split_paths(deps);
            }
        }
    }
    info.files.sort();
    info.files.dedup();
    info.env.sort();
    info.env.dedup();
    info
}

/// Split `target: deps` at the first `: ` or trailing `:` that is not escaped.
fn split_rule(line: &str) -> Option<(&str, &str)> {
    let at = line.find(": ").or_else(|| line.strip_suffix(':').map(str::len))?;
    Some((&line[..at], line.get(at + 2..).unwrap_or("")))
}

/// Space-separated paths, with `\ ` an escaped space.
fn split_paths(deps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = deps.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&' ') => {
                current.push(' ');
                chars.next();
            }
            ' ' => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Undo rustc's escaping of env-dep names and values (`\\`, `\n`, `\r`).
fn unescape_env(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_what_rustc_1_98_writes() {
        let text =
            "o/t.d: lib.rs /t/out1/gen.rs\n\no/libt.rlib: lib.rs /t/out1/gen.rs\n\nlib.rs:\n/t/out1/gen.rs:\n\n# env-dep:OUT_DIR=/t/out1\n# env-dep:PROBE_X\n";
        let info = parse(text);
        assert_eq!(info.files, ["/t/out1/gen.rs", "lib.rs"]);
        assert_eq!(info.env, [("OUT_DIR".to_string(), Some("/t/out1".to_string())), ("PROBE_X".to_string(), None)]);
    }

    #[test]
    fn escaped_spaces_and_values() {
        let info = parse("x.d: my\\ dir/a.rs b.rs\n# env-dep:MULTI=one\\ntwo\\\\three\n# env-dep:EMPTY=\n");
        assert_eq!(info.files, ["b.rs", "my dir/a.rs"]);
        assert_eq!(info.env[0], ("EMPTY".to_string(), Some(String::new())));
        assert_eq!(info.env[1], ("MULTI".to_string(), Some("one\ntwo\\three".to_string())));
    }

    #[test]
    fn a_rule_without_prerequisites_and_empty_input() {
        assert_eq!(parse("x.d:\n"), DepInfo::default());
        assert_eq!(parse(""), DepInfo::default());
        assert_eq!(parse("# just a comment\n"), DepInfo::default());
    }
}
