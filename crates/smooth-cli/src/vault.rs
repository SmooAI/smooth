//! `th vault` — logins, one-time-code seeds, cards and addresses an agent can
//! use but never read (ADR-015, SMOODEV-4276).
//!
//! The store, its file format and its cryptography live in `smooth_vault`.
//! This module is only the CLI over it, and it is the *offline* half: every
//! command here unlocks with the passphrase, does one thing, and exits.
//!
//! Two rules shape every verb:
//!
//! - **A secret never arrives as an argument.** Passwords, card numbers,
//!   security codes and authenticator seeds come from a masked prompt, or from
//!   stdin with `--stdin` (`secret_input`, SMOODEV-3606). Flags carry only
//!   what a listing would show anyway.
//! - **A secret never leaves as output.** There is no reveal verb. `list` and
//!   `show` print the summary an agent is allowed to see: title, site,
//!   username, a card's last four digits.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anstream::println;
use anyhow::{bail, Context as _, Result};
use clap::{Args, Subcommand, ValueEnum};
use owo_colors::OwoColorize;
use serde_json::{json, Value};
use smooth_vault::{Address, Body, Card, ConflictKind, Item, ItemSummary, KdfParams, Login, Origin, Resolution, Secret, Totp, Vault};

use crate::secret_input;

/// Options shared by every `th vault` verb.
#[derive(Args, Debug, Default)]
pub struct Opts {
    /// Read the vault passphrase from this file instead of prompting.
    #[arg(long, global = true, value_name = "PATH")]
    pub passphrase_file: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Create the vault and set its passphrase.
    ///
    /// The passphrase is the root of the vault: it unlocks it on every
    /// device, and there is no recovery if it is lost.
    Init {
        #[arg(long)]
        json: bool,
    },
    /// Where the vault is, whether it exists, and how many items it holds.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Add a login, card or address. Secrets are prompted for, never passed as flags.
    #[command(visible_alias = "create")]
    Add {
        #[command(subcommand)]
        what: Box<AddCmd>,
    },
    /// Items by title, site and username. Never shows a secret.
    #[command(visible_alias = "ls")]
    List {
        /// Only this kind.
        #[arg(long, value_enum)]
        kind: Option<KindArg>,
        #[arg(long)]
        json: bool,
    },
    /// One item's non-secret details.
    Show {
        /// Title, id, or the first characters of an id.
        item: String,
        #[arg(long)]
        json: bool,
    },
    /// Delete an item.
    #[command(visible_alias = "remove")]
    Rm {
        /// Title, id, or the first characters of an id.
        item: String,
        /// Actually delete. Without it, shows what would go.
        #[arg(long)]
        confirm: bool,
        #[arg(long)]
        json: bool,
    },
    /// Bring items in from another password manager's export.
    Import {
        #[command(subcommand)]
        source: ImportCmd,
    },
    /// Check the vault folder: unreadable items and copies left by a sync conflict.
    Doctor {
        /// Settle conflicts that have a safe answer (keep the newer copy).
        #[arg(long)]
        fix: bool,
        #[arg(long)]
        json: bool,
    },
    /// Change the vault passphrase. Items are not re-encrypted.
    Passwd {
        #[arg(long)]
        json: bool,
    },
    /// Print the vault folder.
    Path {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum AddCmd {
    /// A website login. Prompts for the password.
    Login {
        /// Label, e.g. "GitHub".
        #[arg(long)]
        title: String,
        /// Site it may be filled on (`github.com` or a full URL). Repeatable.
        #[arg(long = "origin", value_name = "SITE", required = true)]
        origins: Vec<String>,
        /// Username or email.
        #[arg(long, default_value = "")]
        username: String,
        /// Also store an authenticator seed (prompts for the base32 seed or `otpauth://` URI).
        #[arg(long)]
        totp: bool,
        /// Read the secrets from stdin, one per line: password, then seed if `--totp`.
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        json: bool,
    },
    /// A payment card. Prompts for the number and security code.
    Card {
        /// Label, e.g. "Personal Visa".
        #[arg(long)]
        title: String,
        /// Name on the card.
        #[arg(long, default_value = "")]
        holder: String,
        /// Expiry as MM/YY or MM/YYYY.
        #[arg(long, value_name = "MM/YY")]
        exp: String,
        /// Restrict the card to these sites. With none it may be offered on
        /// any site, always behind an approval. Repeatable.
        #[arg(long = "origin", value_name = "SITE")]
        origins: Vec<String>,
        /// Read the secrets from stdin, one per line: number, then security code.
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        json: bool,
    },
    /// A postal address with contact details.
    Address {
        /// Label, e.g. "Home".
        #[arg(long)]
        title: String,
        /// Recipient name.
        #[arg(long, default_value = "")]
        name: String,
        /// Street line 1.
        #[arg(long)]
        line1: String,
        /// Street line 2.
        #[arg(long, default_value = "")]
        line2: String,
        #[arg(long, default_value = "")]
        city: String,
        /// State, province or region.
        #[arg(long, default_value = "")]
        region: String,
        #[arg(long, default_value = "")]
        postal_code: String,
        #[arg(long, default_value = "")]
        country: String,
        #[arg(long, default_value = "")]
        phone: String,
        #[arg(long, default_value = "")]
        email: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ImportCmd {
    /// A LastPass CSV export (Account Options → Advanced → Export).
    ///
    /// Imports logins (with authenticator seeds), cards and addresses. The
    /// export is plaintext: delete it when the import is done.
    Lastpass {
        /// The exported `.csv`.
        file: PathBuf,
        /// Show what would be imported without storing anything (no passphrase needed).
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

/// Item kind filter for `list`.
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindArg {
    Login,
    Card,
    Address,
}

impl KindArg {
    const fn name(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Card => "card",
            Self::Address => "address",
        }
    }
}

/// Where secrets and the passphrase come from. The seam that lets the tests
/// drive every verb without a terminal.
trait Input {
    /// The passphrase for an existing vault.
    fn passphrase(&mut self) -> Result<String>;
    /// A new passphrase, entered twice.
    fn new_passphrase(&mut self) -> Result<String>;
    /// One secret per label, in order.
    fn secrets(&mut self, labels: &[&str], from_stdin: bool) -> Result<Vec<String>>;
}

struct Terminal {
    passphrase_file: Option<PathBuf>,
}

impl Input for Terminal {
    fn passphrase(&mut self) -> Result<String> {
        self.passphrase_file.as_ref().map_or_else(
            || secret_input::prompt("Vault passphrase", true),
            |path| secret_input::from_file(path, "vault passphrase"),
        )
    }

    fn new_passphrase(&mut self) -> Result<String> {
        if let Some(path) = &self.passphrase_file {
            return secret_input::from_file(path, "vault passphrase");
        }
        let first = secret_input::prompt("New vault passphrase", true)?;
        if secret_input::prompt("Repeat it", true)? != first {
            bail!("the two passphrases don't match\nnothing was changed");
        }
        Ok(first)
    }

    fn secrets(&mut self, labels: &[&str], from_stdin: bool) -> Result<Vec<String>> {
        if !from_stdin {
            return labels.iter().map(|label| secret_input::prompt(label, true)).collect();
        }
        let mut raw = String::new();
        std::io::stdin().read_to_string(&mut raw).context("read secrets from stdin")?;
        split_lines(&raw, labels)
    }
}

/// `--stdin` input: exactly one non-empty line per expected secret.
fn split_lines(raw: &str, labels: &[&str]) -> Result<Vec<String>> {
    let lines: Vec<String> = raw
        .lines()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() != labels.len() {
        bail!(
            "expected {} line(s) on stdin ({}), got {}\nnothing was stored",
            labels.len(),
            labels.join(", "),
            lines.len()
        );
    }
    Ok(lines)
}

/// What a verb produced: text for people, JSON for `--json`.
#[derive(Debug)]
struct Out {
    text: String,
    json: Value,
}

/// The vault folder: the `vault.path` setting, else `~/.smooth/vault`.
///
/// # Errors
/// When neither is available (no home directory).
pub fn vault_dir() -> Result<PathBuf> {
    if let Some(path) = smooth_policy::settings::raw("vault.path").filter(|p| !p.trim().is_empty()) {
        return Ok(PathBuf::from(path));
    }
    smooth_vault::default_dir().context("can't locate the vault folder (HOME is unset)\nset HOME, SMOOTH_HOME or `th settings set vault.path <dir>`")
}

/// Run a `th vault` subcommand.
///
/// # Errors
/// A wrong passphrase, a missing vault, an invalid item, or an I/O failure.
pub fn cmd(opts: Opts, cmd: Cmd) -> Result<()> {
    let json = wants_json(&cmd);
    let mut input = Terminal {
        passphrase_file: opts.passphrase_file,
    };
    let out = run(&vault_dir()?, KdfParams::default(), &mut input, cmd)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&out.json)?);
    } else {
        println!("{}", out.text.trim_end());
    }
    Ok(())
}

fn wants_json(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Init { json }
        | Cmd::Status { json }
        | Cmd::List { json, .. }
        | Cmd::Show { json, .. }
        | Cmd::Rm { json, .. }
        | Cmd::Doctor { json, .. }
        | Cmd::Passwd { json }
        | Cmd::Path { json }
        | Cmd::Import {
            source: ImportCmd::Lastpass { json, .. },
        } => *json,
        Cmd::Add { what } => match **what {
            AddCmd::Login { json, .. } | AddCmd::Card { json, .. } | AddCmd::Address { json, .. } => json,
        },
    }
}

fn open(dir: &Path, input: &mut dyn Input) -> Result<Vault> {
    if !Vault::exists(dir) {
        bail!("no vault at {}\ncreate one with: th vault init", dir.display());
    }
    Ok(Vault::unlock(dir, &input.passphrase()?)?)
}

fn run(dir: &Path, kdf: KdfParams, input: &mut dyn Input, cmd: Cmd) -> Result<Out> {
    match cmd {
        Cmd::Init { .. } => {
            if Vault::exists(dir) {
                bail!("a vault already exists at {}\nchange its passphrase with: th vault passwd", dir.display());
            }
            let vault = Vault::init(dir, &input.new_passphrase()?, kdf)?;
            Ok(Out {
                text: format!(
                    "{} Vault created at {}\n  There is no recovery if the passphrase is lost.\n  Add a login:   th vault add login --title GitHub --origin github.com --username you\n  From LastPass: th vault import lastpass export.csv",
                    "✓".green().bold(),
                    dir.display()
                ),
                json: json!({ "created": true, "path": dir, "vault_id": vault.id() }),
            })
        }
        Cmd::Path { .. } => Ok(Out {
            text: dir.display().to_string(),
            json: json!({ "path": dir, "exists": Vault::exists(dir) }),
        }),
        Cmd::Status { .. } => status(dir, input),
        Cmd::Add { what } => add(dir, input, *what),
        Cmd::List { kind, .. } => {
            let vault = open(dir, input)?;
            let listing = vault.list()?;
            let rows: Vec<ItemSummary> = listing
                .items
                .iter()
                .map(Item::summary)
                .filter(|s| kind.is_none_or(|k| k.name() == s.kind))
                .collect();
            let mut text = if rows.is_empty() { "No items.\n".to_owned() } else { table(&rows) };
            if !listing.unreadable.is_empty() {
                let _ = write!(
                    text,
                    "\n{} {} item file(s) could not be read. Run: th vault doctor\n",
                    "!".yellow().bold(),
                    listing.unreadable.len()
                );
            }
            Ok(Out {
                text,
                json: json!({ "items": rows, "unreadable": listing.unreadable }),
            })
        }
        Cmd::Show { item, .. } => {
            let summary = open(dir, input)?.find(&item)?.summary();
            Ok(Out {
                text: detail(&summary),
                json: json!(summary),
            })
        }
        Cmd::Rm { item, confirm, .. } => {
            let vault = open(dir, input)?;
            let found = vault.find(&item)?;
            let summary = found.summary();
            if !confirm {
                bail!(
                    "would delete {} `{}` ({})\nre-run with --confirm to delete it",
                    summary.kind,
                    summary.title,
                    short(&summary)
                );
            }
            vault.remove(found.id)?;
            Ok(Out {
                text: format!("{} Deleted {} `{}`", "✓".green().bold(), summary.kind, summary.title),
                json: json!({ "deleted": summary }),
            })
        }
        Cmd::Import {
            source: ImportCmd::Lastpass { file, dry_run, .. },
        } => import_lastpass(dir, input, &file, dry_run),
        Cmd::Doctor { fix, .. } => doctor(dir, input, fix),
        Cmd::Passwd { .. } => {
            let vault = open(dir, input)?;
            vault.change_passphrase(&input.new_passphrase()?, kdf)?;
            Ok(Out {
                text: format!(
                    "{} Passphrase changed. Other devices sharing this folder now need the new one.",
                    "✓".green().bold()
                ),
                json: json!({ "changed": true }),
            })
        }
    }
}

fn status(dir: &Path, input: &mut dyn Input) -> Result<Out> {
    if !Vault::exists(dir) {
        return Ok(Out {
            text: format!("No vault at {}\nCreate one with: th vault init", dir.display()),
            json: json!({ "path": dir, "exists": false }),
        });
    }
    let vault = open(dir, input)?;
    let listing = vault.list()?;
    let count = |kind: &str| listing.items.iter().filter(|i| i.body.kind() == kind).count();
    let conflicts = vault.conflicts()?.len();
    let (logins, cards, addresses) = (count("login"), count("card"), count("address"));
    let mut text = format!("Vault  {}\nItems  {logins} login(s), {cards} card(s), {addresses} address(es)\n", dir.display());
    if !listing.unreadable.is_empty() || conflicts > 0 {
        let _ = writeln!(
            text,
            "{} {} unreadable, {conflicts} stray or conflicted file(s). Run: th vault doctor",
            "!".yellow().bold(),
            listing.unreadable.len()
        );
    }
    Ok(Out {
        text,
        json: json!({
            "path": dir, "exists": true, "vault_id": vault.id(),
            "logins": logins, "cards": cards, "addresses": addresses,
            "unreadable": listing.unreadable.len(), "conflicts": conflicts,
        }),
    })
}

fn add(dir: &Path, input: &mut dyn Input, what: AddCmd) -> Result<Out> {
    // Check everything that can be wrong with the flags before asking for the
    // passphrase or a secret: nobody should type a card number to be told the
    // expiry was malformed.
    let item = match what {
        AddCmd::Login {
            title,
            origins,
            username,
            totp,
            stdin,
            ..
        } => {
            let origins = parse_origins(&origins)?;
            let vault = open(dir, input)?;
            let labels: &[&str] = if totp {
                &["Password", "Authenticator seed or otpauth:// URI"]
            } else {
                &["Password"]
            };
            let mut secrets = input.secrets(labels, stdin)?.into_iter();
            let password = Secret::new(secrets.next().unwrap_or_default());
            let totp = secrets.next().map(|seed| Totp::parse(&seed)).transpose()?;
            let item = Item::new(&title, origins, Body::Login(Login { username, password, totp }))?;
            vault.put(&item)?;
            item
        }
        AddCmd::Card {
            title,
            holder,
            exp,
            origins,
            stdin,
            ..
        } => {
            let origins = parse_origins(&origins)?;
            let (month, year) = parse_expiry(&exp)?;
            let vault = open(dir, input)?;
            let secrets = input.secrets(&["Card number", "Security code"], stdin)?;
            let card = Card::new(
                &holder,
                secrets.first().map_or("", String::as_str),
                month,
                year,
                secrets.get(1).map(String::as_str),
            )?;
            let item = Item::new(&title, origins, Body::Card(card))?;
            vault.put(&item)?;
            item
        }
        AddCmd::Address {
            title,
            name,
            line1,
            line2,
            city,
            region,
            postal_code,
            country,
            phone,
            email,
            ..
        } => {
            let address = Address {
                full_name: name,
                line1,
                line2,
                city,
                region,
                postal_code,
                country,
                phone,
                email,
            };
            let item = Item::new(&title, vec![], Body::Address(address))?;
            open(dir, input)?.put(&item)?;
            item
        }
    };
    let summary = item.summary();
    Ok(Out {
        text: format!("{} Added {} `{}` ({})", "✓".green().bold(), summary.kind, summary.title, short(&summary)),
        json: json!({ "added": summary }),
    })
}

fn parse_origins(inputs: &[String]) -> Result<Vec<Origin>> {
    inputs.iter().map(|o| Ok(Origin::parse(o)?)).collect()
}

fn parse_expiry(text: &str) -> Result<(u8, u16)> {
    let parsed = text
        .split_once('/')
        .and_then(|(m, y)| Some((m.trim().parse::<u8>().ok()?, y.trim().parse::<u16>().ok()?)));
    parsed.with_context(|| format!("expiry `{text}` is not MM/YY or MM/YYYY"))
}

fn import_lastpass(dir: &Path, input: &mut dyn Input, file: &Path, dry_run: bool) -> Result<Out> {
    let reader = std::fs::File::open(file).with_context(|| format!("open {}", file.display()))?;
    let imported = smooth_vault::import::lastpass(reader)?;
    let count = |kind: &str| imported.items.iter().filter(|i| i.body.kind() == kind).count();
    let (logins, cards, addresses) = (count("login"), count("card"), count("address"));
    if !dry_run {
        let vault = open(dir, input)?;
        for item in &imported.items {
            vault.put(item)?;
        }
    }
    let verb = if dry_run { "Would import" } else { "Imported" };
    let mut text = format!("{} {verb} {logins} login(s), {cards} card(s), {addresses} address(es)\n", "✓".green().bold());
    if !imported.skipped.is_empty() {
        let _ = writeln!(text, "Skipped {}:", imported.skipped.len());
        for skip in &imported.skipped {
            let _ = writeln!(text, "  line {:<5} {} — {}", skip.line, skip.name, skip.reason);
        }
    }
    if !dry_run {
        let _ = writeln!(text, "{} is plaintext. Delete it now: rm {}", file.display(), file.display());
    }
    let skipped: Vec<Value> = imported
        .skipped
        .iter()
        .map(|s| json!({ "line": s.line, "name": s.name, "reason": s.reason }))
        .collect();
    Ok(Out {
        text,
        json: json!({ "dry_run": dry_run, "logins": logins, "cards": cards, "addresses": addresses, "skipped": skipped }),
    })
}

fn doctor(dir: &Path, input: &mut dyn Input, fix: bool) -> Result<Out> {
    let vault = open(dir, input)?;
    let unreadable = vault.list()?.unreadable;
    let kind_name = |k: ConflictKind| match k {
        ConflictKind::Newer => "newer copy",
        ConflictKind::Older => "older copy",
        ConflictKind::Same => "identical copy",
        ConflictKind::OnlyCopy => "only copy of a missing item",
        ConflictKind::Unreadable => "not readable as an item",
    };
    let rows: Vec<(String, Option<String>, &str, &str)> = if fix {
        vault
            .resolve_conflicts()?
            .into_iter()
            .map(|(c, r)| {
                let action = match r {
                    Resolution::Adopted => "kept as the item",
                    Resolution::Discarded => "deleted",
                    Resolution::Kept => "left for you to look at",
                };
                (c.file, c.title, kind_name(c.kind), action)
            })
            .collect()
    } else {
        vault.conflicts()?.into_iter().map(|c| (c.file, c.title, kind_name(c.kind), "")).collect()
    };
    let mut text = String::new();
    if unreadable.is_empty() && rows.is_empty() {
        let _ = writeln!(text, "{} Vault is healthy.", "✓".green().bold());
    }
    for name in &unreadable {
        let _ = writeln!(text, "{} {name}: damaged, or written by a different vault", "✗".red().bold());
    }
    for (file, title, kind, action) in &rows {
        let title = title.as_deref().map(|t| format!(" `{t}`")).unwrap_or_default();
        let action = if action.is_empty() { String::new() } else { format!(" → {action}") };
        let _ = writeln!(text, "{} {file}{title}: {kind}{action}", "!".yellow().bold());
    }
    if !fix && rows.iter().any(|(_, _, kind, _)| *kind != "not readable as an item") {
        text.push_str("Settle the copies (newest wins) with: th vault doctor --fix\n");
    }
    let conflicts: Vec<Value> = rows
        .iter()
        .map(|(file, title, kind, action)| json!({ "file": file, "title": title, "kind": kind, "action": action }))
        .collect();
    Ok(Out {
        text,
        json: json!({ "healthy": unreadable.is_empty() && rows.is_empty(), "unreadable": unreadable, "conflicts": conflicts, "fixed": fix }),
    })
}

fn short(summary: &ItemSummary) -> String {
    summary.id.to_string()[..8].to_owned()
}

fn sites(summary: &ItemSummary) -> String {
    if summary.origins.is_empty() {
        return "any site".to_owned();
    }
    summary.origins.iter().map(Origin::host_port).collect::<Vec<_>>().join(", ")
}

fn table(rows: &[ItemSummary]) -> String {
    let width = |f: fn(&ItemSummary) -> usize, min: usize| rows.iter().map(f).max().unwrap_or(0).max(min);
    let (title_w, site_w) = (width(|s| s.title.chars().count(), 5), width(|s| sites(s).chars().count(), 4));
    let mut out = format!("{:<8}  {:<7}  {:<title_w$}  {:<site_w$}  {}\n", "ID", "KIND", "TITLE", "SITE", "DETAIL")
        .dimmed()
        .to_string();
    for s in rows {
        let totp = if s.has_totp { "  +2FA" } else { "" };
        let _ = writeln!(
            out,
            "{:<8}  {:<7}  {:<title_w$}  {:<site_w$}  {}{totp}",
            short(s),
            s.kind,
            s.title,
            sites(s),
            s.detail
        );
    }
    out
}

fn detail(s: &ItemSummary) -> String {
    let label = match s.kind {
        "login" => "Username",
        "card" => "Card",
        _ => "Where",
    };
    let mut out = format!("{}  ({} {})\n", s.title.bold(), s.kind, s.id);
    let _ = writeln!(out, "  Sites     {}", sites(s));
    let _ = writeln!(out, "  {label:<9} {}", if s.detail.is_empty() { "—" } else { &s.detail });
    if s.kind == "login" {
        let _ = writeln!(out, "  2FA seed  {}", if s.has_totp { "stored" } else { "none" });
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;
    use clap::Parser;

    const PASS: &str = "correct horse battery";

    #[derive(Parser, Debug)]
    struct Harness {
        #[command(flatten)]
        opts: Opts,
        #[command(subcommand)]
        cmd: Cmd,
    }

    /// Answers queued in the order the verb will ask for them.
    struct Scripted {
        passphrases: Vec<&'static str>,
        secrets: Vec<&'static str>,
        asked: Vec<String>,
    }

    impl Scripted {
        fn new(secrets: &[&'static str]) -> Self {
            Self {
                passphrases: vec![PASS; 8],
                secrets: secrets.to_vec(),
                asked: Vec::new(),
            }
        }
    }

    impl Input for Scripted {
        fn passphrase(&mut self) -> Result<String> {
            self.asked.push("passphrase".into());
            Ok(self.passphrases.remove(0).to_owned())
        }
        fn new_passphrase(&mut self) -> Result<String> {
            self.asked.push("new passphrase".into());
            Ok(self.passphrases.remove(0).to_owned())
        }
        fn secrets(&mut self, labels: &[&str], _from_stdin: bool) -> Result<Vec<String>> {
            self.asked.extend(labels.iter().map(ToString::to_string));
            Ok(self.secrets.drain(..labels.len()).map(ToOwned::to_owned).collect())
        }
    }

    fn go(dir: &Path, input: &mut Scripted, args: &[&str]) -> Result<Out> {
        let parsed = Harness::try_parse_from(std::iter::once("vault").chain(args.iter().copied())).expect("args parse");
        run(dir, KdfParams::insecure_fast(), input, parsed.cmd)
    }

    fn fresh() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        go(dir.path(), &mut Scripted::new(&[]), &["init"]).unwrap();
        dir
    }

    /// Everything a verb showed, text and JSON together.
    fn shown(out: &Out) -> String {
        format!("{}\n{}", out.text, out.json)
    }

    #[test]
    fn secrets_have_no_flag_to_arrive_through() {
        for args in [
            &["add", "login", "--title", "G", "--origin", "g.test", "--password", "hunter2"][..],
            &["add", "card", "--title", "V", "--exp", "04/29", "--number", "4242424242424242"],
            &["add", "card", "--title", "V", "--exp", "04/29", "--cvc", "123"],
            &["add", "login", "--title", "G", "--origin", "g.test", "--totp", "JBSWY3DPEHPK3PXP"],
            &["init", "--passphrase", PASS],
            &["show", "G", "--reveal"],
            &["reveal", "G"],
        ] {
            assert!(
                Harness::try_parse_from(std::iter::once("vault").chain(args.iter().copied())).is_err(),
                "{args:?} parsed"
            );
        }
    }

    #[test]
    fn a_login_needs_a_site() {
        assert!(Harness::try_parse_from(["vault", "add", "login", "--title", "G"]).is_err());
    }

    #[test]
    fn the_full_life_of_a_login_never_shows_its_password_or_seed() {
        let dir = fresh();
        let mut input = Scripted::new(&["hunter2-PASSWORD", "JBSWY3DPEHPK3PXP"]);
        let added = go(
            dir.path(),
            &mut input,
            &[
                "add",
                "login",
                "--title",
                "GitHub",
                "--origin",
                "https://github.com/login",
                "--origin",
                "gist.github.com",
                "--username",
                "ada",
                "--totp",
            ],
        )
        .unwrap();
        assert_eq!(input.asked, ["passphrase", "Password", "Authenticator seed or otpauth:// URI"]);
        assert_eq!(added.json["added"]["title"], "GitHub");
        assert_eq!(added.json["added"]["has_totp"], true);

        let list = go(dir.path(), &mut Scripted::new(&[]), &["list", "--json"]).unwrap();
        assert_eq!(list.json["items"][0]["origins"], json!(["https://gist.github.com", "https://github.com"]));
        assert_eq!(list.json["items"][0]["detail"], "ada");
        let show = go(dir.path(), &mut Scripted::new(&[]), &["show", "github"]).unwrap();
        assert!(
            show.text.contains("2FA seed  stored") && show.text.contains("gist.github.com, github.com"),
            "{}",
            show.text
        );

        for out in [&added, &list, &show] {
            for secret in ["hunter2-PASSWORD", "JBSWY3DPEHPK3PXP", PASS] {
                assert!(!shown(out).contains(secret), "{secret} leaked: {}", shown(out));
            }
        }

        // The stored item does hold them, so the broker can fill.
        let stored = Vault::unlock(dir.path(), PASS).unwrap().find("GitHub").unwrap();
        let Body::Login(login) = stored.body else { panic!("login") };
        assert_eq!(login.password.expose(), "hunter2-PASSWORD");
        assert_eq!(login.totp.unwrap().code_at(59).len(), 6);
    }

    #[test]
    fn a_card_shows_only_its_last_four_digits() {
        let dir = fresh();
        let added = go(
            dir.path(),
            &mut Scripted::new(&["4242 4242 4242 4242", "987"]),
            &["add", "card", "--title", "Visa", "--holder", "Ada Lovelace", "--exp", "4/2029"],
        )
        .unwrap();
        let list = go(dir.path(), &mut Scripted::new(&[]), &["list", "--kind", "card"]).unwrap();
        assert!(list.text.contains("•••• 4242 exp 04/29") && list.text.contains("any site"), "{}", list.text);
        // The random id and the timestamp are digits too: take them out before
        // looking for the three-digit security code.
        let item = Vault::unlock(dir.path(), PASS).unwrap().find("Visa").unwrap();
        for out in [&added, &list] {
            let visible = shown(out)
                .replace(&item.id.to_string(), "")
                .replace(&item.id.to_string()[..8], "")
                .replace(&item.updated_at.to_string(), "");
            assert!(!visible.contains("4242424242424242") && !visible.contains("987"), "{visible}");
        }
        assert!(go(dir.path(), &mut Scripted::new(&[]), &["list", "--kind", "login"])
            .unwrap()
            .text
            .contains("No items"));
    }

    #[test]
    fn bad_flags_are_rejected_before_any_secret_is_asked_for() {
        let dir = fresh();
        for args in [
            &["add", "card", "--title", "V", "--exp", "April 2029"][..],
            &["add", "card", "--title", "V", "--exp", "04/29", "--origin", "ftp://shop.test"],
            &["add", "login", "--title", "G", "--origin", "http://example.com"],
        ] {
            let mut input = Scripted::new(&["4242424242424242", "123"]);
            assert!(go(dir.path(), &mut input, args).is_err(), "{args:?}");
            assert!(input.asked.is_empty(), "{args:?} asked for {:?} first", input.asked);
        }
    }

    #[test]
    fn an_invalid_secret_stores_nothing() {
        let dir = fresh();
        let bad_card = go(
            dir.path(),
            &mut Scripted::new(&["4242424242424241", "123"]),
            &["add", "card", "--title", "V", "--exp", "04/29"],
        );
        assert!(bad_card.unwrap_err().to_string().contains("check digit"));
        let bad_seed = go(
            dir.path(),
            &mut Scripted::new(&["pw", "not a seed!"]),
            &["add", "login", "--title", "G", "--origin", "g.test", "--totp"],
        );
        assert!(bad_seed.is_err());
        assert_eq!(go(dir.path(), &mut Scripted::new(&[]), &["status"]).unwrap().json["logins"], 0);
    }

    #[test]
    fn rm_previews_until_confirmed() {
        let dir = fresh();
        go(
            dir.path(),
            &mut Scripted::new(&["pw"]),
            &["add", "login", "--title", "Bank", "--origin", "bank.test"],
        )
        .unwrap();
        let preview = go(dir.path(), &mut Scripted::new(&[]), &["rm", "Bank"]).unwrap_err().to_string();
        assert!(preview.contains("would delete login `Bank`") && preview.contains("--confirm"), "{preview}");
        assert_eq!(go(dir.path(), &mut Scripted::new(&[]), &["status"]).unwrap().json["logins"], 1);
        go(dir.path(), &mut Scripted::new(&[]), &["rm", "Bank", "--confirm"]).unwrap();
        assert_eq!(go(dir.path(), &mut Scripted::new(&[]), &["status"]).unwrap().json["logins"], 0);
        assert!(go(dir.path(), &mut Scripted::new(&[]), &["rm", "Bank", "--confirm"]).is_err());
    }

    #[test]
    fn a_wrong_passphrase_and_a_missing_vault_fail_with_a_next_step() {
        let dir = fresh();
        let mut wrong = Scripted::new(&[]);
        wrong.passphrases = vec!["not the passphrase"];
        assert!(go(dir.path(), &mut wrong, &["list"]).unwrap_err().to_string().contains("wrong passphrase"));

        let empty = tempfile::tempdir().unwrap();
        let mut input = Scripted::new(&[]);
        let err = go(empty.path(), &mut input, &["list"]).unwrap_err().to_string();
        assert!(err.contains("th vault init"), "{err}");
        assert!(input.asked.is_empty(), "no passphrase prompt for a vault that isn't there");
        assert_eq!(go(empty.path(), &mut Scripted::new(&[]), &["status", "--json"]).unwrap().json["exists"], false);
        assert!(go(dir.path(), &mut Scripted::new(&[]), &["init"])
            .unwrap_err()
            .to_string()
            .contains("already exists"));
    }

    #[test]
    fn passwd_replaces_the_passphrase() {
        let dir = fresh();
        let mut input = Scripted::new(&[]);
        input.passphrases = vec![PASS, "a whole new passphrase"];
        go(dir.path(), &mut input, &["passwd"]).unwrap();
        assert!(Vault::unlock(dir.path(), PASS).is_err());
        assert!(Vault::unlock(dir.path(), "a whole new passphrase").is_ok());
    }

    #[test]
    fn lastpass_import_dry_runs_without_a_passphrase_then_stores() {
        let dir = fresh();
        let csv = dir.path().join("export.csv");
        std::fs::write(
            &csv,
            "url,username,password,totp,extra,name,grouping,fav\n\
             https://github.com,ada,gh-PASSWORD,,,GitHub,,0\n\
             http://sn,,,,\"NoteType:Credit Card\nName on Card:Ada\nNumber:4242424242424242\nSecurity Code:123\nExpiration Date:April,2029\",Visa,,0\n\
             http://sn,,,,free text,Note,,0\n",
        )
        .unwrap();
        let file = csv.to_str().unwrap();

        let mut input = Scripted::new(&[]);
        let dry = go(dir.path(), &mut input, &["import", "lastpass", file, "--dry-run"]).unwrap();
        assert!(input.asked.is_empty());
        assert_eq!(
            (&dry.json["logins"], &dry.json["cards"], &dry.json["skipped"][0]["name"]),
            (&json!(1), &json!(1), &json!("Note"))
        );
        assert_eq!(
            go(dir.path(), &mut Scripted::new(&[]), &["status"]).unwrap().json["logins"],
            0,
            "a dry run stores nothing"
        );

        let real = go(dir.path(), &mut Scripted::new(&[]), &["import", "lastpass", file]).unwrap();
        assert!(real.text.contains("Delete it now"), "{}", real.text);
        assert!(!shown(&real).contains("gh-PASSWORD") && !shown(&real).contains("4242424242424242"));
        let status = go(dir.path(), &mut Scripted::new(&[]), &["status"]).unwrap();
        assert_eq!((&status.json["logins"], &status.json["cards"]), (&json!(1), &json!(1)));
        assert!(go(dir.path(), &mut Scripted::new(&[]), &["import", "lastpass", "/no/such/file.csv"]).is_err());
    }

    #[test]
    fn doctor_reports_then_fixes_a_sync_conflict() {
        let dir = fresh();
        assert_eq!(go(dir.path(), &mut Scripted::new(&[]), &["doctor"]).unwrap().json["healthy"], true);
        go(
            dir.path(),
            &mut Scripted::new(&["pw"]),
            &["add", "login", "--title", "Bank", "--origin", "bank.test"],
        )
        .unwrap();
        let id = Vault::unlock(dir.path(), PASS).unwrap().find("Bank").unwrap().id;
        let items = dir.path().join("items");
        std::fs::copy(items.join(format!("{id}.enc")), items.join(format!("{id} (conflicted copy).enc"))).unwrap();

        let report = go(dir.path(), &mut Scripted::new(&[]), &["doctor"]).unwrap();
        assert_eq!(report.json["conflicts"][0]["kind"], "identical copy");
        assert!(report.text.contains("th vault doctor --fix"), "{}", report.text);
        let fixed = go(dir.path(), &mut Scripted::new(&[]), &["doctor", "--fix"]).unwrap();
        assert_eq!(fixed.json["conflicts"][0]["action"], "deleted");
        assert_eq!(go(dir.path(), &mut Scripted::new(&[]), &["doctor"]).unwrap().json["healthy"], true);
    }

    #[test]
    fn stdin_secrets_must_be_exactly_one_line_each() {
        assert_eq!(split_lines("pw\r\nSEED\n", &["Password", "Seed"]).unwrap(), ["pw", "SEED"]);
        assert_eq!(
            split_lines("  spaced pw  \n", &["Password"]).unwrap(),
            ["  spaced pw  "],
            "inner and leading spaces are part of a password"
        );
        assert!(split_lines("pw\n", &["Password", "Seed"]).is_err());
        assert!(split_lines("pw\nextra\n", &["Password"]).is_err());
        assert!(split_lines("", &["Password"]).is_err());
    }

    #[test]
    fn every_verb_reports_its_json_flag() {
        let parse = |args: &[&str]| Harness::try_parse_from(std::iter::once("vault").chain(args.iter().copied())).unwrap().cmd;
        for args in [
            &["init", "--json"][..],
            &["status", "--json"],
            &["list", "--json"],
            &["ls", "--json"],
            &["show", "x", "--json"],
            &["rm", "x", "--json"],
            &["remove", "x", "--json"],
            &["doctor", "--json"],
            &["passwd", "--json"],
            &["path", "--json"],
            &["import", "lastpass", "f.csv", "--json"],
            &["add", "login", "--title", "t", "--origin", "o.test", "--json"],
            &["create", "card", "--title", "t", "--exp", "1/30", "--json"],
            &["add", "address", "--title", "t", "--line1", "1 Main St", "--json"],
        ] {
            assert!(wants_json(&parse(args)), "{args:?}");
        }
        assert!(!wants_json(&parse(&["list"])));
    }

    #[test]
    fn the_passphrase_file_flag_works_on_any_verb() {
        let parsed = Harness::try_parse_from(["vault", "list", "--passphrase-file", "/tmp/p"]).unwrap();
        assert_eq!(parsed.opts.passphrase_file, Some(PathBuf::from("/tmp/p")));
    }
}
