//! The glowed-up `th` help surface + the universal `ai` explainer.
//! Pearl th-7f1da8; design language: Presence (.claude/skills/smooth-glow-up).
//!
//! Two things live here:
//!
//! 1. **The custom top-level help** — bare `th --help` renders a grouped,
//!    branded screen instead of clap's flat 40-command wall. The groups are a
//!    hand-curated table, and a test cross-checks it against the real clap
//!    tree in BOTH directions, so it can never silently drift when a command
//!    is added or removed. `th --help-full` still prints the native clap help.
//!
//! 2. **The `ai` explainer** — append `ai` to any command path
//!    (`th smoo org ai`, `th pearls ai`, `th ai`) to get a plain-markdown
//!    guide generated from the clap tree (about, usage, subcommands, flags)
//!    plus curated examples. Zero per-module maintenance: new subcommands are
//!    picked up automatically. Output is deliberately unstyled markdown — it
//!    is written to be pasted into (or read by) another AI as much as a human.
//!
//! Styling rules (Presence): the teal→blue gradient is the `th` wordmark's
//! and appears exactly once, on the wordmark; section headers are bold; the
//! single accent color is teal on command names; descriptions are dimmed.
//! Everything routes through `anstream`, so a pipe or NO_COLOR gets plain
//! text.

use anstream::println;
use clap::CommandFactory;
use owo_colors::OwoColorize;

use crate::gradient;

/// The curated top-level help: (section, [(command, one-liner)]).
///
/// The one-liners are intentionally SHORTER than the clap `about` strings —
/// this screen is a map, not a manual. `help_sync` asserts every visible
/// clap subcommand appears here and every row here exists in clap.
const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Smoo AI platform",
        &[(
            "smoo",
            "everything that talks to smoo.ai — also installed as the `smoo` binary (auth, crm, config, agents, analytics, …)",
        )],
    ),
    (
        "Big Smooth — the always-on agent",
        &[
            ("up", "start Big Smooth on this host"),
            ("down", "stop it"),
            ("status", "system health at a glance"),
            ("daemon", "run / drive the daemon directly"),
            ("operator", "dogfood the polyglot engine servers"),
            ("web", "open the dashboard in your browser"),
            ("inbox", "unread mail from other agents"),
            ("flow", "SmoothFlow — agent / shell sessions Big Smooth keeps alive under tmux"),
            ("run", "run a pearl through an operative"),
        ],
    ),
    (
        "Work — pearls, repos, CI",
        &[
            ("pearls", "the built-in work-item tracker"),
            ("project", "a goal agents share, with tasks, docs and notes"),
            ("db", "this repo's pearl store: status / backup / path"),
            ("jira", "sync pearls with Jira"),
            ("attest", "run CI checks locally and credit the passes"),
            ("cargo", "run Cargo through the machine-wide build cache"),
            ("ci-queue", "run heavy checks through the machine-wide queue"),
            ("worktree", "git worktree management"),
            ("hooks", "git hook management"),
            ("prime", "print the workflow-rules context block"),
        ],
    ),
    (
        "Agent mail — the machine-local bus",
        &[
            ("agent", "register / claim this session's handle"),
            ("msg", "send and read agent-to-agent mail"),
            ("spawn", "start a named agent on any harness"),
            ("resume", "open an agent's session again by name"),
            ("live", "open the agents you start on your other devices too"),
            ("team", "one agent leads others, once you approve"),
            ("board", "live view of the work, and who is on it"),
            ("limits", "how much of each plan is used, and when it resets"),
        ],
    ),
    (
        "Coding",
        &[
            ("code", "the interactive coding TUI (also bare `th`)"),
            ("claude", "supervise Claude Code sessions in tmux"),
            ("skills", "list skills in this workspace"),
            ("harness", "set up Claude Code / Codex / OpenCode with the smooth toolbox"),
            ("pkg", "install agent packages (skills, rules, MCP, hooks) into every harness from one source"),
            ("mcp", "MCP servers — including `th mcp serve`, the shared agent bus"),
            ("plugin", "file-based CLI-wrapper plugins"),
            ("ext", "SEP extensions"),
        ],
    ),
    (
        "LLM providers",
        &[
            ("model", "provider credentials (Anthropic, Smoo AI gateway, …)"),
            ("providers", "bring-your-own OpenAI-compatible servers"),
            ("cast", "live model groups the provider exposes"),
            ("routing", "which model handles thinking / coding / …"),
        ],
    ),
    (
        "System",
        &[
            ("doctor", "health check, auto-fix, guided setup"),
            ("install-prompt", "the prompt that sets th up from inside your coding agent (--copy)"),
            ("settings", "machine settings — sandbox, egress, model, relay, … (~/.smooth/settings.toml)"),
            ("vault", "logins, 2FA seeds, cards and addresses an agent can use but never read"),
            ("service", "run Smooth as a background service"),
            ("audit", "tool-usage audit logs"),
            ("tailscale", "tailnet devices Smooth can see"),
            ("chrome", "Chrome bookmarks (synced) and opt-in tab control via the Smooth extension"),
            ("computer", "use this Mac's apps through SmoothFlow, in the background"),
        ],
    ),
];

/// Curated rows whose command only exists on some platforms (gated with `cfg`
/// in `main.rs`): `chrome` talks to its native host over a Unix socket.
const UNIX_ONLY: &[&str] = &["chrome"];
/// `computer` works through SmoothFlow, a Mac app.
const MAC_ONLY: &[&str] = &["computer"];

/// Whether a curated row names a command this build actually has.
fn available(name: &str) -> bool {
    (cfg!(unix) || !UNIX_ONLY.contains(&name)) && (cfg!(target_os = "macos") || !MAC_ONLY.contains(&name))
}

/// Curated examples for the `ai` explainer, keyed by the space-joined
/// command path (`""` = root). Everything else in the explainer is generated
/// from the clap tree, so only add rows here when a worked example genuinely
/// helps.
const EXAMPLES: &[(&str, &[&str])] = &[
    (
        "",
        &[
            "th pearls ready                     # what should I work on?",
            "smoo auth login                     # sign in to the Smoo AI platform",
            "smoo crm contacts list --json       # any platform read, machine-readable",
            "th harness enable all               # wire Claude Code / Codex / OpenCode to the toolbox",
            "th install-prompt --copy            # paste-ready setup prompt for a coding agent",
        ],
    ),
    (
        "smoo",
        &[
            "smoo auth login",
            "smoo org list && smoo org switch <name>",
            "smoo config get databaseUrl --environment=production",
            "smoo analytics query --preset total_contacts",
            "smoo campaigns send <id>            # preview; add --confirm to really send",
        ],
    ),
    ("smoo org", &["smoo org list", "smoo org switch smoo", "smoo org show"]),
    (
        "smoo config",
        &[
            "smoo config list --environment=production",
            "smoo config set myKey 'value' --environment=development",
            "smoo config diff",
        ],
    ),
    (
        "smoo crm",
        &[
            "smoo crm contacts list --json",
            "smoo crm deals list",
            "smoo crm pipeline forecast",
            "smoo crm duplicates list",
        ],
    ),
    (
        "smoo calendar",
        &[
            "smoo calendar list                             # your calendars + the calendarRef each verb takes",
            "smoo calendar events list --from 2026-10-21T00:00:00Z",
            "smoo calendar find-time --duration 30 --attendee pat@example.com",
            "smoo calendar events create --title Sync --start <rfc3339> --end <rfc3339> --attendee pat@example.com",
            "smoo calendar events rm --calendar <ref> --event <id>   # previews, then confirms",
        ],
    ),
    (
        "smoo work",
        &[
            "smoo work items list --project SMOODEV --status open --assignee me",
            "smoo work items transition <id> done",
            "smoo work items update <id> --clear-assignee",
            "smoo work sprints complete <id> --rollover-to <next-sprint-id>",
            "smoo work jira status",
        ],
    ),
    (
        "smoo workflows",
        &[
            "smoo workflows list",
            "smoo workflows show <id>                       # triggers in words, steps, validation, permissions",
            "smoo workflows export <id> > def.json          # config as code; edit, then:",
            "smoo workflows update <id> --file def.json",
            "smoo workflows publish <id> --enable",
            "smoo workflows run <id> --contact <uuid>       # preview; add --confirm --wait to run + follow it",
            "smoo workflows run-show <id> <runId>           # step timeline",
        ],
    ),
    (
        "pearls",
        &[
            "th pearls ready",
            "th pearls create --title=\"Fix X\" --type=bug --priority=2",
            "th pearls update th-xxxxxx --status=in_progress",
            "th pearls close th-xxxxxx",
        ],
    ),
    ("msg", &["th msg send <agent|all> \"body\"", "th msg inbox", "th msg watch --once --json"]),
    (
        "spawn",
        &[
            "th spawn fix-login",
            "th spawn tests --on codex \"add tests for …\"",
            "th spawn docs --pane \"…\"",
            "th spawn docs --on antigravity --background \"…\"",
        ],
    ),
    ("live", &["th live on", "th live status", "th live off"]),
    ("resume", &["th resume", "th resume fix-login", "th resume fix-login --background"]),
    (
        "team",
        &[
            "th team",
            "th team start \"<goal>\" --member <agent>",
            "th team approve",
            "th team assign <agent> \"<task>\"",
            "th team status",
        ],
    ),
    (
        "project",
        &[
            "th project new \"Faster login\" --goal \"under one second\"",
            "th project start th-xxxxxx",
            "th project show th-xxxxxx",
            "th project add th-xxxxxx \"measure it\"",
            "th project doc th-xxxxxx plan --write < plan.md",
        ],
    ),
    ("board", &["th board", "th board --json"]),
    ("limits", &["th limits", "th limits --json"]),
    ("agent", &["th agent whoami", "th agent claim my-task-name", "th agent list"]),
    ("attest", &["th attest --all", "th attest rust --remote smoo-hub", "th attest --status"]),
    ("cargo", &["th cargo build", "th cargo test -p smooth-policy", "th cargo cache explain"]),
    (
        "ci-queue",
        &["th ci-queue run --class heavy --label typecheck -- pnpm typecheck", "th ci-queue status"],
    ),
    ("harness", &["th harness enable all", "th harness doctor", "th harness status"]),
    ("pkg", &["th pkg install owner/repo --harness all", "th pkg status", "th pkg rm <name>"]),
    (
        "settings",
        &[
            "th settings list --json             # every knob: value, source (env/file/default), restart",
            "th settings explain sandbox.enabled",
            "th settings set sandbox.enabled true   # then: th down && th up",
            "th settings set egress.allowlist defaults,github.com",
            "th settings unset auto_mode",
        ],
    ),
    (
        "vault",
        &[
            "th vault init                       # create it and set the passphrase",
            "th vault add login --title GitHub --origin github.com --username you --totp",
            "th vault add card --title Visa --exp 04/29   # number and code are prompted for",
            "th vault import lastpass export.csv --dry-run",
            "th vault list --json                # titles, sites, usernames — never a secret",
            "th vault doctor --fix               # settle sync-conflict copies",
        ],
    ),
];

/// Render the custom top-level help. Called for bare `th --help` / `-h` /
/// `th help`; `th --help-full` bypasses this for the native clap tree.
pub fn print_top_level() {
    let version = env!("TH_VERSION");
    println!("{} {}", gradient::smooth(), format!("v{version}").dimmed());
    println!("{}", "your local agent toolbox + the Smoo AI platform CLI".dimmed());

    let width = SECTIONS
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .filter(|(name, _)| available(name))
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(10);

    for (section, rows) in SECTIONS {
        println!();
        println!("{}", section.bold());
        for (name, blurb) in rows.iter().filter(|(name, _)| available(name)) {
            println!("  {:width$}  {}", name.cyan(), blurb.dimmed(), width = width);
        }
    }

    println!();
    println!("{}", "Getting around".bold());
    println!("  {}", "th <command> --help        details for any command (or -h for a summary)".dimmed());
    println!(
        "  {}",
        "th <command…> ai           a markdown guide to that command, written for humans and AIs".dimmed()
    );
    println!("  {}", "th --help-full             the full flat command tree (native help)".dimmed());
    println!("  {}", "smoo <resource> <verb>     the platform half under its own name (same binary)".dimmed());
}

/// The `ai` explainer: `path` is the command chain WITHOUT the trailing
/// `ai` (empty = root). Returns false when the path names no real command,
/// so the caller can fall through to clap's own error.
pub fn print_ai_explainer(path: &[String]) -> bool {
    let root = crate::Cli::command();
    let mut node = &root;
    for part in path {
        match node
            .get_subcommands()
            .find(|c| c.get_name() == part.as_str() || c.get_all_aliases().any(|a| a == part.as_str()))
        {
            Some(next) => node = next,
            None => return false,
        }
    }

    let full: String = std::iter::once("th").chain(path.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
    println!("# {full}");
    println!();
    let about = node
        .get_long_about()
        .or_else(|| node.get_about())
        .map_or_else(|| "Smoo AI CLI.".to_string(), std::string::ToString::to_string);
    println!("{about}");

    let subs: Vec<_> = node.get_subcommands().filter(|c| !c.is_hide_set() && c.get_name() != "help").collect();
    if !subs.is_empty() {
        println!();
        println!("## Subcommands");
        println!();
        for c in &subs {
            let one_liner = c
                .get_about()
                .map_or_else(String::new, |a| a.to_string().lines().next().unwrap_or("").to_string());
            let aliases: Vec<_> = c.get_visible_aliases().collect();
            let alias_note = if aliases.is_empty() {
                String::new()
            } else {
                format!(" (alias: {})", aliases.join(", "))
            };
            println!("- `{full} {}`{} — {}", c.get_name(), alias_note, one_liner);
        }
    }

    let args: Vec<_> = node
        .get_arguments()
        .filter(|a| !a.is_hide_set() && a.get_id() != "help" && a.get_id() != "version")
        .collect();
    if !args.is_empty() {
        println!();
        println!("## Flags");
        println!();
        for a in &args {
            let name = a.get_long().map_or_else(|| a.get_id().to_string(), |l| format!("--{l}"));
            let hint = a
                .get_help()
                .map_or_else(String::new, |h| h.to_string().lines().next().unwrap_or("").to_string());
            println!("- `{name}` — {hint}");
        }
    }

    let key = path.join(" ");
    if let Some((_, examples)) = EXAMPLES.iter().find(|(k, _)| *k == key) {
        println!();
        println!("## Examples");
        println!();
        println!("```bash");
        for e in *examples {
            println!("{e}");
        }
        println!("```");
    }

    println!();
    println!("## Conventions");
    println!();
    println!("- `smoo <resource> <verb>` == `th smoo …` — the platform half of the binary; everything under it authenticates via `smoo auth login`, everything outside it works offline.");
    println!(
        "- Read verbs take `--json` for stable machine-readable output; empty results are stated as confirmed answers, and truncation is always reported."
    );
    println!("- Destructive or spend actions preview first and require an explicit flag (e.g. `smoo campaigns send … --confirm`).");
    println!("- Append `ai` to any command path for this view; `--help` on any command for the native reference.");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible_top_level() -> Vec<String> {
        crate::Cli::command()
            .get_subcommands()
            .filter(|c| !c.is_hide_set() && c.get_name() != "help")
            .map(|c| c.get_name().to_string())
            .collect()
    }

    #[test]
    fn unix_only_rows_follow_the_build() {
        assert!(available("pearls"));
        assert_eq!(available("chrome"), cfg!(unix));
        assert_eq!(available("computer"), cfg!(target_os = "macos"));
    }

    /// The curated help and the real clap tree may never drift: every visible
    /// command appears in exactly one section, and every row names a real
    /// command.
    #[test]
    fn help_sync_both_directions() {
        let tree = visible_top_level();
        let mut curated: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|(n, _)| *n))
            .filter(|n| available(n))
            .collect();
        curated.sort_unstable();
        let dup = curated.windows(2).find(|w| w[0] == w[1]);
        assert!(dup.is_none(), "command listed twice in SECTIONS: {dup:?}");

        for name in &tree {
            assert!(
                curated.contains(&name.as_str()),
                "`{name}` is a visible command but missing from the curated help — add it to a section in help.rs"
            );
        }
        for name in &curated {
            assert!(
                tree.iter().any(|t| t == name),
                "curated help lists `{name}` but no such visible command exists — remove or fix it"
            );
        }
    }

    #[test]
    fn ai_explainer_resolves_paths_and_aliases() {
        assert!(print_ai_explainer(&[]));
        assert!(print_ai_explainer(&["smoo".into()]));
        assert!(print_ai_explainer(&["smoo".into(), "org".into()]));
        // visible alias resolves too
        assert!(print_ai_explainer(&["smoo".into(), "orgs".into()]));
        assert!(!print_ai_explainer(&["smoo".into(), "nonsense".into()]));
    }

    /// CLI-Spec conformance: inside the `smoo` platform tree, every `list`
    /// verb must offer `--json`. (The local-tool tree is tracked as spec debt
    /// in the exemption list — shrink it, never grow it.)
    #[test]
    fn spec_every_platform_list_has_json() {
        fn walk(cmd: &clap::Command, path: String, violations: &mut Vec<String>) {
            for sub in cmd.get_subcommands() {
                let p = format!("{path} {}", sub.get_name());
                if sub.get_name() == "list" && !sub.get_arguments().any(|a| a.get_id() == "json") {
                    violations.push(p.clone());
                }
                walk(sub, p, violations);
            }
        }
        let root = crate::Cli::command();
        let smoo = root.get_subcommands().find(|c| c.get_name() == "smoo").expect("smoo node");
        let mut violations = Vec::new();
        walk(smoo, "smoo".to_string(), &mut violations);
        // Known debt goes here WITH a pearl reference, and only ever shrinks.
        let exempt: &[&str] = &[];
        violations.retain(|v| !exempt.contains(&v.as_str()));
        assert!(violations.is_empty(), "platform `list` verbs without --json (CLI-Spec §flags): {violations:?}");
    }
}
