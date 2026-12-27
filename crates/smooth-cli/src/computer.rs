//! `th computer` and the `computer_*` tools: use this Mac's apps through SmoothFlow
//! (SMOODEV-4323). macOS gives the permission to an app, so SmoothFlow Guard reads and
//! clicks; this only asks it, over a socket that only this user can open.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use serde_json::{json, Value};

/// Longer than SmoothFlow waits for the person, so that its own words arrive.
const PATIENCE: Duration = Duration::from_secs(110);

#[derive(Subcommand, Debug)]
pub enum ComputerCommands {
    /// Whether SmoothFlow is open and has the permissions it needs
    Status,
    /// The apps that are open, and which of them agents may use
    Apps,
    /// Start an app without bringing it to the front
    Open { app: String },
    /// An app's windows as text, with a ref (a12) for everything that can be clicked or filled
    Snapshot {
        app: String,
        /// Only what matches, with what it is in
        #[arg(long)]
        find: Option<String>,
    },
    /// Click a ref from the last snapshot, or a point in a picture of the window
    Click {
        app: String,
        r#ref: Option<String>,
        #[arg(long, requires = "y")]
        x: Option<f64>,
        #[arg(long, requires = "x")]
        y: Option<f64>,
        #[arg(long, default_value_t = 1)]
        count: u32,
        #[arg(long)]
        right: bool,
    },
    /// Fill a field, or type where the app's cursor is
    Type {
        app: String,
        text: String,
        #[arg(long)]
        r#ref: Option<String>,
        /// Add to what is there instead of replacing it
        #[arg(long)]
        add: bool,
    },
    /// Press a key: Return, Escape, Down, cmd+shift+s
    Key { app: String, key: String },
    /// Scroll by pages; a negative number goes up
    Scroll {
        app: String,
        #[arg(default_value_t = 1.0, allow_hyphen_values = true)]
        pages: f64,
        #[arg(long)]
        r#ref: Option<String>,
    },
    /// Choose from the menu bar: `th computer menu Notes File "New Note"`. A menu alone lists what is in it
    Menu {
        app: String,
        #[arg(required = true)]
        path: Vec<String>,
    },
    /// A picture of the app's window, for what the snapshot can't show
    Screenshot { app: String },
}

fn socket() -> Result<PathBuf> {
    Ok(dirs_next::home_dir().context("no home directory")?.join(".smooth/computer/app.sock"))
}

/// One request to SmoothFlow, in this session's name.
///
/// # Errors
/// SmoothFlow isn't open, or says no: its words are the error.
pub fn request(method: &str, params: &Value) -> Result<Value> {
    request_at(&socket()?, &crate::mail::resolve_handle(), method, params)
}

fn request_at(path: &Path, agent: &str, method: &str, params: &Value) -> Result<Value> {
    let mut stream = UnixStream::connect(path)
        .ok()
        .context("SmoothFlow isn't open, or is too old to use apps for you. Ask your user to open it (and update it: SmoothFlow, Check for Updates).")?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(format!("{}\n", json!({"method": method, "agent": agent, "params": params})).as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .context("SmoothFlow didn't answer in time: it may not have done this. Look before you try again.")?;
    if line.is_empty() {
        bail!("SmoothFlow closed before it answered: it may not have done this. Look before you try again.");
    }
    let answer: Value = serde_json::from_str(&line).context("SmoothFlow answered something unreadable")?;
    if let Some(why) = answer["error"]["message"].as_str() {
        bail!("{why}");
    }
    Ok(answer["result"].clone())
}

/// The answer as text. A picture is a file: its path and its size.
fn text(v: &Value) -> String {
    match (v.as_str(), v["path"].as_str()) {
        (Some(s), _) => s.to_string(),
        (_, Some(path)) => format!(
            "{path}\n{}×{} points. Read the file to see it; a point in it is an x and y to click.",
            v["width"], v["height"]
        ),
        _ => v.to_string(),
    }
}

pub fn ask(method: &str, params: &Value) -> Result<String> {
    Ok(text(&request(method, params)?))
}

/// Do something, then show what the app looks like now: an agent has to see what came of it.
pub fn act(method: &str, params: &Value, snapshot: bool) -> Result<String> {
    let did = ask(method, params)?;
    if !snapshot {
        return Ok(did);
    }
    // Apps redraw a moment later.
    std::thread::sleep(Duration::from_millis(400));
    Ok(match ask("snapshot", &json!({"app": params["app"]})) {
        Ok(now) => format!("{did}\n\n{now}"),
        Err(e) => format!("{did}\n\nNo new snapshot: {e:#}"),
    })
}

fn status() -> Result<String> {
    let s = request("status", &json!({}))?;
    let word = |k: &str| if s[k] == true { "on" } else { "off" };
    let mut out = format!(
        "SmoothFlow is open.\nUse Mac apps: {}\nSee the screen (pictures only): {}",
        word("access"),
        word("screen")
    );
    if s["access"] != true {
        out += "\nTurn it on in SmoothFlow: Settings, Permissions, Use Mac apps.";
    }
    Ok(out)
}

/// # Errors
/// See [`request`].
pub fn dispatch(cmd: ComputerCommands) -> Result<()> {
    let (method, params) = match cmd {
        ComputerCommands::Status => {
            println!("{}", status()?);
            return Ok(());
        }
        ComputerCommands::Apps => ("apps", json!({})),
        ComputerCommands::Open { app } => ("open", json!({"app": app})),
        ComputerCommands::Snapshot { app, find } => ("snapshot", json!({"app": app, "find": find})),
        ComputerCommands::Click {
            app,
            r#ref,
            x,
            y,
            count,
            right,
        } => ("click", json!({"app": app, "ref": r#ref, "x": x, "y": y, "count": count, "right": right})),
        ComputerCommands::Type { app, text, r#ref, add } => ("type", json!({"app": app, "text": text, "ref": r#ref, "add": add})),
        ComputerCommands::Key { app, key } => ("key", json!({"app": app, "key": key})),
        ComputerCommands::Scroll { app, pages, r#ref } => ("scroll", json!({"app": app, "pages": pages, "ref": r#ref})),
        ComputerCommands::Menu { app, path } => ("menu", json!({"app": app, "path": path})),
        ComputerCommands::Screenshot { app } => ("screenshot", json!({"app": app})),
    };
    println!("{}", ask(method, &params)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// Answers one request with `reply` and gives back what it was asked.
    fn answering(reply: &'static str) -> (tempfile::TempDir, PathBuf, std::thread::JoinHandle<Value>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let asked = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(reply.as_bytes()).unwrap();
            serde_json::from_str(&line).unwrap()
        });
        (dir, path, asked)
    }

    #[test]
    fn a_request_names_the_agent_and_brings_the_answer() {
        let (_dir, path, asked) = answering("{\"result\":\"window \\\"Notes\\\"\"}\n");
        let got = request_at(&path, "ivy", "snapshot", &json!({"app": "Notes"})).unwrap();
        assert_eq!(text(&got), "window \"Notes\"");
        assert_eq!(asked.join().unwrap(), json!({"method": "snapshot", "agent": "ivy", "params": {"app": "Notes"}}));
    }

    #[test]
    fn a_no_is_passed_on_in_smoothflows_words() {
        let (_dir, path, _asked) = answering("{\"error\":{\"message\":\"your user doesn't want you to use Mail\"}}\n");
        let e = request_at(&path, "ivy", "click", &json!({"app": "Mail"})).unwrap_err();
        assert_eq!(e.to_string(), "your user doesn't want you to use Mail");
    }

    #[test]
    fn no_answer_is_not_taken_for_done() {
        let (_dir, path, _asked) = answering("");
        let e = request_at(&path, "ivy", "click", &json!({"app": "Notes"})).unwrap_err();
        assert!(e.to_string().contains("may not have done this"), "{e}");
        let e = request_at(Path::new("/nowhere/s"), "ivy", "apps", &json!({})).unwrap_err();
        assert!(e.to_string().contains("SmoothFlow isn't open"), "{e}");
    }

    #[test]
    fn a_picture_is_its_path_and_size() {
        assert!(text(&json!({"path": "/p/a.png", "width": 800, "height": 600})).starts_with("/p/a.png\n800×600 points."));
    }
}
