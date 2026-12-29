//! Links in a terminal: finding the one under the mouse, and what a click on it
//! does. The Mac app's `Terminal/TerminalLink.swift`.
//!
//! What a terminal shows is untrusted, and an agent can print anything. So a
//! click opens web and mail addresses and ordinary files, but never starts
//! something: other kinds of address are refused, and a program is only shown in
//! its folder.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Open this address the usual way.
    Web(String),
    /// Open this file or folder with what the person uses for it.
    Open(PathBuf),
    /// Show it in its folder.
    Reveal(PathBuf),
    Refused,
}

/// What the file system says about a path, so that tests need no files.
pub trait Files {
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// Whether opening it would run it.
    fn is_program(&self, path: &Path) -> bool;
}

/// This computer's.
pub struct ThisComputer;

impl Files for ThisComputer {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    #[cfg(unix)]
    fn is_program(&self, path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }

    #[cfg(not(unix))]
    fn is_program(&self, _: &Path) -> bool {
        // There it is the extension that says so.
        false
    }
}

const SCHEMES: [&str; 5] = ["http", "https", "mailto", "ftp", "ssh"];

/// Files one of the three systems runs, or lets change it, when they are
/// opened. A `.py` or `.js` counts: Windows starts them.
const RUNS: &[&str] = &[
    // macOS
    "app",
    "command",
    "tool",
    "terminal",
    "workflow",
    "action",
    "pkg",
    "mpkg",
    "scpt",
    "scptd",
    "prefpane",
    "inetloc",
    "webloc",
    "fileloc",
    // Windows
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "msi",
    "msix",
    "msp",
    "appx",
    "appinstaller",
    "scr",
    "pif",
    "cpl",
    "lnk",
    "url",
    "vbs",
    "vbe",
    "js",
    "jse",
    "ws",
    "wsf",
    "wsh",
    "wsc",
    "sct",
    "hta",
    "reg",
    "inf",
    "chm",
    "hlp",
    "gadget",
    "jar",
    "py",
    "pyw",
    "pyz",
    "application",
    "settingcontent-ms",
    "library-ms",
    "search-ms",
    "iso",
    "vhd",
    "vhdx",
    "msc",
    "diagcab",
    "rdp",
    "xll",
    "ps1xml",
    "psd1",
    "wsb",
    "ppkg",
    "website",
    "mht",
    "mhtml",
    // Linux
    "desktop",
    "appimage",
    "deb",
    "rpm",
    "flatpakref",
    "run",
];

/// The characters an address or a path is made of.
fn is_part(c: char) -> bool {
    !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '│' | '┃' | '·' | '•')
}

/// The address or path around the character `at` of a line, and where it is.
#[must_use]
pub fn around(line: &[char], at: usize) -> Option<(Range<usize>, String)> {
    if !line.get(at).copied().is_some_and(is_part) {
        return None;
    }
    let mut start = line[..at].iter().rposition(|c| !is_part(*c)).map_or(0, |i| i + 1);
    let mut end = line[at..].iter().position(|c| !is_part(*c)).map_or(line.len(), |i| at + i);
    // `see(https://…)`: what is before the address isn't part of it.
    let text: String = line[start..end].iter().collect();
    if let Some(found) = SCHEMES.iter().filter_map(|s| text.find(&format!("{s}:"))).min() {
        let skipped = text[..found].chars().count();
        if start + skipped <= at && !text[..found].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            start += skipped;
        }
    }
    // What a sentence puts around it, from both sides.
    loop {
        let (first, last) = (line.get(start).copied()?, line.get(end.checked_sub(1)?).copied()?);
        if start + 1 >= end {
            break;
        }
        let opened =
            |open: char, close: char| line[start..end].iter().filter(|c| **c == open).count() >= line[start..end].iter().filter(|c| **c == close).count();
        if matches!(first, '(' | '[' | '{' | '=' | ',') {
            start += 1;
        } else if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '…')
            || (last == ')' && !opened('(', ')'))
            || (last == ']' && !opened('[', ']'))
            || (last == '}' && !opened('{', '}'))
        {
            end -= 1;
        } else {
            break;
        }
    }
    if !(start..end).contains(&at) {
        return None;
    }
    let text: String = line[start..end].iter().collect();
    looks_like_one(&text).then_some((start..end, text))
}

/// An address, or something with a folder in it.
fn looks_like_one(text: &str) -> bool {
    if let Some(s) = scheme(text) {
        return text.len() > s.len() + 1;
    }
    let is_path = text.contains('/') || text.contains('\\');
    is_path && text.chars().any(char::is_alphanumeric)
}

/// The kind of address, or `None` for a path. `foo.rs:12` and `C:\x` have a
/// colon and no scheme.
fn scheme(text: &str) -> Option<String> {
    let (head, rest) = text.split_once(':')?;
    let head = head.to_ascii_lowercase();
    let is_word = head.len() > 1 && head.starts_with(|c: char| c.is_ascii_alphabetic()) && head.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    (is_word && (rest.starts_with("//") || SCHEMES.contains(&head.as_str()))).then_some(head)
}

/// What a click on `raw` does. `folder` is where the shell is, for paths that
/// start nowhere, `home` is `~`.
#[must_use]
pub fn resolve(raw: &str, folder: Option<&Path>, home: Option<&Path>, files: &dyn Files) -> Target {
    let text = raw.trim();
    match scheme(text).as_deref() {
        Some("file") => file_url(text).map_or(Target::Refused, |p| file(&p, folder, home, files)),
        Some(s) if SCHEMES.contains(&s) && !text.contains(char::is_control) => Target::Web(text.to_string()),
        Some(_) => Target::Refused,
        None if text.is_empty() => Target::Refused,
        None => file(text, folder, home, files),
    }
}

/// The path of a `file:` address. On Windows one that names another computer has
/// none: looking there would sign in there.
#[must_use]
pub fn file_url(text: &str) -> Option<String> {
    let rest = text.get(5..).filter(|_| text.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")))?;
    let path = match rest.strip_prefix("//") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/')?);
            let is_own =
                |h: &str| h.is_empty() || h.eq_ignore_ascii_case("localhost") || std::env::var("COMPUTERNAME").is_ok_and(|n| n.eq_ignore_ascii_case(h));
            // Elsewhere a shell says its own name here, and the path is only
            // looked for on this computer.
            (!cfg!(windows) || is_own(host)).then_some(path)?
        }
        None => rest,
    };
    let path = urlencoding::decode(path).ok()?.into_owned();
    // `/C:/Users` on Windows.
    let is_drive = path.as_bytes().get(2) == Some(&b':') && path.as_bytes()[1].is_ascii_alphabetic();
    Some(if is_drive { path[1..].to_string() } else { path })
}

/// Whether a path is, or on Windows could be, on another computer or a device:
/// `\\server`, `\\?\`, `\\.\`, `\??\`. Windows takes both separators, also mixed.
fn is_elsewhere(path: &str) -> bool {
    let is_separator = |c: Option<char>| matches!(c, Some('/' | '\\'));
    let mut start = path.chars();
    // No name on Windows has a `?` in it.
    (is_separator(start.next()) && is_separator(start.next())) || (cfg!(windows) && path.contains('?'))
}

fn file(raw: &str, folder: Option<&Path>, home: Option<&Path>, files: &dyn Files) -> Target {
    // `\\server\share`: looking at it alone would send this person's sign-in
    // there, so it isn't even asked whether it exists.
    if is_elsewhere(raw) {
        return Target::Refused;
    }
    let expanded = match (raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if raw == "~" => home.map(Path::to_path_buf).unwrap_or_default(),
        _ => PathBuf::from(raw),
    };
    let path = if expanded.is_absolute() {
        expanded
    } else if let Some(folder) = folder {
        folder.join(expanded)
    } else {
        return Target::Refused;
    };
    // Joining can bring such a path back: an absolute part replaces what is
    // before it, and `folder` is what the shell printed. Tidying can too, so
    // what counts is the path that is asked for. `D:x` is not absolute.
    let mut path = tidy(&path);
    if is_elsewhere(&path.to_string_lossy()) || !path.is_absolute() {
        return Target::Refused;
    }
    if !files.exists(&path) {
        // Compilers print `src/main.rs:12:3`.
        path = PathBuf::from(without_line(&path.to_string_lossy()));
        if !files.exists(&path) {
            return Target::Refused;
        }
    }
    // Windows ignores dots and blanks at the end of a name: `x.exe.` runs.
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let runs = name
        .trim_end_matches(['.', ' '])
        .rsplit_once('.')
        .is_some_and(|(_, ext)| RUNS.contains(&ext) || ext.contains(':'));
    if runs || (!files.is_dir(&path) && files.is_program(&path)) {
        Target::Reveal(path)
    } else {
        Target::Open(path)
    }
}

/// Without `.` and `..`, by the text alone.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `src/main.rs:12:3` → `src/main.rs`.
#[must_use]
pub fn without_line(path: &str) -> &str {
    let mut at = path;
    for _ in 0..2 {
        match at.rsplit_once(':') {
            Some((rest, n)) if !n.is_empty() && !rest.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => at = rest,
            _ => break,
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str, at: &str) -> Option<String> {
        let chars: Vec<char> = line.chars().collect();
        let i = line[..line.find(at).expect("a place in the line")].chars().count();
        let (range, text) = around(&chars, i)?;
        assert_eq!(chars[range].iter().collect::<String>(), text, "the range is the text's");
        Some(text)
    }

    #[test]
    fn a_link_is_found_without_what_a_sentence_puts_around_it() {
        let web = Some("https://smoo.ai/a?b=c#d".to_string());
        assert_eq!(found("see https://smoo.ai/a?b=c#d.", "smoo"), web);
        assert_eq!(found("(https://smoo.ai/a?b=c#d), or", "smoo"), web);
        assert_eq!(found("open(https://smoo.ai/a?b=c#d)", "https"), web);
        assert_eq!(found("\"https://smoo.ai/a?b=c#d\"", "smoo"), web);
        assert_eq!(found("│ https://smoo.ai/a?b=c#d │", "smoo"), web);
        assert_eq!(
            found("https://en.wikipedia.org/wiki/Rust_(language)", "wiki"),
            Some("https://en.wikipedia.org/wiki/Rust_(language)".into())
        );
        assert_eq!(found("mail mailto:a@b.c now", "a@b"), Some("mailto:a@b.c".into()));
        assert_eq!(found("at src/main.rs:12:3: error", "main"), Some("src/main.rs:12:3".into()));
        assert_eq!(found("in ~/dev/x and", "dev"), Some("~/dev/x".into()));
        assert_eq!(found(r"C:\Users\me\x.txt", "Users"), Some(r"C:\Users\me\x.txt".into()));
    }

    #[test]
    fn ordinary_words_are_no_links() {
        for (line, at) in [
            ("hello world", "world"),
            ("main.rs", "main"),
            ("a / b", "/"),
            ("note: this", "note"),
            ("https:", "https"),
        ] {
            assert_eq!(found(line, at), None, "{line}");
        }
        assert_eq!(around(&[], 0), None);
        assert_eq!(around(&['a', ' '], 1), None, "a blank");
        assert_eq!(around(&['.', '.', '.'], 1), None);
        assert_eq!(around(&['(', '('], 0), None);
    }

    /// Paths that exist; a `/` at the end makes a folder, a `*` a program.
    struct Fake(&'static [&'static str]);

    impl Files for Fake {
        fn exists(&self, p: &Path) -> bool {
            self.0.iter().any(|f| Path::new(f.trim_end_matches(['/', '*'])) == p)
        }
        fn is_dir(&self, p: &Path) -> bool {
            self.0.iter().any(|f| f.ends_with('/') && Path::new(f.trim_end_matches('/')) == p)
        }
        fn is_program(&self, p: &Path) -> bool {
            self.0.iter().any(|f| f.ends_with('*') && Path::new(f.trim_end_matches('*')) == p)
        }
    }

    #[cfg(unix)]
    const DISK: Fake = Fake(&[
        "/work/src/main.rs",
        "/work/docs/",
        "/work/run*",
        "/work/Evil.app/",
        "/work/setup.exe",
        "/work/a.desktop",
        "/work/a.py",
        "/home/me/notes.md",
        "/work/odd:7",
    ]);

    #[cfg(unix)]
    fn go(raw: &str) -> Target {
        resolve(raw, Some(Path::new("/work")), Some(Path::new("/home/me")), &DISK)
    }

    #[test]
    #[cfg(unix)]
    fn files_open_and_programs_are_only_shown() {
        let open = |p: &str| Target::Open(p.into());
        let reveal = |p: &str| Target::Reveal(p.into());
        assert_eq!(go("src/main.rs"), open("/work/src/main.rs"));
        assert_eq!(go("./src/../src/main.rs:12:3"), open("/work/src/main.rs"));
        assert_eq!(go("/work/docs"), open("/work/docs"));
        assert_eq!(go("~/notes.md"), open("/home/me/notes.md"));
        assert_eq!(go("odd:7"), open("/work/odd:7"), "a name that ends like a line number");
        assert_eq!(go("file:///work/src/main.rs"), open("/work/src/main.rs"));
        assert_eq!(go("file://localhost/work/src/main%2Ers"), open("/work/src/main.rs"));
        for (raw, at) in [
            ("run", "/work/run"),
            ("Evil.app", "/work/Evil.app"),
            ("setup.exe", "/work/setup.exe"),
            ("a.desktop", "/work/a.desktop"),
            ("a.py", "/work/a.py"),
        ] {
            assert_eq!(go(raw), reveal(at));
        }
        assert_eq!(go("src/gone.rs"), Target::Refused);
        assert_eq!(resolve("src/main.rs", None, None, &DISK), Target::Refused, "nobody knows from where");
    }

    #[test]
    fn other_kinds_of_address_are_refused() {
        let none = Fake(&[]);
        let go = |raw: &str| resolve(raw, None, None, &none);
        assert_eq!(go("https://smoo.ai"), Target::Web("https://smoo.ai".into()));
        assert_eq!(go("mailto:a@b.c"), Target::Web("mailto:a@b.c".into()));
        for bad in [
            "javascript://x",
            "vscode://file/x",
            "ms-msdt:/id",
            "smb://server/share",
            "file://server/share/x",
            r"\\server\share\x.txt",
            "//server/share",
            "https://a\u{7}b",
            "",
        ] {
            assert_eq!(go(bad), Target::Refused, "{bad}");
        }
    }

    /// Fails when anything is looked at.
    struct Never;

    impl Files for Never {
        fn exists(&self, p: &Path) -> bool {
            panic!("looked at {}", p.display())
        }
        fn is_dir(&self, p: &Path) -> bool {
            panic!("looked at {}", p.display())
        }
        fn is_program(&self, p: &Path) -> bool {
            panic!("looked at {}", p.display())
        }
    }

    #[test]
    fn a_path_on_another_computer_is_not_even_looked_at() {
        for raw in [
            r"\\evil\x",
            "//evil/x",
            r"\/evil\x",
            r"/\evil\x",
            "file:////evil/x",
            r"file:///\evil/x",
            "file:///%5Cevil/x",
            r"\\?\UNC\evil\x",
            r"\\.\UNC\evil\x",
            "//?/UNC/evil/x",
        ] {
            assert_eq!(resolve(raw, Some(Path::new("/")), Some(Path::new("/")), &Never), Target::Refused, "{raw}");
        }
    }

    #[test]
    fn a_folder_that_is_not_absolute_is_not_looked_in() {
        assert_eq!(resolve("a/b", Some(Path::new("w")), None, &Never), Target::Refused);
    }

    #[test]
    #[cfg(windows)]
    fn windows_other_computers_are_not_looked_at_after_joining() {
        let (folder, home) = (Path::new(r"C:\w"), Path::new(r"C:\Users\me"));
        for raw in [
            r"~/\\evil\x",
            r"~\\\evil\x",
            r"~/\/evil\x",
            r"~\/\evil\x",
            "~///evil/x",
            r"~/\\?\UNC\evil\x",
            r"~/\\.\UNC\evil\x",
            r"\??\UNC\evil\x",
            r"~/\??\UNC\evil\x",
            r"file:///\??\UNC\evil\x",
            // A drive in the middle replaces what is before it.
            r"a\D:\x",
            r"D:x\y",
        ] {
            assert_eq!(resolve(raw, Some(folder), Some(home), &Never), Target::Refused, "{raw}");
        }
        for folder in [
            r"\\evil\share",
            "//evil/share",
            r"\/evil\share",
            r"/\evil\share",
            r"\\?\UNC\evil\share",
            r"\\.\UNC\evil\share",
            r"\??\UNC\evil\share",
        ] {
            for raw in [r"a\b", "a/b:12", r"\a\b", r"..\..\..\a", "./a"] {
                assert_eq!(resolve(raw, Some(Path::new(folder)), Some(home), &Never), Target::Refused, "{raw} in {folder}");
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn windows_files_open_and_programs_are_only_shown() {
        let disk = Fake(&[r"C:\w\src\a.rs", r"C:\w\setup.msc", r"C:\Users\me\n.md"]);
        let go = |raw: &str| resolve(raw, Some(Path::new(r"C:\w")), Some(Path::new(r"C:\Users\me")), &disk);
        assert_eq!(go(r"src\a.rs:12:3"), Target::Open(r"C:\w\src\a.rs".into()));
        assert_eq!(go("src/a.rs"), Target::Open(r"C:\w\src\a.rs".into()));
        assert_eq!(go("file:///C:/w/src/a.rs"), Target::Open(r"C:\w\src\a.rs".into()));
        assert_eq!(go("~/n.md"), Target::Open(r"C:\Users\me\n.md".into()));
        assert_eq!(go(r"C:\w\setup.msc"), Target::Reveal(r"C:\w\setup.msc".into()));
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_on_another_computer_is_not_looked_in() {
        assert_eq!(resolve("a/b", Some(Path::new(r"\\evil\share")), None, &Never), Target::Refused);
    }

    #[test]
    fn line_numbers_and_drives() {
        assert_eq!(without_line("a.rs:12:3"), "a.rs");
        assert_eq!(without_line("a.rs:12"), "a.rs");
        assert_eq!(without_line("a:b"), "a:b");
        assert_eq!(without_line(":12"), ":12");
        assert_eq!(file_url("file:///C:/Users/me%20too"), Some("C:/Users/me too".into()));
        assert_eq!(file_url("http://x/y"), None);
        assert_eq!(scheme(r"C:\x"), None);
        assert_eq!(scheme("foo.rs:12"), None);
    }
}
