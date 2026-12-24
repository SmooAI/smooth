//! `th mcp install --harness …` — register `th mcp serve` with a coding harness.
//!
//! Pearl th-2f33b6. All three harnesses we drive get the SAME stdio server
//! (`th mcp serve`), which is the whole point: Claude Code, Codex and OpenCode
//! sessions on one machine then share one agent mailbox and one pearl store,
//! because they are all talking to the same binary.
//!
//! Each harness stores it differently, so there is one writer per format:
//!
//! | Harness | File | Shape |
//! |---|---|---|
//! | claude-code | `~/.claude.json` | `mcpServers.smooth = {type:"stdio", command, args}` |
//! | codex | `~/.codex/config.toml` | `[mcp_servers.smooth]` |
//! | opencode | `~/.config/opencode/opencode.json` | `mcp.smooth = {type:"local", command:[…]}` |
//! | cursor | `~/.cursor/mcp.json` | same shape as claude-code (`mcpServers.smooth`) |
//! | antigravity | `~/.gemini/config/mcp_config.json` | same shape as claude-code (`mcpServers.smooth`) |
//! | claude-desktop | `claude_desktop_config.json` (per OS, see [`claude_desktop_config`]) | `mcpServers.smooth = {command, args}`, command absolute |
//!
//! Every writer is **idempotent and preserving**: an existing `smooth` entry
//! with the right command is left alone, an entry pointing somewhere else is
//! updated, and everything else in the file survives untouched. The JSON writers
//! keep key order (serde_json's `preserve_order`) and the TOML writer edits the
//! document in place (`toml_edit`) so comments and layout survive — these are
//! user-owned files, and a config editor that reformats them is one users stop
//! trusting.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// The server name we register under, in every harness.
pub const SERVER_NAME: &str = "smooth";
/// The command every harness spawns.
const COMMAND: &str = "th";
const ARGS: [&str; 2] = ["mcp", "serve"];

/// One stdio MCP server, harness-agnostic. `th pkg` (th-55b2c7) renders a
/// package's `.mcp.json` entries through the same writers `th mcp install`
/// uses for `smooth`, so the preserving behaviour is shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// Extra environment for the server process (`env` in every harness).
    pub env: Vec<(String, String)>,
}

impl McpServer {
    /// `th mcp serve` — the server every harness gets.
    #[must_use]
    pub fn smooth() -> Self {
        Self {
            name: SERVER_NAME.to_string(),
            command: COMMAND.to_string(),
            args: ARGS.iter().map(ToString::to_string).collect(),
            env: Vec::new(),
        }
    }

    fn env_json(&self) -> Option<serde_json::Value> {
        (!self.env.is_empty()).then(|| serde_json::Value::Object(self.env.iter().map(|(k, v)| (k.clone(), serde_json::json!(v))).collect()))
    }
}

/// A harness `th mcp install` knows how to write to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    ClaudeCode,
    Codex,
    OpenCode,
    /// Cursor (th-55b2c7 M1): no plugin system, so `th pkg` renders rules
    /// (`~/.cursor/rules/<pkg>/*.mdc`) and MCP (`~/.cursor/mcp.json`).
    Cursor,
    /// Antigravity CLI (`agy`), Google's successor to Gemini CLI. The App reads
    /// the same `~/.gemini/config/`.
    Antigravity,
}

impl Harness {
    /// Every harness, in install order.
    pub const ALL: [Self; 5] = [Self::ClaudeCode, Self::Codex, Self::OpenCode, Self::Cursor, Self::Antigravity];

    /// The CLI spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::Antigravity => "antigravity",
        }
    }

    /// Parse a `--harness` value. `all` is handled by the caller.
    ///
    /// # Errors
    /// Returns an error naming the valid values for anything else.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude-code" | "claude" | "claudecode" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "opencode" => Ok(Self::OpenCode),
            "cursor" => Ok(Self::Cursor),
            "antigravity" | "agy" => Ok(Self::Antigravity),
            other => bail!("unknown harness '{other}' (expected claude-code|codex|opencode|cursor|antigravity|all)"),
        }
    }

    /// Config file this harness keeps user-scoped MCP servers in, under `home`.
    #[must_use]
    pub fn config_path(self, home: &Path) -> PathBuf {
        match self {
            Self::ClaudeCode => home.join(".claude.json"),
            Self::Codex => home.join(".codex").join("config.toml"),
            Self::OpenCode => home.join(".config").join("opencode").join("opencode.json"),
            Self::Cursor => home.join(".cursor").join("mcp.json"),
            Self::Antigravity => home.join(".gemini").join("config").join("mcp_config.json"),
        }
    }

    /// The directory whose existence means "this harness is installed here".
    ///
    /// Deliberately the parent *directory*, not the config file: a harness that
    /// has run but never been configured has the directory and no file yet, and
    /// we do want to write for it. Claude Code is the exception — it keeps its
    /// state in `~/.claude.json` directly, so its own `~/.claude` dir is the
    /// marker.
    #[must_use]
    pub fn marker_dir(self, home: &Path) -> PathBuf {
        match self {
            Self::ClaudeCode => home.join(".claude"),
            Self::Codex => home.join(".codex"),
            Self::OpenCode => home.join(".config").join("opencode"),
            Self::Cursor => home.join(".cursor"),
            // `~/.gemini` alone may be a leftover Gemini CLI.
            Self::Antigravity => home.join(".gemini").join("antigravity-cli"),
        }
    }
}

impl std::fmt::Display for Harness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What happened to one harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The entry was missing and we wrote it.
    Added,
    /// An entry was already there, pointing at `th mcp serve`. Untouched.
    AlreadyPresent,
    /// An entry was there but pointed elsewhere; we repointed it.
    Updated,
    /// The harness isn't installed here (no config dir) — nothing written.
    NotInstalled,
}

impl Outcome {
    #[must_use]
    pub const fn wrote(&self) -> bool {
        matches!(self, Self::Added | Self::Updated)
    }
}

/// Install into one harness, rooted at `home`. `dry_run` computes the outcome
/// and prints the would-be file content without writing.
///
/// # Errors
/// Returns an error if the existing config can't be read or parsed, or the
/// write fails.
pub fn install_into(harness: Harness, home: &Path, dry_run: bool) -> Result<Outcome> {
    install_server_into(harness, home, &McpServer::smooth(), dry_run)
}

/// Install an arbitrary stdio server into one harness. Same preserving
/// guarantees as [`install_into`].
///
/// # Errors
/// Returns an error if the existing config can't be read or parsed, or the
/// write fails.
pub fn install_server_into(harness: Harness, home: &Path, server: &McpServer, dry_run: bool) -> Result<Outcome> {
    if !harness.marker_dir(home).is_dir() {
        return Ok(Outcome::NotInstalled);
    }
    let path = harness.config_path(home);
    let (outcome, rendered) = match harness {
        Harness::ClaudeCode | Harness::Cursor | Harness::Antigravity => render_claude_code(&path, server)?,
        Harness::Codex => render_codex(&path, server)?,
        Harness::OpenCode => render_opencode(&path, server)?,
    };
    if outcome.wrote() && !dry_run {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        std::fs::write(&path, rendered).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(outcome)
}

// ── Claude Desktop (th-1efb59) ─────────────────────────────────────────────
//
// Not a [`Harness`]: that enum is the coding agents `th pkg` and `th harness
// enable` render plugins, rules and skills for. Claude Desktop only takes MCP
// servers, so it gets its own installer for `th mcp install --harness
// claude-desktop`.

/// Claude Desktop's config file under `home`, for this OS: macOS
/// `~/Library/Application Support/Claude`, Windows `%APPDATA%\Claude`
/// (`~/AppData/Roaming` when unset), else `~/.config/Claude`.
#[must_use]
pub fn claude_desktop_config(home: &Path) -> PathBuf {
    claude_desktop_dir(home).join("claude_desktop_config.json")
}

fn claude_desktop_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("Claude")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA")
            .filter(|a| !a.is_empty())
            .map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
            .join("Claude")
    } else {
        home.join(".config").join("Claude")
    }
}

/// `th mcp serve` as Claude Desktop must launch it. The app is started from
/// Finder / the Start menu with a minimal `PATH`, so a bare `th` would not
/// resolve: name the binary running this install.
#[must_use]
pub fn smooth_for_claude_desktop() -> McpServer {
    let mut server = McpServer::smooth();
    if let Ok(exe) = std::env::current_exe() {
        server.command = exe.to_string_lossy().into_owned();
    }
    server
}

/// Register `server` in Claude Desktop, preserving everything else in the
/// file. [`Outcome::NotInstalled`] when Claude Desktop's config directory is
/// missing.
///
/// # Errors
/// When the config exists but can't be parsed, or the write fails.
pub fn install_claude_desktop(home: &Path, server: &McpServer, dry_run: bool) -> Result<Outcome> {
    if !claude_desktop_dir(home).is_dir() {
        return Ok(Outcome::NotInstalled);
    }
    let path = claude_desktop_config(home);
    let mut doc = load_json(&path)?;
    let mut entry = serde_json::json!({ "command": server.command, "args": server.args });
    if let Some(env) = server.env_json() {
        entry["env"] = env;
    }
    let root = doc.as_object_mut().ok_or_else(|| anyhow::anyhow!("{} is not a JSON object", path.display()))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("`mcpServers` in {} is not an object", path.display()))?;
    let outcome = classify(servers.get(&server.name), &entry);
    if outcome.wrote() {
        merge_entry(servers, &server.name, entry);
        if !dry_run {
            std::fs::write(&path, format!("{}\n", serde_json::to_string_pretty(&doc)?)).with_context(|| format!("write {}", path.display()))?;
        }
    }
    Ok(outcome)
}

/// Read a JSON config, tolerating a missing file (empty object) but never a
/// malformed one — silently replacing a config we failed to parse would eat
/// whatever else the user had in it.
fn load_json(path: &Path) -> Result<serde_json::Value> {
    if !path.exists() {
        return Ok(serde_json::json!({}));
    }
    let raw = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    if raw.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(&raw).with_context(|| format!("parse {} as JSON — fix or move it, then re-run", path.display()))
}

/// `~/.claude.json` (and Cursor's `~/.cursor/mcp.json`, same shape) →
/// top-level `mcpServers.smooth`.
fn render_claude_code(path: &Path, server: &McpServer) -> Result<(Outcome, String)> {
    let mut doc = load_json(path)?;
    let mut entry = serde_json::json!({
        "type": "stdio",
        "command": server.command,
        "args": server.args,
    });
    if let Some(env) = server.env_json() {
        entry["env"] = env;
    }
    let root = doc.as_object_mut().ok_or_else(|| anyhow::anyhow!("{} is not a JSON object", path.display()))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("`mcpServers` in {} is not an object", path.display()))?;

    let outcome = classify(servers.get(&server.name), &entry);
    if outcome.wrote() {
        merge_entry(servers, &server.name, entry);
    }
    Ok((outcome, format!("{}\n", serde_json::to_string_pretty(&doc)?)))
}

/// Write our keys into the `smooth` entry, leaving any key the user added
/// (`env`, `timeout`, …) in place. Replacing the whole object would silently
/// revert their customisation every time this ran.
fn merge_entry(servers: &mut serde_json::Map<String, serde_json::Value>, name: &str, entry: serde_json::Value) {
    let Some(ours) = entry.as_object() else { return };
    match servers.get_mut(name).and_then(serde_json::Value::as_object_mut) {
        Some(existing) => {
            for (k, v) in ours {
                existing.insert(k.clone(), v.clone());
            }
        }
        None => {
            servers.insert(name.to_string(), entry);
        }
    }
}

/// `~/.config/opencode/opencode.json` → `mcp.smooth` (a `local` server).
fn render_opencode(path: &Path, server: &McpServer) -> Result<(Outcome, String)> {
    let mut doc = load_json(path)?;
    // OpenCode takes the command as ONE argv array, not command + args.
    let argv: Vec<&str> = std::iter::once(server.command.as_str()).chain(server.args.iter().map(String::as_str)).collect();
    let mut entry = serde_json::json!({
        "type": "local",
        "command": argv,
        "enabled": true,
    });
    if let Some(env) = server.env_json() {
        entry["environment"] = env;
    }
    let root = doc.as_object_mut().ok_or_else(|| anyhow::anyhow!("{} is not a JSON object", path.display()))?;
    root.entry("$schema").or_insert_with(|| serde_json::json!("https://opencode.ai/config.json"));
    let servers = root
        .entry("mcp")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("`mcp` in {} is not an object", path.display()))?;

    let outcome = classify(servers.get(&server.name), &entry);
    if outcome.wrote() {
        merge_entry(servers, &server.name, entry);
    }
    Ok((outcome, format!("{}\n", serde_json::to_string_pretty(&doc)?)))
}

/// Is the existing entry already ours?
///
/// Compares only the fields we own, so a user who added `env` or `timeout`
/// alongside our command keeps them instead of having them silently reverted.
fn classify(existing: Option<&serde_json::Value>, desired: &serde_json::Value) -> Outcome {
    let Some(cur) = existing else { return Outcome::Added };
    let same = desired.as_object().is_some_and(|d| d.iter().all(|(k, v)| cur.get(k) == Some(v)));
    if same {
        Outcome::AlreadyPresent
    } else {
        Outcome::Updated
    }
}

/// `~/.codex/config.toml` → `[mcp_servers.smooth]`, edited in place so the
/// user's comments, key order and formatting survive.
fn render_codex(path: &Path, server: &McpServer) -> Result<(Outcome, String)> {
    let raw = if path.exists() {
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?
    } else {
        String::new()
    };
    let mut doc: toml_edit::DocumentMut = raw
        .parse()
        .with_context(|| format!("parse {} as TOML — fix or move it, then re-run", path.display()))?;

    let existing = doc.get("mcp_servers").and_then(|t| t.get(&server.name));
    let matches = existing.is_some_and(|e| {
        e.get("command").and_then(|c| c.as_str()) == Some(server.command.as_str())
            && e.get("args")
                .and_then(|a| a.as_array())
                .is_some_and(|a| a.iter().filter_map(toml_edit::Value::as_str).eq(server.args.iter().map(String::as_str)))
            && server
                .env
                .iter()
                .all(|(k, v)| e.get("env").and_then(|t| t.get(k)).and_then(|x| x.as_str()) == Some(v))
    });
    if matches {
        return Ok((Outcome::AlreadyPresent, raw));
    }
    let outcome = if existing.is_some() { Outcome::Updated } else { Outcome::Added };

    let servers = doc["mcp_servers"].or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    // `[mcp_servers]` itself carries no keys — render it implicitly so the file
    // shows `[mcp_servers.smooth]` and nothing else.
    if let Some(t) = servers.as_table_mut() {
        t.set_implicit(true);
    }
    let mut args = toml_edit::Array::new();
    for a in &server.args {
        args.push(a.as_str());
    }
    let entry = &mut doc["mcp_servers"][server.name.as_str()];
    // Indexing alone would materialise an inline `smooth = { … }`; Codex reads
    // either, but a standard `[mcp_servers.smooth]` header is what its own docs
    // and every other tool write, so hand-editing later isn't a surprise.
    if !entry.is_table() {
        *entry = toml_edit::Item::Table(toml_edit::Table::new());
    }
    entry["command"] = toml_edit::value(server.command.as_str());
    entry["args"] = toml_edit::value(args);
    if !server.env.is_empty() {
        let mut env = toml_edit::InlineTable::new();
        for (k, v) in &server.env {
            env.insert(k, v.as_str().into());
        }
        entry["env"] = toml_edit::value(env);
    }
    Ok((outcome, doc.to_string()))
}

/// Remove a server entry from a harness config. Preserving edits only — same
/// guarantees as the installers. Returns whether an entry was removed.
///
/// # Errors
/// Returns an error if the config exists but can't be parsed or written.
pub fn remove_server(harness: Harness, home: &Path, name: &str) -> Result<bool> {
    let path = harness.config_path(home);
    if !path.exists() {
        return Ok(false);
    }
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    match harness {
        Harness::Codex => {
            let mut doc: toml_edit::DocumentMut = raw.parse().with_context(|| format!("parse {}", path.display()))?;
            let removed = doc
                .get_mut("mcp_servers")
                .and_then(toml_edit::Item::as_table_mut)
                .is_some_and(|t| t.remove(name).is_some());
            if removed {
                std::fs::write(&path, doc.to_string())?;
            }
            Ok(removed)
        }
        Harness::ClaudeCode | Harness::OpenCode | Harness::Cursor | Harness::Antigravity => {
            if raw.trim().is_empty() {
                return Ok(false);
            }
            let mut doc: serde_json::Value = serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
            let key = if harness == Harness::OpenCode { "mcp" } else { "mcpServers" };
            let removed = doc
                .get_mut(key)
                .and_then(serde_json::Value::as_object_mut)
                .is_some_and(|m| m.remove(name).is_some());
            if removed {
                std::fs::write(&path, format!("{}\n", serde_json::to_string_pretty(&doc)?))?;
            }
            Ok(removed)
        }
    }
}

/// The home directory `th mcp install` writes under. `$SMOOTH_HARNESS_HOME`
/// overrides it (tests, and anyone with a non-standard layout).
///
/// # Errors
/// Returns an error if no home directory can be resolved.
pub fn harness_home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("SMOOTH_HARNESS_HOME") {
        if !h.is_empty() {
            return Ok(PathBuf::from(h));
        }
    }
    dirs_next::home_dir().context("no home directory — set $SMOOTH_HARNESS_HOME")
}

#[cfg(test)]
mod tests {

    /// th-1efb59: Claude Desktop gets `th mcp serve` by absolute path, and
    /// the rest of its config survives.
    #[test]
    fn claude_desktop_install_is_preserving_and_idempotent() {
        let tmp = tempfile::tempdir().unwrap();
        let server = McpServer {
            command: "/opt/th/bin/th".to_string(),
            ..McpServer::smooth()
        };
        assert_eq!(
            install_claude_desktop(tmp.path(), &server, false).unwrap(),
            Outcome::NotInstalled,
            "no Claude Desktop here"
        );

        let path = claude_desktop_config(tmp.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"globalShortcut":"Alt+Space","mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        assert_eq!(install_claude_desktop(tmp.path(), &server, true).unwrap(), Outcome::Added);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("smooth"), "a dry run writes nothing");

        assert_eq!(install_claude_desktop(tmp.path(), &server, false).unwrap(), Outcome::Added);
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["mcpServers"]["smooth"]["command"], "/opt/th/bin/th");
        assert_eq!(doc["mcpServers"]["smooth"]["args"], serde_json::json!(["mcp", "serve"]));
        assert!(doc["mcpServers"]["smooth"].get("type").is_none(), "Desktop's schema has no type");
        assert_eq!(doc["mcpServers"]["other"]["command"], "x");
        assert_eq!(doc["globalShortcut"], "Alt+Space");
        assert_eq!(install_claude_desktop(tmp.path(), &server, false).unwrap(), Outcome::AlreadyPresent);
        let moved = McpServer {
            command: "/new/th".to_string(),
            ..McpServer::smooth()
        };
        assert_eq!(install_claude_desktop(tmp.path(), &moved, false).unwrap(), Outcome::Updated);
    }

    use super::*;
    use tempfile::TempDir;

    /// A home with all three harnesses "installed" (their marker dirs exist).
    fn home() -> TempDir {
        let tmp = TempDir::new().unwrap();
        for h in Harness::ALL {
            std::fs::create_dir_all(h.marker_dir(tmp.path())).unwrap();
        }
        tmp
    }

    fn read(h: Harness, home: &Path) -> String {
        std::fs::read_to_string(h.config_path(home)).unwrap()
    }

    fn json_at(h: Harness, home: &Path) -> serde_json::Value {
        serde_json::from_str(&read(h, home)).unwrap()
    }

    #[test]
    fn harness_parses_its_spellings_and_rejects_junk() {
        assert_eq!(Harness::parse("claude-code").unwrap(), Harness::ClaudeCode);
        assert_eq!(Harness::parse(" CODEX ").unwrap(), Harness::Codex);
        assert_eq!(Harness::parse("opencode").unwrap(), Harness::OpenCode);
        assert_eq!(Harness::parse("cursor").unwrap(), Harness::Cursor);
        assert!(Harness::parse("copilot").is_err());
        assert!(Harness::parse("all").is_err(), "`all` is the caller's job, not a Harness");
    }

    #[test]
    fn claude_code_adds_the_server_and_keeps_everything_else() {
        let tmp = home();
        std::fs::write(
            Harness::ClaudeCode.config_path(tmp.path()),
            r#"{"numStartups":42,"projects":{"/a":{"trust":true}},"mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();

        assert_eq!(install_into(Harness::ClaudeCode, tmp.path(), false).unwrap(), Outcome::Added);
        let doc = json_at(Harness::ClaudeCode, tmp.path());
        assert_eq!(doc["mcpServers"]["smooth"]["command"], "th");
        assert_eq!(doc["mcpServers"]["smooth"]["args"], serde_json::json!(["mcp", "serve"]));
        assert_eq!(doc["mcpServers"]["smooth"]["type"], "stdio");
        // Unrelated keys — including a sibling MCP server — are untouched.
        assert_eq!(doc["numStartups"], 42);
        assert_eq!(doc["projects"]["/a"]["trust"], true);
        assert_eq!(doc["mcpServers"]["other"]["command"], "x");
    }

    #[test]
    fn claude_code_is_idempotent() {
        let tmp = home();
        assert_eq!(install_into(Harness::ClaudeCode, tmp.path(), false).unwrap(), Outcome::Added);
        let first = read(Harness::ClaudeCode, tmp.path());
        assert_eq!(install_into(Harness::ClaudeCode, tmp.path(), false).unwrap(), Outcome::AlreadyPresent);
        assert_eq!(read(Harness::ClaudeCode, tmp.path()), first, "a second run must not rewrite the file");
    }

    #[test]
    fn claude_code_repoints_a_stale_entry_but_keeps_extra_keys() {
        let tmp = home();
        std::fs::write(
            Harness::ClaudeCode.config_path(tmp.path()),
            r#"{"mcpServers":{"smooth":{"type":"stdio","command":"/old/path/th","args":["mcp","serve"],"env":{"KEEP":"1"}}}}"#,
        )
        .unwrap();
        assert_eq!(install_into(Harness::ClaudeCode, tmp.path(), false).unwrap(), Outcome::Updated);
        let doc = json_at(Harness::ClaudeCode, tmp.path());
        assert_eq!(doc["mcpServers"]["smooth"]["command"], "th");
        // We own command/args/type; the user owns anything else they added.
        assert_eq!(doc["mcpServers"]["smooth"]["env"]["KEEP"], "1");
    }

    #[test]
    fn opencode_writes_an_argv_array_and_keeps_the_rest() {
        let tmp = home();
        std::fs::write(
            Harness::OpenCode.config_path(tmp.path()),
            r#"{"$schema":"https://opencode.ai/config.json","provider":{"smooai":{"name":"Smoo AI"}}}"#,
        )
        .unwrap();

        assert_eq!(install_into(Harness::OpenCode, tmp.path(), false).unwrap(), Outcome::Added);
        let doc = json_at(Harness::OpenCode, tmp.path());
        // OpenCode's McpLocalConfig takes one argv array, not command + args.
        assert_eq!(doc["mcp"]["smooth"]["type"], "local");
        assert_eq!(doc["mcp"]["smooth"]["command"], serde_json::json!(["th", "mcp", "serve"]));
        assert_eq!(doc["mcp"]["smooth"]["enabled"], true);
        assert_eq!(doc["provider"]["smooai"]["name"], "Smoo AI");
        assert_eq!(doc["$schema"], "https://opencode.ai/config.json");

        assert_eq!(install_into(Harness::OpenCode, tmp.path(), false).unwrap(), Outcome::AlreadyPresent);
    }

    #[test]
    fn opencode_seeds_the_schema_on_a_fresh_file() {
        let tmp = home();
        install_into(Harness::OpenCode, tmp.path(), false).unwrap();
        assert_eq!(json_at(Harness::OpenCode, tmp.path())["$schema"], "https://opencode.ai/config.json");
    }

    #[test]
    fn codex_preserves_comments_and_unknown_tables() {
        let tmp = home();
        std::fs::write(
            Harness::Codex.config_path(tmp.path()),
            "# my codex config\nmodel = \"gpt-5.5\"\n\n[projects.\"/repo\"]\ntrust_level = \"trusted\"\n",
        )
        .unwrap();

        assert_eq!(install_into(Harness::Codex, tmp.path(), false).unwrap(), Outcome::Added);
        let out = read(Harness::Codex, tmp.path());
        assert!(out.contains("# my codex config"), "comments must survive:\n{out}");
        assert!(out.contains("model = \"gpt-5.5\""), "{out}");
        assert!(out.contains("trust_level = \"trusted\""), "{out}");
        assert!(out.contains("[mcp_servers.smooth]"), "{out}");

        let doc: toml::Value = toml::from_str(&out).unwrap();
        let entry = &doc["mcp_servers"]["smooth"];
        assert_eq!(entry["command"].as_str(), Some("th"));
        assert_eq!(entry["args"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn codex_is_idempotent_and_repoints_a_stale_entry() {
        let tmp = home();
        assert_eq!(install_into(Harness::Codex, tmp.path(), false).unwrap(), Outcome::Added);
        let first = read(Harness::Codex, tmp.path());
        assert_eq!(install_into(Harness::Codex, tmp.path(), false).unwrap(), Outcome::AlreadyPresent);
        assert_eq!(read(Harness::Codex, tmp.path()), first);

        std::fs::write(
            Harness::Codex.config_path(tmp.path()),
            "[mcp_servers.smooth]\ncommand = \"/old/th\"\nargs = [\"mcp\", \"serve\"]\n",
        )
        .unwrap();
        assert_eq!(install_into(Harness::Codex, tmp.path(), false).unwrap(), Outcome::Updated);
        assert!(read(Harness::Codex, tmp.path()).contains("command = \"th\""));
    }

    #[test]
    fn cursor_uses_the_claude_shape_in_its_own_file() {
        let tmp = home();
        std::fs::write(Harness::Cursor.config_path(tmp.path()), r#"{"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        assert_eq!(install_into(Harness::Cursor, tmp.path(), false).unwrap(), Outcome::Added);
        let doc = json_at(Harness::Cursor, tmp.path());
        assert_eq!(doc["mcpServers"]["smooth"]["command"], "th");
        assert_eq!(doc["mcpServers"]["other"]["command"], "x");
        assert!(!Harness::ClaudeCode.config_path(tmp.path()).exists(), "cursor never writes ~/.claude.json");
        assert_eq!(install_into(Harness::Cursor, tmp.path(), false).unwrap(), Outcome::AlreadyPresent);
        assert!(remove_server(Harness::Cursor, tmp.path(), SERVER_NAME).unwrap());
        assert!(json_at(Harness::Cursor, tmp.path())["mcpServers"].get("smooth").is_none());
    }

    #[test]
    fn a_harness_that_is_not_installed_is_skipped_not_created() {
        let tmp = TempDir::new().unwrap(); // no marker dirs at all
        for h in Harness::ALL {
            assert_eq!(install_into(h, tmp.path(), false).unwrap(), Outcome::NotInstalled);
            assert!(!h.config_path(tmp.path()).exists(), "{h} must not be conjured into existence");
        }
    }

    #[test]
    fn dry_run_reports_the_outcome_without_touching_disk() {
        let tmp = home();
        for h in Harness::ALL {
            assert_eq!(install_into(h, tmp.path(), true).unwrap(), Outcome::Added);
            assert!(!h.config_path(tmp.path()).exists(), "{h}: dry run wrote a file");
        }
    }

    #[test]
    fn a_malformed_config_errors_instead_of_being_replaced() {
        let tmp = home();
        std::fs::write(Harness::ClaudeCode.config_path(tmp.path()), "{not json").unwrap();
        std::fs::write(Harness::Codex.config_path(tmp.path()), "[[[").unwrap();
        assert!(install_into(Harness::ClaudeCode, tmp.path(), false).is_err());
        assert!(install_into(Harness::Codex, tmp.path(), false).is_err());
        // The originals are still there — we refuse rather than clobber.
        assert_eq!(read(Harness::ClaudeCode, tmp.path()), "{not json");
    }

    #[test]
    fn an_empty_config_file_is_treated_as_empty_not_malformed() {
        let tmp = home();
        std::fs::write(Harness::ClaudeCode.config_path(tmp.path()), "  \n").unwrap();
        assert_eq!(install_into(Harness::ClaudeCode, tmp.path(), false).unwrap(), Outcome::Added);
        assert_eq!(json_at(Harness::ClaudeCode, tmp.path())["mcpServers"]["smooth"]["command"], "th");
    }
}
