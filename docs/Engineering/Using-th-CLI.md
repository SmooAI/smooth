# Using the `th` CLI

> **Audience:** humans + Claude Code working in either `smooth/` or `smooai/`.
> **TL;DR:** `th` is the daily-driver CLI for everything Smoo. Reach for it before `curl`, before web-app point-and-click, before opening Supabase Studio. If a workflow doesn't have a `th` subcommand yet, that's a [missing-feature pearl](#extending-th-add-it-when-its-missing), not a reason to fall back to shell scripts.

---

## 1. What `th` actually is

`th` is the single Rust binary built from this repo (`crates/smooth-cli/`). It bundles:

| Layer                      | Subcommand surface                                | Backed by                                                            |
| -------------------------- | ------------------------------------------------- | -------------------------------------------------------------------- |
| **Local pearl tracking**   | `th pearls …`                                     | SQLite at `~/.smooth/pearls.db`, rows scoped by project              |
| **Jira sync**              | `th jira sync`                                    | Atlassian REST + the pearl store                                     |
| **Smoo AI platform**       | `smoo …` (= `th smoo …`)                          | `https://api.smoo.ai` (auth via JWT at `~/.smooth/auth/smooai.json`) |
| **Provider auth**          | `th model …` / `th providers …`                   | LLM provider credentials at `~/.smooth/providers.json`               |
| **Operator orchestration** | `th up`, `th run`                                 | Big Smooth daemon; operatives as host subprocesses                   |
| **Coding TUI**             | `th` (no args) or `th code`                       | smooth-code crate, ratatui                                           |
| **Worktree helpers**       | `th worktree create/list/merge/remove`            | git plumbing                                                         |
| **MCP / plugins / skills** | `th mcp`, `th plugin`, `th skills`                | TOML manifests under `~/.smooth/`                                    |
| **Service ops**            | `th service`, `th doctor`, `th cache`, `th audit` | local launchd / systemd, `~/.smooth/`                                |

Run `th --help` and `th <command> --help` liberally — every subcommand is self-documenting. Append `ai` to any command path (`smoo org ai`, `th pearls ai`, bare `th ai`) for a generated markdown guide built for humans and AI agents alike. The full interface contract — verbs, flags, output, color — is codified in [`CLI-Spec.md`](CLI-Spec.md) and partly enforced by tests.

### 1a. The `smoo` namespace (pearl th-fc32d9)

`th` is two products in one binary: a standalone local agent tool that needs no
account, and the Smoo AI platform CLI. Since th-fc32d9 the delineation is
explicit in the command tree:

- **Everything that talks to smoo.ai lives under `th smoo …`** — `auth`,
  `api`, `admin`, `agents`, `crm`, `config`, `orgs`, `knowledge`, `files`,
  `testing`, `branding`, `llm`, `search`, `crawl`, `notify`, and the rest of
  the platform surface. Everything under the node authenticates via
  `smoo auth login`; everything outside it works offline.
- **`smoo` is the same binary under its platform name.** Installers drop a
  `smoo → th` symlink next to the binary and `th` dispatches on argv[0], so
  `smoo agents list`, `smoo crm contacts list`, `smoo auth login` are the
  customer-facing spellings with zero extra keystrokes.
- **Old top-level spellings still parse** (`smoo config`, `smoo crm`, `smoo api …`,
  `smoo auth`, …) as _hidden_ compat aliases — existing docs, hooks, and muscle
  memory keep working, but `--help` shows the clean split. New docs and skills
  should use the `smoo …` spelling; this document was swept to it (pearl
  th-845c06). The old `th <resource>` spellings remain hidden compat aliases.
- **CLI ↔ hosted-MCP parity is partial — nothing enforces it.** Many read
  surfaces on mcp.smoo.ai have a CLI twin — `smoo analytics`, `smoo campaigns`
  (send is preview-first; real send needs `--confirm`, suppression stays
  server-side), `smoo drip`, `smoo audiences`, `smoo files search|summarize`,
  `smoo heypage versions|rollback|source|content|preview|design-edit|image search|image generate`
  (the `site_*` tools), `smoo blog list|get|create|update|publish|unpublish|delete|image search|generate|import`
  (the `blog_*` tools; `delete` confirms unless `--yes`),
  `smoo api observability metrics` + `web-vitals`, `smoo integrations`,
  `smoo calendar list|events|find-time|block` (the `calendar_*` tools, as you;
  deletes, RSVPs and invitations confirm unless `--yes`),
  `smoo calling list|get|voicemails|usage|place` (the calling tools; `place`
  confirms by typing the number back, then opens your softphone — nothing rings
  until you press Call), `smoo drive search|read` (`drive_search`/`drive_read`,
  as you), `smoo work jira import|status` (`jira_import_*`; `import` confirms
  unless `--yes`), and the one-offs (`forms`, `gbp`, `search-console`,
  `sheets`, `workforce`). Pearl trail: th-739bb1 / th-b1f09c / th-088c93 /
  th-a5d991 / SMOODEV-3531 / SMOODEV-3537 / SMOODEV-3545. **As of SMOODEV-3545
  the gaps named here are closed** — calling, Drive and Jira import were the
  last ones listed; nothing enforces parity, so re-derive the list with the
  `/surface-parity` skill in the smooai repo before claiming it is complete.
  The image `generate` verbs (`blog image generate`, `heypage image generate`)
  call a PAID model and are never auto-retried — a timeout means "unknown", so
  check before re-running. `heypage design-edit` takes minutes and usually
  outlives the 15 s gateway: a timeout there means the edit is still running —
  check `heypage versions` / `source get` rather than re-issuing it.
- **The `th agent`/`th agents` collision is gone**: the machine-local mailbox
  registry owns bare `th agent`, the platform agents live at `smoo agents`
  (where the singular `smoo agent` aliases the plural, per the normalize rule).

### 1b. `th harness` — harness manifests + per-provider toolbox setup

**Manifests (pearl th-0f6126).** Every coding agent CLI SmoothFlow can launch
is a TOML manifest ([Harness-Manifests.md](Harness-Manifests.md)) — built-in
`claude`, `opencode`, `codex`, `th-code`, plus anything under
`~/.smooth/harnesses/`, the project's `.smooth/harnesses/`, or a `th pkg`
package's `harness/<name>/harness.toml`:

```bash
th harness list [--all] [--json]   # picker order, resolved binary (● installed / ○ not, with the reason); --all shows hidden
th harness show <name> [--json]    # origin, binary, the full TOML
th harness hide codex              # drop it from every picker (manifest stays)
th harness unhide codex
th harness order th-code claude    # these first, in this order; the rest follow
th harness add ./aider.toml        # validate + copy into ~/.smooth/harnesses/aider.toml
th harness add owner/repo[/subdir][#ref]   # same, from a GitHub repo's harness.toml / harness/<name>/harness.toml
th harness add --agentic mycli [--binary mycli] [--docs <url>] [--iterations 3] [--force] [--install-unverified] [--model m]
                                   # Big Smooth probes --help, drafts the manifest, VALIDATES it on a private engine
                                   # (launch → idle, steer, kill+resume), iterates, installs, reports what it could not prove.
                                   # Needs a provider: you're offered the Smoo AI Gateway or your own key (th-473294)
```

**Does it work here? (pearl th-3cabf6).** `list` says a binary resolves;
`doctor` says whether a SmoothFlow session on it will behave — read-only, it
never installs, trusts a hook dialog or logs in:

```bash
th harness doctor                  # every manifest: ● works / ◐ degraded (why + the one fix) / ○ not installed
th harness doctor codex -v         # one harness, every check shown
th harness doctor --json           # {harnesses:[{name, verdict, reason, fix, binary, app_binary, cmux_shim, version, checks}]}
```

Checks: the binary SmoothFlow runs and whether `which` returns a cmux shim
instead; `--version`; whether it resolves under the SmoothFlow app's launchd
PATH (`/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin` + `prefer_paths`), not
just your shell's — including a `#!/usr/bin/env node` script whose `node` the
app cannot see; hooks installed **and trusted** (Codex's "Hooks need review",
a stale smooth-agent plugin without the flow hook, an OpenCode plugin without
the generic `event` hook); whether the daemon reports go to is listening; and
sign-in from env keys / credential files. The SmoothFlow daemon runs the same
checks, and every picker badges a degraded harness with its fix
([SmoothFlow.md § Harness list + prefs](../Architecture/SmoothFlow.md#harness-list--prefs), th-51bf88).
Every manifest also passes the conformance contract in CI — see
[Harness-Manifests.md § Supporting a harness](Harness-Manifests.md#supporting-a-harness--the-conformance-contract).

`list`/`show` read the files directly (with the daemon's order/hide prefs
when it runs); `hide`/`unhide`/`order` write the prefs through the daemon
(`PUT /api/flow/harnesses/prefs`), which then updates every picker via
`flow.harnesses`. `th flow new --kind <any name>` launches it.

**Toolbox setup (pearl th-19dac1).** One idempotent command sets up (or
updates) each coding harness with the smooth toolbox:

```bash
th harness enable claude-code   # smooth-agent plugin install/update (claude CLI),
                                # MCP server, statusline check
th harness enable codex         # MCP server + plugin state detection + SmoothFlow flow hooks
                                # key-merged into ~/.codex/hooks.json (Codex ≥ 0.153, th-4ad334)
                                # + ~/.smooth in [sandbox_workspace_write].writable_roots so
                                # th pearls / th agent can write under the workspace-write sandbox
th harness enable opencode      # MCP server + shared-skill symlinks (~/.opencode/skills)
                                # + the lifecycle plugin (~/.config/opencode/plugins/smooth-agent.js):
                                # every OpenCode session registers on the th-mail bus with
                                # working/idle/offline presence (pearl th-cc50cd); in OpenCode 2
                                # also mail delivery and the /msg agent list (SMOODEV-4292)
th harness enable cursor        # MCP server (~/.cursor/mcp.json) + rules → ~/.cursor/rules/smooth-agent/*.mdc
th harness enable antigravity   # MCP server + plugin (hooks, mail delivery) in ~/.gemini/config/plugins
                                # + lets `agy` run `th msg` and `th agent` outside its sandbox unasked
th harness enable all
th harness status               # per-harness: MCP ok/stale/missing, plugin, skills, statusline,
                                # codex hooks + sandbox root, cursor rules
th harness disable <provider>   # removes ONLY what smooth wrote (MCP entry + the th pkg rendering
                                # for that harness: skills, hooks, config keys, AGENTS.md section)
```

`enable` is the install AND the update command — re-run it after upgrading
`th` or the plugin. All writes are preserving (user config keys, comments and
key order survive; a `th prime` you already had in `~/.codex/hooks.json` is
never ours to remove); `disable` never touches user-owned entries. Since
th-55b2c7 the Codex/OpenCode/Cursor half is sugar for `th pkg install
<smooth-agent checkout> --harness <x>` (§1c) — skills, hooks overlays, rules,
the OpenCode lifecycle plugin and their provenance come from `th pkg`;
`th harness` keeps the MCP entry and the per-harness extras. The checkout is
the path of a previous `th pkg install <path>` of smooth-agent when it still
exists (a repo checkout), else the Claude plugin cache. The write kill switch for `th mcp serve` is
`SMOOTH_MCP_ALLOW_WRITE=0` (th-1d5ca8).

### 1c. `th pkg` — one package, N harness renderings (EPIC th-55b2c7)

A package is a Claude Code plugin checkout used as the shared core
(`.claude-plugin/plugin.json`, `skills/`, `commands/`, `agents/`, `hooks/`,
`.mcp.json`, plus `rules/*.md`) with per-harness overlays under
`harness/<name>/`. `install` renders each harness's NATIVE shape and records
every written path (+ sha256) and every owned config key in
`~/.smooth/pkg/index.toml`. Full layout + rules:
[`Harness-Packages.md`](Harness-Packages.md).

```bash
th pkg install ./claude-plugins/smooth-agent --harness all   # path, copied to ~/.smooth/pkg/cache
th pkg install ./claude-plugins/smooth-agent --harness codex,cursor   # a comma list
th pkg install SmooAI/smooth/claude-plugins/smooth-agent#v1  # owner/repo[/subdir][#ref] (git clone --depth 1)
th pkg install ./repo-with-marketplace                       # .claude-plugin/marketplace.json → every plugin
th pkg install https://x.dev/marketplace.json                # remote marketplace
th pkg list                                                  # name, version, harnesses, source
th pkg status [name]                                         # drift (hash/link/key), customization points per harness
th pkg rm <name>                                             # removes exactly what the index says we own
th pkg init [dir]                                            # scaffold core + harness/ overlays
```

What each harness gets: **claude-code** → handed to Claude's own plugin
system (`enabledPlugins` + `extraKnownMarketplaces` in `~/.claude/settings.json`;
the repo's marketplace when it has one, else a composed copy under the local
`th-pkg` directory marketplace, with core + overlay `hooks.json` key-merged)
plus `rules/` → `~/.claude/rules/<pkg>/`; **codex** → skills symlinked into
`~/.codex/skills`, MCP into `[mcp_servers.*]`, `harness/codex/config.toml`
key-merged, `harness/codex/hooks.json` key-merged into `~/.codex/hooks.json`,
`rules/` → a `<!-- th-pkg:<pkg> -->` managed section in `~/.codex/AGENTS.md`;
**opencode** → skills into `~/.opencode/skills`, MCP into `mcp.*`,
`harness/opencode/` linked into `~/.config/opencode/plugins/`, `rules/`
→ a managed section in `~/.config/opencode/AGENTS.md`; **cursor** → `rules/`
→ `~/.cursor/rules/<pkg>/*.mdc` (Cursor frontmatter) + MCP into
`~/.cursor/mcp.json`; **every** install also links skills into
`~/.smooth/skills` for `th` itself. Hooks are never translated between
harnesses (a `hooks.json` overlay is an explicit per-harness shim). `--harness`
takes a comma list or `all`; a harness that isn't installed is skipped with a
note. M1 details (merge rules, `.mdc` rendering, the managed section
contract): [`Harness-Packages.md`](Harness-Packages.md#m1--overlays-that-merge-instead-of-replace).

### 1d. `th settings` — machine settings for Smooth (pearl th-f95ecf)

Smooth's knobs used to be `SMOOTH_*` environment variables you could only find
by reading code. `th settings` puts the user-facing ones in one machine-global
file, `~/.smooth/settings.toml` (`$SMOOTH_HOME/settings.toml` when set), over a
typed registry (`smooth_policy::settings::REGISTRY`) that the daemon and the
tools read through. It is **not** `th config`: that spelling is the compat
alias for `smoo config`, the Smoo AI platform config server.

```bash
th settings list [--json]            # every key: value, source (env/file/default), default, restart
th settings show <key> [--json]      # alias: get. Plain stdout is just the value
th settings set <key> <value> [--json]
th settings unset <key> [--json]     # back to the default
th settings explain <key> [--json]   # type, allowed values, env var, who reads it, how to apply
th settings path [--json]
th settings ai                       # the generated guide, for handing to an agent
```

| Key                 | Type                                  | Default                   | Legacy env var             | Read by |
| ------------------- | ------------------------------------- | ------------------------- | -------------------------- | ------- |
| `auto_mode`         | enum: bypass, accept-edits, ask, deny | `bypass`                  | `SMOOTH_AUTO_MODE`         | daemon  |
| `cloud_memory`      | bool                                  | `false`                   | `SMOOTH_CLOUD_MEMORY`      | daemon  |
| `daemon.prefer_own` | bool                                  | `false`                   | `SMOOTH_PREFER_OWN_DAEMON` | th      |
| `egress.allowlist`  | list                                  | unset (no egress proxy)   | `SMOOTH_EGRESS_ALLOWLIST`  | daemon  |
| `fast_mode`         | bool                                  | `false`                   | `SMOOTH_FAST_MODE`         | daemon  |
| `model`             | string                                | unset (routing decides)   | `SMOOTH_AGENT_MODEL`       | daemon  |
| `relay.enabled`     | bool                                  | `true`                    | `SMOOTH_RELAY`             | daemon  |
| `relay.url`         | string                                | `wss://relay.smoo.ai/ws`  | `SMOOTH_RELAY_URL`         | daemon  |
| `sandbox.enabled`   | bool                                  | `false`                   | `SMOOTH_SANDBOX`           | tools   |
| `tailscale.serve`   | bool                                  | `false`                   | `SMOOTH_TAILSCALE_SERVE`   | daemon  |
| `vault.path`        | string                                | unset (`~/.smooth/vault`) | `SMOOTH_VAULT_PATH`        | th      |

Every key except `daemon.prefer_own` is read when Big Smooth starts, so `set`
ends with `restart Big Smooth to apply: th down && th up`. `daemon.prefer_own`
is read by `th` itself the next time it would start a daemon (see §1e).

The file is plain nested TOML; `set` writes through `toml_edit`, so comments
and keys this build doesn't know survive, and it is written 0600:

```toml
# ~/.smooth/settings.toml
auto_mode = "accept-edits"

[sandbox]
enabled = true # corp laptop

[egress]
allowlist = ["defaults", "corp.internal"]
```

Rules worth knowing:

- **Precedence is env var > file > default.** The legacy env var still wins,
  so `SMOOTH_SANDBOX=1 th up` and every bench/e2e recipe work unchanged. A
  set-but-empty env var counts as set, exactly as before. The `env` source
  shown by `th settings` reflects **your shell**; Big Smooth sees the env it
  was launched with, and `set` warns when the key's env var is set in the
  shell.
- **Validation:** unknown keys are refused with a closest match (`sandbox` →
  `sandbox.enabled`). Bools take true/false, 1/0, yes/no or on/off; lists take
  comma-separated entries (`unset` turns a list off, an empty list is
  refused). A hand-edited value of the wrong type is ignored (falls back to the
  default) and reported by `list` / `show`; a malformed file is ignored by the
  daemon, and `set` refuses to overwrite it.
- **Secrets never go here.** Tokens, API keys and credentials stay env-only or
  in their own 0600 stores. Internal path overrides (`SMOOTH_*_DB`, `*_FILE`)
  and test hooks stay env-only too.
- **Agents can read, not write, from MCP:** `th mcp serve` exposes a read-only
  `settings_list` tool returning the same JSON as `th settings list --json`.
  Big Smooth's own fs tools are denied `~/.smooth/settings.toml` (it holds the
  sandbox and egress posture), and so is the opt-in kernel sandbox.
- **Adding a key:** add a `SettingDef` to `REGISTRY` (sorted; a test enforces
  it), swap the call site's `std::env::var("SMOOTH_X")` for
  `smooth_policy::settings::raw("x")` (it returns the env-var string shape, so
  the call site's parsing is unchanged), and add a test feeding the call
  site's pure core through `Resolver::new(env, SettingsFile::parse(..))`.

### 1d-2. `th vault` — credentials an agent can use but never read (ADR-015)

A local, encrypted vault for logins, authenticator (2FA) seeds, cards and
addresses. It lives in `~/.smooth/vault/`, one encrypted file per item. Alias:
`th vaults`. Design and threat model:
[ADR-015](../Decisions/ADR-015-smooth-vault.md).

```bash
th vault init                          # create it; prompts for a passphrase (8+ characters)
th vault status [--json]               # where it is and what it holds
th vault add login --title GitHub --origin github.com --username you [--totp]
th vault add card --title Visa --holder "Your Name" --exp 04/29 [--origin shop.example]
th vault add address --title Home --line1 "1 Main St" --city Columbus --region OH --postal-code 43004 --country US
th vault list [--kind login|card|address] [--json]
th vault show <title|id>  [--json]
th vault rm <title|id> --confirm       # without --confirm it only previews
th vault import lastpass export.csv [--dry-run]
th vault doctor [--fix]                # unreadable files and sync-conflict copies
th vault passwd                        # change the passphrase
th vault path
```

- **Secrets are never flags.** `add login` prompts for the password (and the
  seed with `--totp`); `add card` prompts for the number and security code.
  For scripts, `--stdin` reads them one per line in that order. The passphrase
  is prompted for, or read with `--passphrase-file <path>`.
- **Nothing prints a secret.** There is no reveal command. `list` and `show`
  give the title, sites, username and a card's last four digits; `--json`
  carries the same fields.
- **Sites are exact.** `--origin github.com` means `https://github.com` and
  nothing else: not `gist.github.com`, not `github.com.evil.test`. Repeat
  `--origin` for each site a login is used on. A card or address with no
  `--origin` may be offered on any site, always behind an approval.
- **2FA seeds** take the base32 seed or the `otpauth://` link behind the QR
  code. The seed is part of the login, so it syncs with it.
- **Sync between machines:** `th settings set vault.path ~/Dropbox/smooth-vault`
  (or a Google Drive / iCloud Drive / Syncthing folder) on each machine, and
  use the same passphrase. If two machines edit one item while offline, the
  provider leaves a conflict copy; `th vault doctor --fix` keeps the newer.
- **LastPass:** export from Account Options → Advanced → Export, run
  `import lastpass` (try `--dry-run` first; it needs no passphrase), then
  delete the CSV, which is plaintext. Logins, 2FA seeds, cards and addresses
  come across; other secure notes are listed as skipped.
- **A lost passphrase cannot be recovered.**
- **Not yet:** agents filling a tab from the vault. That needs the daemon
  broker and approval (Touch ID, phone), which are later phases of
  SMOODEV-4276.

### 1e. Who runs the daemon, and mixed versions (ADR-012)

There is one Big Smooth daemon per machine. Which program provides it depends on
whether the desktop app is installed. A live daemon at the address in
`~/.smooth/daemon.addr` is always used, whoever started it. These rules apply
only when nothing is serving yet:

| Big Smooth.app (`~/Applications` or `/Applications`) | What `th up` / `th code` do                         |
| ---------------------------------------------------- | --------------------------------------------------- |
| not installed (Linux, servers, CLI-only Macs)        | start `th`'s own daemon, as before                  |
| installed and running                                | wait for the app's daemon; never start a second one |
| installed, not running                               | launch the app (`open`), then use its daemon        |
| any, with `daemon.prefer_own` set                    | start `th`'s own daemon (headless Macs, dev setups) |

`th settings set daemon.prefer_own true` (or `SMOOTH_PREFER_OWN_DAEMON=1`) opts
out. `SMOOTH_ALLOW_SECOND_DAEMON=1` implies it. An explicit `SMOOTH_URL` is
always used as-is. `th up --foreground` and `th daemon` run a daemon in the
current process regardless.

The app bundles its own daemon and updates on its own schedule, so it can be
older than `th`. Clients don't assume a matching version. The daemon reports
what it can do:

```bash
curl -s http://$(cat ~/.smooth/daemon.addr)/api/capabilities
# {"version":"0.73.0","capabilities":["session.cwd","session.mode","session.workspaces"]}
```

`th code` checks this on every turn. When a capability is missing, only that
feature turns off, and `th code` says which version adds it and where to update:
from the app menu when the app owns the daemon, `brew upgrade th` when `th`
does. A daemon older than the endpoint reports no capabilities. `/status` shows
the daemon's version and capabilities. Unknown `/api/*` routes return a JSON 404
rather than the web UI.

| Capability           | Gates                                                  | Since  |
| -------------------- | ------------------------------------------------------ | ------ |
| `session.cwd`        | `/cd`, `/pwd`                                          | 0.73.0 |
| `session.mode`       | Plan/Auto toggle (shift+tab)                           | 0.73.0 |
| `session.workspaces` | launch-repo registration, `/workspace add`, shell PATH | 0.73.0 |

**Reading the `th code` transcript.** Your turns are a block: a coral `▌` bar
down the left edge, a `❯` prompt glyph, and bold text; Big Smooth's replies are
plain prose under his `Smooth:` label. Tool calls are indented and dim, so the
answer is what stands out. The shapes carry the difference on their own, so it
survives `NO_COLOR`. While a turn runs, a three-row animated Big Smooth sits
above the status bar with what he is doing (`thinking`, `running bash`,
`writing`) and the elapsed time. It animates at 5 fps, only borrows rows from the
streaming preview (never the input box), and disappears when the turn ends. It
is off under `NO_COLOR` and under reduced motion: `TH_REDUCED_MOTION=1` (or
`SMOOTH_REDUCED_MOTION=1`).

Adding a capability: add it to `smooth_policy::daemon::CAPABILITIES` with the
version that first ships it, then gate the client feature on
`DaemonCapabilities::has`.

---

## 2. Auth — how `auth.smoo.ai` works

The Smoo AI platform uses a two-tier identity model that `th` mirrors exactly:

```
┌──────────────────────────┐         ┌────────────────────────┐
│ Dashboard user (B2C OAuth│         │ M2M client             │
│ — Supabase Google login) │         │ (client_id +           │
│                          │         │  client_secret)        │
└────────────┬─────────────┘         └────────────┬───────────┘
             │ planned (th-abc4e2)               │ today
             │                                   │
             ▼                                   ▼
   ┌────────────────────────────────────────────────────────┐
   │           https://auth.smoo.ai/token                    │
   │   OAuth2 token endpoint — accepts both grant types,     │
   │   returns a short-lived JWT (~60min) scoped to an org   │
   └────────────────────────────┬───────────────────────────┘
                                │
                                ▼
              JWT cached at ~/.smooth/auth/smooai.json
                                │
                                ▼
                ┌──────────────────────────────┐
                │   https://api.smoo.ai/…      │  ← all `smoo api` calls
                └──────────────────────────────┘
```

### Logging in today (M2M client_credentials)

```bash
smoo auth login --m2m                # interactive — prompts for client_id + secret (masked)
SMOOAI_CLIENT_ID=…  SMOOAI_CLIENT_SECRET=… smoo auth login --m2m   # env-driven (CI, scripts)
op read op://… | smoo auth login --client-id=… --client-secret-stdin   # secret on stdin
```

Credential resolution order (first present wins):

1. `--client-id` flag; `--client-secret-stdin` for the secret
2. `SMOOAI_CLIENT_ID` / `SMOOAI_CLIENT_SECRET` env vars
3. Interactive prompt (the secret is masked)

**Secrets never go on argv (SMOODEV-3606).** A value on the command line
is visible to every local user through `ps`, lands in shell history, and
gets copied into agent transcripts. `--client-secret <value>` and the
user flow's `--password <value>` are deprecated: hidden from `--help`,
still accepted, and they print a warning to stderr. Use
`--client-secret-stdin` / `--password-stdin` (one trailing newline is
stripped; empty input is refused), the env var, or the masked prompt.

The exchange happens against `https://auth.smoo.ai/token` with `grant_type=client_credentials` and `provider=client_credentials`. The response is a JWT (with org claims, role claims, expiration) that `th` stores at `~/.smooth/auth/smooai.json` and replays as `Authorization: Bearer …` on every `smoo api` call.

### Where client credentials come from

- **Web app**: Organization Settings → API Keys → "Create API key". The secret is shown **once**. Copy immediately or you'll regenerate.
- **`smoo api keys create`**: same thing from the CLI, **but** it currently requires a dashboard-user token (see [§4 "smoo admin" gap](#4-the-th-admin-gap-and-the-onboarding-collapse)). Today that means the web app is the practical source.

### Verifying you're logged in

```bash
smoo auth whoami
# Identity     client:bee846cc-...        ← the M2M client_id (or user:… if dashboard auth)
# Email        brent@smoo.ai
# Admin roles  super_admin (1)            ← present iff your client/user has admin grants
# Org          8be5f5fd-…  Smoo AI        ← the active org for subsequent calls
# Expires      59m left                   ← JWT TTL
# Stored at    /Users/brentrager/.smooth/auth/smooai.json
```

If you see `super_admin` in `Admin roles` you have _cross-org_ powers — every `smoo api` call will succeed against any org you target with `--org <id>`. Treat that token with the same care as a root AWS key.

### Refreshing a session (headless)

Every `smoo api *` call already refreshes an expired token silently in the request path, so you rarely need this. When you want to freshen the stored token **now** — before handing it to a script, or to confirm the session still resolves — use:

```bash
smoo auth refresh          # refresh the user session
smoo auth refresh --m2m    # refresh the M2M service-account session
```

It reuses the same silent-refresh path `smoo api` uses: a **user** session exchanges its Supabase refresh token; an **M2M** session re-mints via `client_credentials` from the stored client*id/secret (no browser, fully headless — M2M has no rotation and never needs a human). It's a no-op (and says so) when the token still has runway. There's no separate `refresh_token` to manage for M2M; the client secret \_is* the durable credential.

### Switching orgs

```bash
smoo org list                               # see what you have access to (alias of `smoo api orgs list`)
smoo org switch <id|name>                   # persist active org across every credential store
smoo org show                               # details of the active org
smoo api agents list --org <other-org-id>   # one-off override (no switch)
```

`smoo org` is the top-level alias for `smoo api orgs` — `list` / `switch` / `show`. `smoo auth whoami` prints a reminder of these.

#### Cross-org behavior depends on which session you're using

This is the part that trips people up. "Switching" and `--org`/`--org-id` mean different things for the two session types:

| Session                                                       | Active org               | Cross-org via `--org` / `--org-id`?                                                                                                                                                                          |
| ------------------------------------------------------------- | ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **User JWT** (`smoo config` default, `smoo api` user session) | set by `smoo org switch` | ✅ **Yes** — a master/super-admin is authorized over child orgs. Read/write child config with `--org-id <child>` and no switch.                                                                              |
| **M2M** (`--m2m`, and the whole `smoo admin config` surface)  | baked into the token     | ❌ **No** — the token is org-locked **server-side**. `--org <child>` → `403 Not authorized for this organization`, and `smoo org switch` is **cosmetic** for it (it changes local state the server ignores). |

Practical consequences:

- **Setting config values on a child org needs no switch** — `smoo config set KEY VALUE --org-id <child>` works on the user JWT (master admin authorized over children).
- **Creating a config _environment_ on an unwired child org** hits the M2M org-lock (`smoo admin config environments` is M2M / admin-scoped → 403 cross-org). Bootstrap a brand-new child env via the **deploy path** (`prepareSmooConfig` creates the env at deploy) rather than an admin env-create call.
- **To genuinely act _as_ another org's M2M identity**, use named profiles — `smoo auth profile` bundles a user + M2M identity per org; select with `--profile <name>` / `SMOOAI_PROFILE`.
- **Flag spelling**: `--org-id` and `--org` are interchangeable on both `smoo config` and `smoo admin config` (each accepts the other as an alias).

### Logout

```bash
smoo auth logout --m2m                             # deletes ~/.smooth/auth/smooai.json (idempotent)
```

### Provider auth is separate

**LLM provider** credentials (Anthropic, OpenAI, llm.smoo.ai, …) live at `~/.smooth/providers.json` and are managed through the model/cast surface (`th model`, `th cast models`) — a different file, lifecycle, and command tree from `auth.smoo.ai`.

`smoo auth login` is **Smoo AI identity**, not provider auth. (An earlier revision of this doc said the opposite; `smoo auth` became the single identity surface when the old `th api login`/`logout`/`whoami` verbs were removed — pearl th-16b0ca.)

### Where sessions are stored

Sessions live under `~/.config/smooth/auth/` (XDG): `profiles/<name>/{smooai-user.json,smooai.json}` for a named profile, or directly in `auth/` for the default one. `~/.smooth/auth/` is the pre-SMOODEV-1739 legacy tree, kept only as a migration backup.

Resolution lives in `smooth_policy::auth_paths` and runs at startup in **both** `th` and `smooth-daemon`, so Big Smooth and the `th` tool it shells out to always read the same credentials — whether the daemon was started by `th up`, launchd, or a bare `nohup smooth-daemon` (pearl th-16b0ca).

---

## 3. Daily `smoo api` reference — replace your curls

Everything under `api.smoo.ai` has a typed wrapper. **Stop writing `curl -H "Authorization: Bearer $JWT" https://api.smoo.ai/...`** — it skips auth refresh, doesn't pretty-print, ignores pagination, and goes stale every time the API changes.

### Orgs / membership

```bash
smoo api orgs list                                   # GET /organizations
smoo api orgs show                                   # active org details
smoo orgs update --name "Acme" --brand-voice @voice.md --primary-color '#00a3a3' [--yes|--dry-run]
                                                     # PATCH the org profile (needs org.branding.manage; SMOODEV-3612)
smoo api members list --org <id>                     # list seats
smoo api members invite '{"email":"x@y","role":"admin"}'
smoo api members invitations
smoo api members revoke <id> / resend <id>
# Teams (RBAC groupings that hold roles — SMOODEV-2645). Resolve teams by name
# or id, members by email, roles by name. set-members/set-roles are replace-all.
smoo api teams list                                  # teams + member/role counts
smoo api teams create "Sales" --description "..."
smoo api teams rename "Sales" "Revenue"
smoo api teams set-members "Revenue" jane@acme.com bob@acme.com
smoo api teams set-roles "Revenue" admin "Sales Rep"
smoo api teams delete "Revenue"
# CRM reminders (SMOODEV-2646). Target any CRM entity as TYPE:REF (contact,
# company, deal by name/email/uuid; task/proposal/funnel/custom_object by uuid).
# --at parses tomorrow / "next week" / "in 3 days" / 2h / 2026-08-01 / RFC3339.
smoo api crm remind contact:jane@acme.com --at tomorrow --note "follow up"
smoo api crm reminders list --mine                   # your pending, soonest first
smoo api crm reminders list --entity deal:"Acme renewal"
smoo api crm remind cancel <reminder-id>             # soft-cancel (also `reminders cancel`)
# Capture + bulk imports (SMOODEV-3611) — CLI twins of the copilot's crm.capture,
# crm.import_apply and contacts.import(_preview). Imports PREVIEW by default and
# write nothing until --apply; re-running is safe (upsert by email).
smoo api crm capture --company Acme --domain acme.com \
  --contact "Jane Doe <jane@acme.com>" --contact +13175550142 \
  --deal "Acme pilot" --amount 12000 --stage qualified --close-date 2026-12-01
smoo api crm contacts import-table leads.csv --map email=Email --map name="Full Name" \
  --map company=Company [--delimiter tab] [--skip-row 3]      # dry run: counts + skips
smoo api crm contacts import-table leads.csv --map email=Email --apply
smoo api crm contacts import-address-book --provider google  # preview a sample (user session)
smoo api crm contacts import-address-book --provider microsoft --apply
# Duplicate contacts (SMOODEV-3859, smooai ADR-139) — the AI merge queue, grouped
# by person. CLI twin of the copilot's crm.*_duplicate* tools and the hosted MCP
# crm_*_duplicate* tools. Needs crm.contacts.merge + CRM Pro. Merges and undo print
# the target and confirm (--yes for scripts, --dry-run to stop); each merge stays
# undoable from `history`.
smoo crm duplicates list [--limit 20] [--offset 0] [--include-different] [--json]
smoo crm dupes merge-group --keep <contact-id> <contact-id>... [--primary-email a@b.com] [--note "…"]
smoo crm duplicates approve <candidate-id> [--keep <contact-id>] [--primary-email a@b.com]
smoo crm duplicates reject <candidate-id> [--note "different people"]
smoo crm duplicates history [--status merged,auto_merged,rejected] [--json]
smoo crm duplicates undo <candidate-id>
# Super-admin org membership (SMOODEV-3291) — any org, no invitation. Needs the
# super_admin role (403 "requires the super_admin role" otherwise) and the
# internal `admin` build (`pnpm install:th`). --org-id is REQUIRED: these verbs
# never fall back to the active org. --email resolves to ONE exact match.
smoo admin members list   --org-id <org> [--json]
smoo admin members add    --org-id <org> --email jane@acme.com [--role admin] [--yes|--dry-run]
smoo admin members add    --org-id <org> --user-id <uuid> --role member
smoo admin members remove --org-id <org> --email jane@acme.com [--yes|--dry-run]
# add/remove print org + user + role + host, confirm on a TTY, and refuse off a
# TTY without --yes. `add` is idempotent: an existing member → "already a member".
# Product access overrides (SMOODEV-3714, API SMOODEV-3711) — grant or deny ONE
# feature to an org regardless of what it bought (pilots, MSA terms, comps).
# Super admin only; internal `admin` build. The org is a positional UUID.
smoo admin org overrides list <org-id> [--json]      # expired ones included
smoo admin org overrides set <org-id> crm --enabled --reason "Launch partner comp" \
  [--expires-at 2026-12-31T23:59:59Z] [--yes|--dry-run] [--json]
smoo admin org overrides set <org-id> telephony --enabled --reason "MSA pilot" \
  --included-voice-minutes 500 --overage-cents 3      # allowance flags: telephony only
smoo admin org overrides set <org-id> crm --disabled --reason "Churned"   # deny even if bought
smoo admin org overrides set <org-id> telephony --seats 10   # grant calling seats, keep the rest
smoo admin org overrides set <org-id> crm --permanent        # drop the expiry only
smoo admin org overrides set <org-id> telephony --clear-seats --clear-voice-allowance
smoo admin org overrides remove <org-id> crm [--yes|--dry-run]           # back to products
# set changes ONLY the flags you pass (SMOODEV-4052): it reads the stored
# override to preview before/after, then PATCHes just those fields, so an edit
# another admin makes while you confirm is not reverted (PUT only creates). Creating an override still needs --enabled or
# --disabled plus --reason. --seats / --clear-seats / allowance flags: telephony
# only (seats ≥ 1; calling capacity = max(seats, paid seats)). A lapsed stored
# expiry must be renewed with --expires-at or --permanent. Writes show org +
# before/after + host, confirm on a TTY, refuse off a TTY without --yes; a set
# that changes nothing sends no PUT. remove with no override → "nothing to
# remove", no DELETE.
# Per-org feature-flag rollout (SMOODEV-4052) — add/remove ONE org in a flag's
# org allowlist rule in the master org's config, in place. Uses the user
# session (`th auth login`); --environment is required (no default).
smoo admin config flag-org add    callVoicemailEnabled <org-id> --environment development [--yes|--dry-run]
smoo admin config flag-org remove callVoicemailEnabled <org-id> --environment development
# Edits only allowlist rules (when = orgId in/eq, value = true); other rules and
# `default` are untouched. No allowlist → one `orgs` rule is appended LAST (a
# rule above it that matches the org wins). A bare `false`/unset flag becomes a
# segment envelope with default false. Refuses: removing from a flag that is
# `true` for everyone, and any value it does not recognise. Prints before/after,
# confirms, and re-reads before the write (best effort: an edit landing between
# the re-read and the PUT can still be overwritten). The key is matched
# case/underscore-insensitively and written under its stored/declared name. An
# earlier deny rule naming the org is flagged: the org stays off.
# Never point it at production without the change being agreed.
# Parent/child org relationships (client-portal model). Parent defaults to
# the active org; --type defaults to `manages` (the platform convention).
smoo admin org link-child <child-org-id>             # link under active org
smoo admin org link-child <child-org-id> --parent <org> --type manages
smoo admin org children                              # list active org's children
smoo admin org unlink-child <child-org-id>           # delete the relationship
```

### Agents (chat agents owned by an org)

```bash
smoo api agents list                                 # active org
smoo api agents show <agent-id>
smoo api agents summary <agent-id>                   # config + status snapshot
smoo api agents create -                             # raw JSON body on stdin
# mint = the typed front door to create — builds the body for you,
# and for a public chat agent prints the ready-to-paste embed snippet
smoo api agents mint --name "Support Bot" \
    --summary "Answers product questions" \
    --instructions @prompt.md \
    --allowed-origin https://example.com \
    --color background=#020618 --color primary=#f2a618
smoo api agents mint --name "Chakra" --brand-from-url https://chakrabpc.com \
    --allowed-origin https://chakrabpc.com   # extract palette → PATCH colors
# --summary defaults to the name if omitted.
# Cross-org (mint into a CHILD org as a parent-org admin): smoo api sends the
# org-locked M2M, which can't write to a child org. Point the client at your
# user session (acts cross-org) for the write:
#   SMOOAI_AUTH_FILE=~/.config/smooth/auth/profiles/<profile>/smooai-user.json \
#     smoo api agents mint --name … --org <child-org-id>
smoo api agents regenerate <agent-id> --generator=<name>
smoo api agents list-knowledge <agent-id>
smoo api agents set-knowledge <agent-id> <body>

# SMOODEV-590 — per-agent config is live on all five polyglot servers
# (instructions/personality/greeting/toolConfig/conversationWorkflow).
# update takes either a raw JSON patch body OR typed field flags:
smoo api agents update <agent-id> --instructions @prompt.md   # instructions.prompt
smoo api agents update <agent-id> --greeting "Hi, I'm Smoo!"
smoo api agents update <agent-id> --personality witty         # preset name…
smoo api agents update <agent-id> --personality '{"preset":"zen","creativity":0.3,"persona":"dry, terse"}'
smoo api agents update <agent-id> --visibility internal
smoo api agents update <agent-id> --workflow @workflow.json   # {goal, steps:[{id,intent,criteria,next?}]}
smoo api agents update <agent-id> --tool-config '{"enabledTools":[{"toolId":"knowledge_search","enabled":true,"authLevel":"none"}]}'
# toolConfig rules: empty enabledTools = FULL tool set; non-empty = restrict
# to enabled=true entries; all-disabled = no tools (fail closed).
# ⚠️ --tool-config REPLACES the whole array — read-modify-write, so two
# concurrent edits lose one. Prefer `smoo agents tools` below for one tool.
smoo api agents update <agent-id> --extension '{"enabledExtensions":[{"extensionId":"plan-mode","enabled":true,"config":{}}]}'
# SMOODEV-2259 — extensionConfig gates SEP extensions per agent. extensionId is
# kebab-case (SEP extension name); empty enabledExtensions = no extensions (fail closed).
# mint accepts the same --personality/--workflow/--tool-config/--extension at create time.
# Read any of these back with: smoo api agents show <agent-id>
```

#### Per-agent tools — `smoo agents tools` (pearl th-c66db7)

The reason this exists: `verify_identity` shipped registered, deployed and
fail-closed on every channel, and was **invisible in production** because one
agent's `enabledTools` didn't list it. A non-empty `enabledTools` is an
**allowlist**, so a tool shipped after that list was written is silently
excluded — and until now nothing on any surface would tell you. `tools list` is
that check.

```bash
# The drift view — enabled vs. available vs. MISSING. Run it after every
# release that ships a tool; a newly registered tool shows up under MISSING.
smoo agents tools list <agent-id>
smoo agents tools list <agent-id> --json          # includes `restrictionNote`

# What COULD this agent be given? id, description, default auth level,
# required product feature, self-scoping flag, channel restrictions.
smoo agents tools registry

# Flip ONE tool. The merge is server-side and atomic — no array round-trip,
# no lost update. --auth-level defaults to the tool's defaultAuthLevel.
smoo agents tools enable  <agent-id> <tool-id> [--auth-level none|end_user|admin]
smoo agents tools disable <agent-id> <tool-id>
```

Every `smoo agents …` command is also spelled `smoo api agents …`, and always will
be — `smoo api` is the thin, route-shaped surface (one subcommand per endpoint,
nothing invented), so it stays complete. `smoo agents` is the promoted daily
surface, alongside `smoo crm` / `smoo config` / `smoo testing`. Use whichever fits;
they are the same code path, not a wrapper.

`tools list` states the mode in words rather than making you infer it:

- **UNRESTRICTED** (`mode: all`) — no enabled entry, so the agent gets every
  tool available to the org, _including ones shipped later_.
- **RESTRICTED** (`mode: restricted`) — the list is an allowlist. Even with
  nothing missing today, the next tool we ship is invisible to this agent.

Two edges the CLI reports rather than hides:

- `enable` on an **unrestricted** agent is a **no-op** (the tool is already on).
  Writing a one-entry allowlist there would disable everything else — the exact
  accident this pearl is about. `--auth-level` in that state is a 409.
- `disable` on an **unrestricted** agent **materialises** the allowlist and
  prints a loud WARNING: the agent stops picking up newly shipped tools.

An enabled `toolId` with no registry entry is flagged `NOT IN REGISTRY` — it
binds to nothing at runtime (SMOODEV-981: camelCase ids silently fail to bind).

### Knowledge

```bash
smoo api knowledge list
smoo api knowledge show <doc-id>
smoo api knowledge content <doc-id>                  # raw text
smoo api knowledge upload '{"title":"…","body":"…"}'
smoo api knowledge website '{"url":"https://…"}'
smoo api knowledge process <doc-id>                  # re-run ingestion
smoo api knowledge update <doc-id> <body>
smoo api knowledge delete <doc-id>
```

### Config (org-scoped feature flags + values)

For day-to-day get / set / list against `@smooai/config`, the
top-level `smoo config` command is the muscle-memory shortcut —
auths via the user JWT by default and auto-refreshes via the
stored Supabase refresh_token:

```bash
smoo config get <key> --environment=<env>             # raw value (use --json to wrap)
smoo config set <key> <value> --environment=<env>     # NON-secret tiers; parses value as JSON when possible
smoo config set <key> --value-stdin --environment=<env>   # secret: `op read … | smoo config set KEY --value-stdin`
smoo config set <key> --value-file ./secret.txt           # secret from a file
smoo config set <key>                                     # no value on a TTY → prompt (masked for the secret tier)
smoo config list --environment=<env>                  # key→value map (--json for raw)
smoo config <sub> --m2m                               # use ~/.smooth/auth/smooai.json instead
smoo config <sub> --org-id=<id>                       # override active org
```

**Secret-tier values never go on argv (SMOODEV-3606).** The positional
`<value>` is refused when the key resolves to the `secret` tier — and an
undeclared key defaults to `secret` (ADR-075) — with an error naming
`--value-stdin`. Public / feature-flag / limit values keep the positional
form. `--insecure-argv` is the explicit escape hatch (it warns). Stdin and
file input strip exactly one trailing newline and refuse empty input.

`smoo config environments values <env-id>` masks every value to its last
4 characters (the JSON output too — that endpoint mixes every tier);
`--reveal` prints plaintext.

#### Patching the schema from the CLI — `smoo config schema`

Remote-first, one shot — no local `.smooai-config/schema.json` needed.
Fetches the org's remote schema, applies the patch in memory, and POSTs
a new version via the same push endpoint `smoo config push` uses:

```bash
smoo config schema show [--schema-name <n>] [--json]  # keys per tier w/ type/description/default
smoo config schema add <key> --tier secret|public|feature_flag|limit \
    [--type string|number|boolean|object|array] [--description <d>] [--default <v>] \
    [--min <n> --max <n>]                             # min/max = limit clamp bounds only
smoo config schema rm <key> [--tier <t>]              # remove a key declaration
smoo config schema add|rm … --dry-run                 # print the would-be diff, POST nothing
```

Safety rails:

- **`add` is an upsert** — re-adding a key in the same tier patches the
  given fields onto the existing declaration (there is no separate
  `edit-key`); adding a key already declared in a **different** tier is
  refused, showing the existing declaration.
- **`rm` never deletes values** — it prints a reminder to use
  `smoo config delete <key>` for those.
- `--type` defaults per tier: `feature_flag` → boolean, `limit` →
  number, otherwise string.
- On an org with more than one schema, all three verbs refuse to guess —
  pass `--schema-name` (same rule as `pull`).
- If a pulled (JSON-Schema-shaped) `.smooai-config/schema.json` exists in
  the cwd, `add`/`rm` update it too so local and remote stay in sync; a
  `config.ts`-generated manifest is left alone with a pointer to
  `smoo config build`.

#### Bringing the LOCAL schema up to date — `smoo config schema pull`

The read direction: reconcile the local representation with the remote,
correctly for **both** kinds of consumer (detected by whether
`.smooai-config/config.ts` exists):

```bash
smoo config schema pull [--schema-name <n>] [--dry-run] [--write] [--json]
```

- **JSON consumer** (no `config.ts`): `schema.json` IS the local
  representation, so it's overwritten with the remote doc — same effect
  as `smoo config pull --force`.
- **TS-source consumer** (`config.ts` present): the TypeScript is the
  source of truth and is **never rewritten wholesale**. The diff base is
  the built `schema.json`, so run `smoo config build` first if it's
  stale. Keys the remote has that the local schema lacks are emitted as
  **ready-to-paste snippets** targeted at the right tier block, in the
  file's own conventions (`BooleanSchema`/`StringSchema`/`NumberSchema`,
  limits as `defineLimit({ default, min, max, step })`), each headed by a
  `// pulled from remote <date> — <remote description | TODO: describe>`
  comment. A remote type with no clean `@smooai/config` equivalent (e.g.
  `object`) is emitted as a fully commented-out block carrying the raw
  remote spec instead of invented syntax.
- `--write` appends the snippets into the matching tier blocks of
  `config.ts` mechanically (before the block's closing brace, matching
  indentation). All-or-nothing: it **refuses** — touching nothing — when a
  tier block can't be located unambiguously (missing, duplicated, or
  unbalanced braces). Default is print-only. After a write, fill in the
  TODOs and run `smoo config build` to regenerate `schema.json`.
- Keys that exist locally but not remotely are **reported, never
  deleted** (a `smoo config push` would add them remotely). Tier drift
  and declared-type drift on shared keys are reported as tables.
- `--dry-run` prints everything and writes nothing (wins over `--write`);
  `--json` emits the full report structured.

The full schemas + environments + feature-flag-evaluation surface
still lives under `smoo api config`:

```bash
smoo api config schemas
smoo api config environments
smoo api config values --environment=production
smoo api config feature-flag <flag-key>              # evaluate against active org
smoo api config feature-flag <flag-key> --context=- < ctx.json
```

#### Local config layout + the `schema.json` wire format

Each consumer keeps a `.smooai-config/` directory: `config.ts` (the
`@smooai/config` schema definitions — `publicConfigSchema`,
`secretConfigSchema`, `featureFlagSchema`), `default.ts` (defaults),
`package.json`, and **`schema.json`** — the wire format that
`smoo config push`/`pull` sync with the org's remote schema.

> **Library vs CLI:** `@smooai/config` (the TypeScript runtime —
> `await secretConfig.get(...)`) is unchanged. Only the operator CLI
> moved from the deprecated `smooai-config` to `smoo config`.

`schema.json` shape:

```jsonc
{
  "$schema": "...",
  "public":     ["CLOUD_PROVIDER", "REGION", ...],   // UPPER_SNAKE env-var names
  "secret":     ["ANTHROPIC_API_KEY", "CLOUDFLARE_API_TOKEN", ...],
  "featureFlag":["SOME_FLAG", ...],
  "types":      { "cloudProvider": "string", "isLocal": "boolean", ... } // camelCase props
}
```

The tier **arrays** use UPPER_SNAKE env-var names; **`types`** uses the
camelCase config-property names mapped to `"string"`/`"boolean"`. They
are two representations of the same keys, so an unmodified `pull` →
`push` is a clean no-op. To add a secret string key `fooBar`: append
`FOO_BAR` to `secret` **and** `"fooBar": "string"` to `types`.

> **Generating `schema.json`:** there is currently no generator from
> `config.ts` (`withSmooConfig` is only a webpack DefinePlugin). Get a
> `schema.json` via `smoo config init` (scaffold) or `smoo config pull`
> (fetch a remote one). A `smoo config build` generator is tracked in
> pearl `th-4d1d6c`.

> **Picking a schema:** on an org with **more than one** remote schema,
> `smoo config pull` refuses to guess — pass `--schema-name <name>` (it
> lists the available names). `--schema-name` on `push` selects an
> **existing** schema to update; to **create** a new one, omit the flag
> and set `"$smooaiName": "<name>"` in `schema.json`.

> **Managing environments without `smoo admin`:** `smoo config environments
list|create|update|delete <…> --org-id <org>` works on the public
> user-JWT surface — a parent-org admin can create a child org's
> `production` environment with it (no internal `smoo admin`).

### Auth clients — M2M + B2M keys (`smoo api keys`)

Mint and manage an org's API auth clients. Two types, both first-class:

- **M2M** (`--type m2m`, default) — a server/CI secret (`client_id` +
  **secret key**). Used for `client_credentials` grants at
  `auth.smoo.ai` (the same kind `smoo auth login --m2m` consumes).
- **B2M** (`--type b2m`) — a browser/frontend **publishable key**
  restricted to an allowlist of origins. The key is exposed to the
  page, so the origin pin is the security boundary — at least one
  `--allowed-origin` is required.

These routes require a dashboard **user** session (`smoo auth login`) and
403 under M2M. A master admin can target a child org with `--org-id`.

```bash
smoo api keys list                                  # M2M + B2M, with origins (--json for raw)

smoo api keys create                                # M2M (default) — prints secret key ONCE
smoo api keys create --type b2m \
  --allowed-origin https://app.example.com \
  --allowed-origin https://example.com            # B2M — prints publishable key ONCE

smoo api keys update <client_id> \
  --allowed-origin https://new.example.com        # replace a B2M client's origins (B2M only)

smoo api keys rotate <client_id> [--dry-run|--yes]   # mint replacement (same type/origins), revoke old
smoo api keys revoke <client_id>                     # delete a client

smoo api keys create --type b2m --allowed-origin … --org-id <child>   # master admin, child org
```

The key value is shown exactly once — store it immediately. `--type`
accepts the short `m2m`/`b2m` or the long `machine-to-machine`/
`browser-to-machine`. `rotate` exists because the API has **no in-place
rotation**: it creates a fresh client (new `client_id` + key) of the
same type/origins, then revokes the old one — so update every consumer.
A raw `--body '<json>'` escape hatch is still accepted.

### LLM gateway keys (`smoo llm`)

Mint and manage an org's `llm.smoo.ai` keys — the LiteLLM virtual keys
scoped to the org's team/budget. `smoo llm` is the top-level surface over
`api.smoo.ai/organizations/{org_id}/llm-gateway/*`. It authenticates as
the **user** (Supabase JWT) and is org-admin-gated, so it 401s under an
M2M token — run `smoo auth login` (user flow) first. A master/super admin
can mint for a child org with `--org-id <child>` (the user JWT acts
cross-org).

```bash
smoo llm onboard                        # connect Big Smooth to an org: sign in → pick org → mint → write → verify
smoo llm overview                       # masked key + month-to-date spend (--json for raw)
smoo llm create-key                     # mint the org's persistent key — prints the value ONCE
smoo llm rotate-key [--dry-run|--yes]   # invalidate + reissue the persistent key (prints once)
smoo llm usage --days 30                # spend by model + by day (JSON timeseries)

# additional named keys (e.g. per service / environment)
smoo llm keys list                      # masked list (--json for raw)
smoo llm keys create ci                 # mint a named key — prints the value ONCE
smoo llm keys rotate ci [--dry-run|--yes]   # reissue a named key
smoo llm keys delete ci                 # revoke (soft-delete; name reusable later)

smoo llm create-key --org-id <child>    # master admin minting for a child org
```

#### `smoo llm onboard` — connecting Big Smooth to an org

Big Smooth is something a Smoo org adopts. `smoo llm onboard` (alias of
`smoo llm provision`) is that adoption path: it reuses the Smoo session
(signing in if there isn't one), **asks which org**, mints
`big-smooth-<hostname>` on that org, backs up `~/.smooth/providers.json`
to `providers.json.bak-<stamp>`, writes the key into the `smooai-gateway`
provider with every routing slot pointed at it, and makes one real call
through the gateway to prove the key works. **The value never reaches the
terminal** — the single exception is a failed write, where the key is
already live and billable and losing it silently is worse.

Big Smooth then spends against **that org's** LiteLLM team and budget
(`team_id == org_id`), so its usage bills to the org that onboarded it.

```bash
smoo llm onboard                        # interactive org picker, then the whole flow
smoo llm onboard --org-id acme          # UUID, or a name/slug substring
smoo llm onboard --rotate               # already connected → fresh value (how a 2nd machine gets one)
smoo llm onboard --name ci-runner       # override the key name
smoo llm onboard --credential-only      # store the key; leave default provider + routing alone
smoo llm onboard --no-verify            # skip the proof call (output says it was skipped)
```

**The org is chosen, never defaulted.** It takes a UUID or a name/slug
substring; omitted, you get the same picker `smoo org switch` uses; with
no TTY it is a hard error. Silently taking the active org would bill Big
Smooth to whichever customer you last looked at.

**Requires ADMIN on the target org** — every `llm-gateway` route is
`requireOrgAdmin`-gated server-side, and this goes through that route as
the logged-in user. A 403 is reported as "connecting Big Smooth to
`<org>` needs ADMIN on that org", not a raw status line.

Re-running is idempotent as _already connected_: the previous value was
shown once and can't be re-read, so a skip has nothing to write.
`--rotate` mints a fresh value and writes it.

Big Smooth mints its **own named key** rather than the org's single
`default` key. An org may already have a gateway key for its own reasons,
and "the org has a key" is not "Big Smooth is onboarded"; a named key also
keeps Big Smooth's spend separable in `LiteLLM_SpendLogs`.

**Key-name contract (shared with the dashboard).** An org is connected to
Big Smooth iff it has an active `org_llm_keys` row named `big-smooth` or
`big-smooth-<something>`. The key _is_ the connection — no flag, no
column, nothing that can disagree with reality. It is a **prefix**, not
one exact name, because Big Smooth runs on more than one machine: one
shared `big-smooth` key would force the second machine to rotate (which
invalidates the first machine's key) and would pile every machine's spend
into one bucket. So `onboard` mints per machine and reports the org's
other Big Smooth keys as context — a second machine on an
already-connected org is normal and needs no `--rotate`.

> ⚠️ **Same org means same budget.** LiteLLM enforces budget at the
> **team** level and the team _is_ the org, so a second key on one org
> gives attribution, not isolation — one budget, one fate. Big Smooth
> spent 95% of the master org's budget and took smoo.ai's public chat
> agent down with it; both were keys on the same team. Choosing a
> different org is the only thing that changes the blast radius.

> ⚠️ **Minting is not read-only.** The route runs `syncOrgLlmLimits`
> first ("no cap, no key"), which re-stamps the org's tier budget onto its
> team. That is the mechanism behind the outage above, so the command
> says it happened, and prints the resulting cap when the deployment's
> `overview` reports `limits` — that number is the tier budget the mint
> computed and pushed, not the LiteLLM team read back, so it can disagree
> with reality if someone edited the team directly. The window is always printed with the cap:
> a budget with no `budgetDuration` is a LIFETIME cap that never resets,
> and it says so in those words.

There is deliberately no `--max-budget` flag: `POST
/organizations/{org}/llm-gateway/keys` accepts `{ name }` and nothing
else, so the switch would be wired to nothing. When the route does take a
cap, it must take the **window** with it — `max_budget` with no
`budget_duration` is a lifetime cap that never resets, which is how a
monthly-sized number becomes an outage.

The minted key value is shown exactly once — store it immediately, then
wire it into the gateway provider with `th model login smooai-gateway`
(or skip both steps with `smoo llm onboard`).
`create-key` 409s if the org already has a key (rotate instead). Note
this is the **static-key** model: a persistent virtual key, not the
ephemeral JWT→session exchange originally sketched in pearl `th-f7b20f`
(the backend shipped static keys, so `smoo llm` wraps that).

### AI credits (`smoo credits`) — SMOODEV-3969

Prepaid AI credits lift the org's gateway ceiling on top of its monthly
allowance (smooai ADR-155). `smoo credits` wraps
`/organizations/{org}/llm-gateway/credits*` with the user session; reading
needs `billing.read`, buying or changing auto-reload needs `billing.manage`.

```bash
smoo credits                              # balance, credit used this month, auto-reload (alias: balance; --json)
smoo credits buy 10                       # open a Stripe Checkout for a pack (alias: top-up; --no-open prints the link)
smoo credits auto-reload                  # status (--json)
smoo credits auto-reload on --below 1 --add 10            # preview only
smoo credits auto-reload on --below 1 --add 10 --confirm  # turn it on (charges the saved card off-session)
smoo credits auto-reload off
```

Packs and thresholds are validated locally against the same lists the server
uses (`smooth_cast::ai_credits::PACKS_CENTS`, `credits::THRESHOLDS_CENTS`).
`buy` charges nothing by itself: the credit lands when the Checkout is paid.
Unset `on` flags keep the org's current values.

When a turn runs out of AI budget, the gateway answers `Budget has been
exceeded` (a 402 with the top-up link since smooai SMOODEV-3967, a 429
before). `smooth_cast::ai_credits::explain` turns that into one line naming the
top-up page; it runs in `wire::error_message` (every canonical-protocol client),
`th code`'s error rendering, and the web SPA's `errorText`.

### Jobs (async queue)

```bash
smoo api jobs list
smoo api jobs show <job-id>
smoo api jobs create <body>
smoo api jobs update <job-id> <body>
```

### Confirmation on consequential verbs (SMOODEV-3606)

Every verb that kills a live credential, sends to real people, changes
someone's access, changes billing, or changes what the public sees goes
through the same gate as `delete`: it prints the org, host and target
first, `--dry-run` stops there, a terminal is asked (default no), and a
non-interactive run without `--yes` is **refused**. In scripts and CI,
pass `--yes`.

| Area         | Gated verbs                                                                                                               |
| ------------ | ------------------------------------------------------------------------------------------------------------------------- |
| Credentials  | `api keys rotate`, `llm rotate-key`, `llm keys rotate`                                                                    |
| Access       | `roles grant` / `set-permissions` / `assign` / `unassign` (and `revoke`, `delete`), `api teams set-members` / `set-roles` |
| AI behaviour | `api smooth-operator tools enable` / `disable` (org-wide), `agents tools enable` / `disable`                              |
| Sends        | `drip enroll` (names the contact count)                                                                                   |
| Billing      | `api products free` / `bypass`                                                                                            |
| Public site  | `heypage publish` / `rollback` / `regen` / `build --publish`, `blog publish` / `unpublish`                                |
| Sharing      | `files unshare`                                                                                                           |

`files share` takes its password from `--password-stdin` or
`--password-prompt` (masked); the old `--password <value>` is refused with
a pointer to those. `files shares` masks share tokens (each is a working
anonymous link) to the last 4 unless `--reveal`.

### Integrations — status, connect, disconnect (SMOODEV-3531)

```bash
smoo integrations list [--json]                 # every provider + connected / not
smoo integrations list --mine                   # YOUR user-scoped accounts (user session)
smoo integrations status [<provider>] [--json]  # one provider with its accounts
smoo integrations providers                     # what `connect` can do, and how (oauth | web)

# OAuth: fetches the consent URL, opens it, waits until the provider is active
smoo integrations connect slack [--tier read_only|full_access]
smoo integrations connect google --purpose features|analytics|ads|gmail_restricted|drive_restricted|directory
smoo integrations connect microsoft [--purpose features|directory]
smoo integrations connect meta [--purpose publish|ads|leads|whatsapp]
smoo integrations connect shopify --shop acme            # → acme.myshopify.com
smoo integrations connect zendesk --subdomain acme
smoo integrations connect bluesky [--handle acme.bsky.social]
smoo integrations connect salesforce [--sandbox]
smoo integrations connect jira [--site https://acme.atlassian.net]
#   common: [--no-browser] [--no-wait] [--timeout 300] [--org <id>]

# Dialog providers (API keys, BYO Twilio, Stripe Connect, WhatsApp, Odoo, …):
# opens <web>/apps/integrations?focus=<p>&connect=<p>, then waits the same way
smoo integrations connect sendgrid
smoo integrations connect twilio --provision [--yes]     # Smoo-managed subaccount (billed), confirms first

smoo integrations disconnect <provider> [--dry-run] [--yes]
```

- **OAuth connects need a signed-in USER** (`smoo auth login`). The authorize
  route refuses an org API key (M2M) with a 401; the CLI turns that into a
  "run `smoo auth login`" message.
- **The wait** polls `/organizations/{org}/integrations/summary` every 3 s until
  an active account appears that wasn't active before (so adding a second
  Google account is detected). For google/microsoft it waits on the requested
  purpose only. A reconnect of an already-connected single-account provider
  updates the row in place, so the CLI reports "no new account appeared"
  instead of failing.
- **The web base** is `https://smoo.ai` (`SMOOAI_WEB_URL` overrides it);
  `?connect=` auto-opens the dialog once SMOODEV-3533 lands, until then
  `?focus=` scrolls to the card. iCloud calendars live on `/apps/booking`.
- **Salesforce** has backend handlers but no api-prime route yet: `connect`
  falls back to the dashboard on the 404, and there's no CLI disconnect.
- **No secret is ever taken on argv** — consent happens in the browser and
  API keys are entered in the dashboard dialog.

SendGrid also keeps its older direct CRUD:

```bash
smoo api integrations sendgrid get
smoo api integrations sendgrid create --from-email sender@acme.com --inbound-email inbound@acme.com [--from-name "Acme Support"]
smoo api integrations sendgrid delete
smoo api integrations sendgrid test --to you@example.com
```

The API key is never passed on argv — `create` reads it from `SENDGRID_API_KEY`
or prompts for it (masked). `test` sends a verification email through the
configured integration. Every `smoo integrations …` verb is also reachable as
`smoo api integrations …`.

### Calling (`smoo calling`, alias `smoo calls`) — SMOODEV-3545

CLI twin of the hosted MCP's `calls_list` / `calls_get` / `voicemails_list` /
`calling_usage` / `call_place`, over the same `/organizations/{org}/calling/…`
routes.

```bash
smoo calling list [--direction inbound|outbound] [--status missed,voicemail] [--contact-id <id>] \
                  [--since <rfc3339>] [--until <rfc3339>] [--mine] [--limit 1-100] [--cursor <c>] [--json]
smoo calling get <call-id> [--transcript]          # summary, notes, action items, signals; --transcript = user session
smoo calling voicemails [--unheard] [--since <rfc3339>] [--limit 1-25] [--json]
smoo calling usage [--period 2026-09] [--json]     # minutes vs allowance; needs calling admin or billing access
smoo calling place <number> [--contact-id <id>] [--name "Pat Lee"] [--yes|--dry-run] [--no-browser]
```

- **`place` never dials by itself** — same contract as the MCP tool. It
  normalises the number to E.164 (or refuses: a guessed number reaches a
  stranger), checks `calling/me` (seat, number, outbound on — and says why
  not), makes you type the number back to confirm (`--yes` for scripts,
  `--dry-run` to stop after the check), then opens
  `smoo.ai/apps/phone?dial=…` with the call READY. You press Call there, and
  the softphone runs caller-ID, do-not-call and quiet-hours checks before
  anything rings. No request creates a call, so there is nothing to retry.
- `place` and `get --transcript` need a signed-in **user** (`smoo auth login`);
  an org API key has no softphone and cannot read transcripts.

#### Calling configuration — SMOODEV-3612

CLI twin of the hosted MCP's `phone_numbers_list` / `phone_number_update`,
`business_hours_list` / `business_hours_update` and `calling_settings_get` /
`calling_settings_update`. Reads need `calling.use`, writes `calling.admin`
(recording-compliance settings also `calling.recordings.manage`), all behind the
`telephony` product — the route enforces it.

```bash
smoo calling numbers list [--json]                  # each number's route, fallback, hours
smoo calling numbers update <number-id> --set routeType=ring_group --set routeRingGroupId=<id> [--yes|--dry-run]
smoo calling numbers update <number-id> --set voicemailGreetingUrl=https://cdn.example.com/vm.mp3
smoo calling hours list [--json]
smoo calling hours update <hours-id> --set timezone=America/Indiana/Indianapolis \
    --set 'windows=[{"day":1,"startMinute":540,"endMinute":1020}]'
smoo calling settings show
smoo calling settings update --set recordingRetentionDays=365 [--body changes.json]
```

- `--set key=value` sends JSON when the value parses as JSON (`true`, `30`,
  `null`, `[...]`), otherwise a string. Keys outside the route's writable list
  are refused locally, by name, with the list.
- Every write asks for confirmation: it changes what the next caller gets.

#### Attach or buy a number — SMOODEV-4052

CLI twin of the hosted MCP's `phone_numbers_available` / `phone_number_attach` /
`phone_number_purchase` and the copilot's `phone_numbers.*`. All three call the
smooai Twilio integration routes (`/organizations/{org}/integrations/twilio/…`)
with your own sign-in.

```bash
smoo calling numbers available [--area-code 415] [--country US] [--json]    # owned (attach) + for sale, with the monthly price
smoo calling numbers attach +13175550100 [--yes|--dry-run]                  # already owned: never buys
smoo calling numbers buy +14155550100 --accept-price 1.15 [--yes|--dry-run] # SPENDS MONEY monthly
```

- `attach` sends `intent: "attach"`: a number the org's Twilio account does not
  own is refused, never bought. It needs `calling.admin`.
- `buy` first asks the route for the quote for THAT number: a purchase request
  with no acknowledgement, which buys nothing and answers with the price. The
  route takes the country from the number and prices the type Twilio sells it
  as, so a toll-free or foreign number shows its own price ("a US toll-free
  number … $2.15/month"). `--country` is optional and only cross-checked.
  Without `--accept-price`, or with an amount below the quote, it stops before
  buying. It then asks for confirmation (`--yes` in scripts) and sends
  `intent: "purchase"` with the acknowledged price, which the route checks
  again. It needs `calling.admin` and `billing.manage`.
- A 403 is reported as "admin only", naming the keys.

#### Ring groups (departments) — SMOODEV-3960

CLI twin of the hosted MCP's `ring_groups_list` / `ring_groups_get` /
`ring_groups_update` / `ring_group_members_set` and the copilot's
`ring_groups.list` / `ring_groups.update`. All three call the same api-prime
`/organizations/{org}/calling/ring-groups…` routes with your own sign-in.
Reads need `calling.use` and writes need `calling.admin`, both behind the
`telephony` product. A 403 is reported as "admin only".

```bash
smoo calling ring-groups list [--json]                   # alias: departments
smoo calling ring-groups show <group-id> [--json]        # members in ring order
smoo calling ring-groups set <group-id> [--strategy simultaneous|sequential|round_robin] \
    [--ring-first-seconds 5-120] [--message-only true|false] [--notify-email ar@acme.com|""] \
    [--enabled true|false] [--yes|--dry-run]
smoo calling ring-groups members <group-id> --member <userId>:first --member <userId> \
    --member <userId>:off [--yes|--dry-run]               # or --body members.json, or --clear
```

- `set` sends only the flags you pass. `--notify-email ""` clears the address.
  Values are checked locally with the same limits api-prime applies: a 5-120
  second ring-first window and one email address.
- `members` replaces the WHOLE list. The order you give is the ring order, and
  anyone you leave out is removed. `:first` rings that member first, and `:off`
  keeps them in the list without ringing them. The limit is 100 unique members.
- The org-wide `callDepartmentRoutingEnabled` switch is a config flag. No
  command here can change it.

#### Departments, schedules, holidays and seats — SMOODEV-4052

The rest of the Calling settings page, so a line can be set up without the
dashboard. CLI twin of the hosted MCP's `ring_groups_create|delete`,
`business_hours_get|create|delete|holidays_set` and
`calling_seats_list|assign|unassign` (and the copilot's `ring_groups.*`,
`business_hours.*`, `calling_seats.*`). Same routes, same rules: reads need
`calling.use`, writes `calling.admin`, all behind `telephony`; a 403 reads as
"admin only". Every write confirms on a TTY or needs `--yes` (`--dry-run` prints
the request).

```bash
smoo calling ring-groups create Billing [--strategy sequential] [--notify-email ar@acme.com] [--yes]
smoo calling ring-groups delete <group-id> [--yes]        # 409 while a number routes to it
smoo calling hours show <hours-id> [--json]               # windows + holidays
smoo calling hours create "Main office" --timezone America/New_York \
    --window mon-fri:09:00-17:00 [--window sat:10:00-14:00] [--default] [--yes]
smoo calling hours delete <hours-id> [--yes]              # 409 while a number uses it
smoo calling hours holidays get <hours-id> [--json]
smoo calling hours holidays set <hours-id> --us-holidays [--yes]       # add the US preset to the current list
smoo calling hours holidays set <hours-id> --body holidays.json [--us-holidays]   # replace (the COMPLETE list)
smoo calling hours holidays set <hours-id> --clear
smoo calling seats list [--json]                          # holders + capacity
smoo calling seats assign <user-id> [--yes]               # 402 when full
smoo calling seats unassign <user-id> | --seat-id <id> [--yes]
```

- `--us-holidays` adds the dashboard's "Add US holidays" checklist: the federal
  holidays plus Christmas Eve, the day after Thanksgiving and New Year's Eve, each
  at its next date. It skips any the schedule already has (same name, same rule,
  same yearly date or the same exact date), so running it twice adds nothing.
- `seats assign` past capacity returns 402 — unless the org turned on auto-expand
  seats, in which case the paid seat plan grows by one and the org is billed.
  The command prints that before it asks.
- `seats unassign` ends the member's phone sessions. The paid seat count does not change.

### Enterprise SSO (`smoo sso`) — SMOODEV-4052

CLI twin of the hosted MCP's `sso_*` tools and the copilot's `sso.*` tools. All
three call the same api-prime `/organizations/{org}/sso-connections…` routes
with your own sign-in, so every verb needs `org.sso.manage` and the `sso`
product. A 403 is reported as "admin only". Creating or editing a connection
(IdP metadata, domains) stays on the dashboard.

```bash
smoo sso connections list [--json]                       # alias: conn ls
smoo sso connections show <connection-id> [--json]
smoo sso link preview <connection-id> [--json]           # every account + the lockout count
smoo sso link apply <connection-id> a@acme.com b@acme.com [--yes|--dry-run]
smoo sso require on <connection-id> --acknowledge-lockout <N> [--yes|--dry-run]
smoo sso require off <connection-id> [--yes|--dry-run]
```

- `link preview` lists each existing account in the verified domains as
  `linked`, `not_linked` or `conflict`, and how many accounts Require SSO would
  lock out (not linked plus conflicting).
- `link apply` takes at most 200 emails (trimmed, lowercased, de-duplicated).
  All or nothing: one missing, SSO-born or conflicting account refuses the batch.
- `require on` prints the preview and refuses unless `--acknowledge-lockout`
  equals the current count, 0 included, then confirms like every write and reads
  the count again after the confirm, aborting if it moved. It is refused outright
  while the connection cannot link (provider not registered, or no verified
  domain: the hooks would start enforcing the moment it became ready) and when
  the domains hold more than 1000 accounts (the count is only a lower bound; use
  Settings → SSO). api-prime refuses the unready case too. Turning it off needs
  no count.

### Support (`smoo support`) — SMOODEV-3611

```bash
smoo support report [--json]   # open/solved, CSAT, first response, SLA breach rate, by status/channel
```

User session only (`support.read` + the Support product). Campaign delivery
stats are `smoo campaigns analytics <id>` (copilot `campaigns.report`).

### Google Drive (`smoo drive`) — SMOODEV-3545

CLI twin of `drive_search` / `drive_read`. Runs live as **your** Google
account on the `drive_restricted` grant, so only files you can already open
come back. User session only.

```bash
smoo drive search "pricing" [--limit 1-50] [--page-token <t>] [--json]
smoo drive read <file-id> [--json]   # Docs → markdown, Sheets → CSV (first sheet), Slides → text, on stdout
```

A 409 means Drive is not connected **for you** — the error names the fix,
`smoo integrations connect google --purpose drive_restricted`. Truncation and
"first sheet only" notes go to stderr so `drive read` pipes cleanly.

### Calendars (`smoo calendar`) — SMOODEV-3764

CLI twin of the hosted MCP `calendar_*` tools (ADR-147 §2). Runs as **you**:
your own Google / Microsoft 365 / iCloud calendars, org calendars, and ones a
teammate shared with you — never anyone else's. User session only (an org API
key has no calendar).

```bash
smoo calendar list [--json]                                    # calendar_list_calendars; prints each calendarRef
smoo calendar events list [--from <rfc3339>] [--to <rfc3339>] [--calendar <ref>…] [--query <q>] [--limit N] [--json]
smoo calendar events show --calendar <ref> --event <id> [--json]
smoo calendar events create --title T --start <rfc3339> --end <rfc3339> [--calendar <ref>] [--attendee a@x.com,…] \
    [--time-zone <iana>] [--all-day] [--location L] [--description D] [--conference] [--free] [--yes|--dry-run]
smoo calendar events update --calendar <ref> --event <id> [--title …] [--start …] [--end …] [--attendee …] \
    [--all-day|--not-all-day] [--conference|--no-conference] [--free|--busy] [--yes|--dry-run]
smoo calendar events rm --calendar <ref> --event <id> [--yes|--dry-run]
smoo calendar events respond --calendar <ref> --event <id> --response accepted|declined|tentative [--comment C] [--yes|--dry-run]
smoo calendar find-time --duration 30 [--time-zone <iana>] [--from …] [--to …] [--calendar <ref>…] [--attendee …] \
    [--workday-start 09:00] [--workday-end 17:00] [--days 1,2,3,4,5] [--max-slots N] [--json]
smoo calendar block --start <rfc3339> --end <rfc3339> [--title "Focus time"] [--calendar <ref>]
```

- Calendars are named by the opaque `calendarRef` that `list` prints, events by
  the id `events list` prints; both travel in the query string.
- `create` and `block` default to your own default calendar when there is
  exactly one; with two (say Google and Microsoft) they ask for `--calendar`.
- **Confirmation** goes through the shared destructive gate (target printed
  first, `--dry-run` stops there, a terminal is asked, scripts pass `--yes`):
  `events rm` (attendees get a cancellation), `events respond` (the organizer
  is told), `events create` with attendees (each gets a real invitation) and
  `events update` on an event with guests or a new guest list. `block` and an
  attendee-less `create` reach nobody and run straight away.
- `update` is a true patch; `--attendee` REPLACES the guest list.
- `find-time` days are 0 = Sunday … 6 = Saturday (the API's numbering, unlike
  `booking config set`). It defaults to this machine's time zone. Anyone whose
  free/busy could not be checked is printed on stderr as unchecked, never as free.
- A 409 means no usable calendar is connected for you; the error names
  `smoo integrations connect google --purpose features --tier full_access`.

### Smooth Operator (org's always-on dashboard agent)

Drive the org's [Smooth Operator](../Product/Features/Org-Copilot.md) from the CLI —
the same agent behind the dashboard's ⌘J panel. It acts on the org's own data:
knowledge search, CRM lookup/create, analytics questions, template generation,
and drafting + (on confirm) sending email. User-authed (`smoo auth login`);
401s under M2M.

```bash
smoo api smooth-operator chat "Find contacts named Jane and draft a follow-up"   # run a turn
smoo api smooth-operator chat "Make it warmer" --conversation <id>               # continue it
smoo api smooth-operator chat "..." --json                                       # raw SmoothOperatorTurnResult
smoo api smooth-operator history <conversation-id>                               # message history
```

> **Transport (SMOODEV-2673).** The buffered REST `chat`/`confirm` routes were
> **deleted**. `chat` now mints a short-lived socket token
> (`POST /organizations/{org}/smooth-operator/token`) and runs one turn over the
> **SEP WebSocket** (`wss://smooth-operator.smoo.ai/ws`) —
> `create_conversation_session` (resume by id) → `send_message` → await
> `eventual_response`. Implementation: `crates/smooth-cli/src/smooai/smooth_operator_ws.rs`
> (hand-rolled: the `smooth-operator` crates are server-side and ship no Rust client).

Destructive tools (e.g. `email.send`) **never auto-run**. The socket _parks the
turn mid-flight_ (`write_confirmation_required`) and takes the decision
**inline**, so approval is a flag on `chat` rather than a second command:
without `--confirm` the action is declined and reported ("I did NOT do this
without your approval"), and the turn still completes. The old
`smoo api smooth-operator confirm` subcommand is **retired** — it now prints an
explanation pointing at `--confirm`.

```bash
smoo api smooth-operator chat "Send jane@acme.com the follow-up"             # drafts; declines the send, tells you
smoo api smooth-operator chat "Send jane@acme.com the follow-up" --confirm   # allows the send this turn
```

Responses are buffered JSON (token streaming is phase 2). Every tool run is
audit-logged against the logged-in user.

### Keys (M2M auth clients)

```bash
smoo api keys list                                   # 403 today unless dashboard-user token
smoo api keys create '{"name":"…","scopes":[…]}'    # secret returned ONCE
smoo api keys rotate <id>
smoo api keys revoke <id>
```

### Observability (logs, traces, errors, LLM telemetry, source maps)

Every verb takes `--json` for the raw API response and `--org-id` to target a
different org. Time windows are **relative and unit-suffixed** — `90s`, `45m`,
`6h`, `7d`. A bare number is rejected: `--since 24` meaning hours to one reader
and minutes to another is how a monitoring answer ends up wrong without looking
wrong.

```bash
# Logs
smoo api observability logs query --query="timeout" --level=ERROR --service=api-prime --since=6h
smoo api observability logs facets --hours=24              # what levels/services/groups exist
smoo api observability logs fields                         # structured fields discovered in parsed logs
smoo api observability logs fields --key=userId            # …and that field's most common values
smoo api observability logs trace <trace_id>               # every log line on one request

# Traces
smoo api observability traces query --status=error --since=1h
smoo api observability traces query --order-by=slowest --min-duration-ms=500
smoo api observability traces show <trace_id>              # that trace's spans

# Error tracking
smoo api observability errors top --status=unresolved
smoo api observability errors show <group_id> --events=20

# LLM telemetry
smoo api observability llm turns --status=error --window-minutes=120
smoo api observability llm tool-failures
smoo api observability llm cost --group-by=model           # or agent | conversation

# Is the telemetry itself alive?
smoo api observability health

# Uptime + audit trail — USER session only (`smoo auth login`); an org M2M key gets a 401
smoo api observability monitors                            # every OPEN website-monitor incident
smoo api observability audit --query="invite" --action=member.invite --since=7d --limit=100

# Source maps (SMOODEV-1164)
smoo api observability sourcemaps-upload <dir> --release=<sha> --environment=production
smoo api observability sourcemaps-list --release=<sha> --environment=production
```

**Read an empty result carefully.** These commands distinguish three things
that look alike in a terminal and must never be conflated:

- _"The query ran and matched nothing"_ — said in those words.
- _"The read failed"_ — a non-zero exit carrying the HTTP status, never an empty list.
- _"I saw a full page"_ — the output says there may be more; raise `--limit`.

`smoo api observability health` is the tiebreaker: a stale or failed pipe there
means an empty log/trace result is a broken ingest, not a quiet system.

The same functions back nine `observability_*` MCP tools in `th mcp serve`
(`logs_search`, `traces_search`, `errors_top`, `service_health`,
`monitors_status`, `audit_search`, `llm_turns_search`, `llm_tool_failures`,
`llm_cost_breakdown`), so an agent session and the CLI cannot disagree about
what the system is doing. `monitors_status` and `audit_search` hit routes that
accept a **user** session only — an org M2M key gets a 401 there even though it
can read logs and traces.

### Testing (report results + manage runs)

Like `smoo config`, the testing surface is promoted to a top-level
`smoo testing` command (the same subcommands also live under
`smoo api testing`). The muscle-memory entry point is **`runs report`** —
it creates a run and submits a CTRF report in one call, so CI never
hand-rolls the create-run → post-results dance:

```bash
smoo testing runs report <ctrf.json> --environment=ci --tool=vitest --tags=unit,backend
smoo testing runs report <junit.xml> --junit --tool=nextest --tags=unit,rust   # converts JUnit → CTRF first
smoo testing runs report <file> --additional-org-ids=<id1>,<id2>               # also report to other orgs
```

`runs report` defaults `--name` to the file's base name, `--tool` to the
CTRF report's own tool name, and `--build-name` / `--build-url` to the
GitHub Actions env (`$GITHUB_SHA`, the Actions run URL) when present. The
lower-level CRUD is there too:

```bash
smoo testing runs list|show|create|update|delete|results <id>
smoo testing deployments|cases|environments <sub>
```

This replaces the old `npx @smooai/testing runs report` + `junit-to-ctrf`
combo — one `th` invocation, authed the same way every other `th` command is.

### Email deliverability + signatures (`smoo email`)

The same routes as the web app's **Email Diagnostics** and **Workforce → Signatures**
screens, called as you (SMOODEV-3272). Every verb takes `--json` and `--org-id`;
the report verbs take `--domain` (omit for all of the org's domains) and `--days`
(default 30). Each is also a `th mcp serve` tool, named in the comment.

```bash
smoo email check smoo.ai                       # email_check_domain — any domain, graded with fixes
smoo email dmarc --domain smoo.ai              # email_dmarc_summary — pass rate + unaligned sources
smoo email sources --domain smoo.ai --limit 50 # email_sending_sources — who sends as you, problems first
smoo email tls --domain smoo.ai                # email_tls_summary — RFC 8460 TLS reports
smoo email signatures                          # email_signature_status — signing domains + signed senders
```

No DMARC or TLS reports is printed as a setup question — mailbox providers send
nothing when the reporting record is wrong — never as a clean domain.

### White-label branding (`smoo branding`, alias `smoo brand`)

Top-level, like `smoo crm` — SMOODEV-2820. Wraps the org's white-label row
(`/organizations/{org}/branding`) and re-hosts logos on our CDN so a partner's
own server is never left as the source of truth for their mark.

```bash
smoo branding show [--json]                          # LIVE vs staged, swatch table, preview URL
smoo branding from-url https://partner.example       # DRY RUN — theme, logos, contrast verdict
smoo branding from-url https://partner.example --apply    # stage it (enabled stays false)
smoo branding from-url https://partner.example --enable   # stage AND go live
smoo branding from-url https://partner.example --apply --logo ./real-logo.svg   # override a bad pick
smoo branding set --app-name "Acme CRM" --primary '#7c3aed' --primary-foreground '#ffffff'
smoo branding set --logo ./logo.png --logo-dark https://partner.example/dark.svg --favicon ./icon.svg
smoo branding enable                                 # the live switch
smoo branding disable                                # keeps the config, stops applying it
smoo branding preview                                # the ?brandPreview=1 URL
smoo branding clear --yes                            # delete the row
```

Things worth knowing before you use it:

- **A row existing is NOT enablement.** `--apply` stages; `enable` goes live.
  Staged branding renders at `…/apps?brandPreview=1` for anyone with the link.
- **`enable` refuses a theme that fails WCAG AA (4.5:1).** Shipping an
  unreadable dashboard to a partner is the failure this gate exists for.
  `--force` overrides it, deliberately loudly.
- **`--logo` / `--logo-dark` / `--favicon` take a local path or a remote URL.**
  A remote URL is fetched (http(s) only, no private/loopback/link-local hosts,
  no redirect following, 5 MB cap) and re-uploaded to the org's brand assets.
  `.ico` is rejected — the platform's allowlist is png / jpeg / gif / webp / svg.
- **`set` is partial**, including `themeJson`: the server's PUT replaces that
  whole column, so `smoo branding` reads-modifies-writes it for you. An empty
  string (`--accent ''`) clears a token; an untouched token stays untouched.
  There is no PATCH on this route, so PUT-with-merge is the permanent contract.
  The merge sends **only keys that carry a value** — it never null-pads absent
  tokens, and it drops nulls already in the row, so one `smoo branding set` heals
  a row the dashboard poisoned (SMOODEV-2822).
- **`from-url` shows which logo candidate it picked** (`→` vs `○`). The
  extractor can return several per kind and the first isn't always the mark —
  one real run returned the wordmark _and_ the page's `og:image` screenshot,
  both as `logo`. Override with `--logo` / `--logo-dark` / `--favicon`.
- **The Aurora meaning tokens are never white-labeled** — `--color-heat-0..5`,
  `--color-ai`, `--gradient-aurora`, ok/warn/crit encode meaning, not chrome,
  and there are deliberately no flags for them.
- **Auth:** the user JWT (`smoo auth login`), because the M2M session is
  org-locked and 403s on any org whose client you don't hold.
- **Known server gap:** the platform's write validator is still Phase 1, so the
  surface tokens (`--background`, `--card`, `--sidebar`, …) 400 today; the CLI
  turns that into a diagnosis naming the two stale schemas. `from-url` 404s
  until the propose endpoint deploys. Accent tokens, logos, and the
  enable/disable/clear lifecycle all work now.

### Smoo Projects (`smoo work`, alias `smoo projects`)

Top-level, like `smoo crm` — SMOODEV-3038. Wraps the api-prime work domain
(SMOODEV-2994/3015/3033): projects, work items, sprints, releases, work-item
links, and the Jira work-items sync. Authenticates as the logged-in user
(`smoo auth login`) and requires the org to carry the `projects` product
feature (internal-only per ADR-105 today).

```bash
smoo work projects list [--status active|archived] [--json]
smoo work projects create "Support" --key SUP [--description "…"]
smoo work projects update SUP --name "Support 2" [--clear-description]
smoo work projects archive SUP                        # DELETE = archive; history kept

smoo work items list --project SMOODEV --status open --assignee me [--json]
smoo work items list --type bug --sprint <id> --release <id> --support-ticket <id>
smoo work items create "Fix login" --project SMOODEV --type bug --priority 3 --due 2026-09-01
smoo work items update <id> --assignee jane@acme.com  # PATCH sends ONLY changed fields
smoo work items update <id> --clear-assignee          # explicit null (unassign)
smoo work items transition <id> done                  # status machine stamps/clears completedAt
smoo work items rm <id>                               # hard delete (+ its Jira sync mapping)
smoo work items list --status blocked                 # "what's blocking?" across projects
smoo work items assign <id> me|jane@acme.com|"Jane Doe"|none   # name/email resolved server-side
smoo work items bulk-transition --to done --project SMOODEV --status in_review   # dry run: count + titles
smoo work items bulk-transition --to done --project SMOODEV --status in_review --apply  # one transaction
smoo work items capture-ticket <ticket-id> --project SUP [--type bug]  # reuses an already-captured ticket

smoo work sprints create "Sprint 12" --project SMOODEV --starts 2026-09-01 --ends 2026-09-14
smoo work sprints start <id>                          # at most one active per project (409 otherwise)
smoo work sprints complete <id> [--rollover-to <id>]  # unfinished items roll forward / to backlog
smoo work releases create "v2.1" --project SMOODEV --target-date 2026-10-01
smoo work releases release <id>                       # stamps releasedAt

smoo work links link <item> --file <file-id>          # attach a managed file / authored doc
smoo work links link <item> --url https://… --title "Design doc"
smoo work links link <item> --item <other> --type blocks   # typed issue link
smoo work links for-file <file-id>                    # reverse: which items reference this file

smoo work jira import [--full] [--yes|--dry-run]     # start the Temporal pull (--full resets the watermark); confirms first
smoo work jira status                                 # metadata.workItemsSync: state / watermark / error
```

Things worth knowing before you use it:

- **Projects resolve by KEY.** Anywhere a command takes a project, a uuid
  passes through and anything else matches the org's project KEYs (or exact
  name) case-insensitively — `--project SMOODEV` just works.
- **`--assignee` takes `me`, an email, or a uuid.** `me` resolves through your
  session's email against the org members list.
- **Update is set-vs-clear.** The server's PATCH contract is present-sets /
  null-clears / absent-keeps, so `update` sends only the fields you flagged and
  every nullable field has a `--clear-*` twin. A typo'd value errors — it never
  silently clears.
- **Priorities are 0 (lowest) – 4 (highest)**, default 2; tables render the
  number plus its label (`3 high`).
- **Lifecycle is server-owned.** `transition <id> done` stamps `completedAt`
  (leaving `done` clears it); sprints go planned → active → completed via
  `start`/`complete`, releases planned → released via `release` — `state` in an
  update body is rejected by the API, so the CLI doesn't offer it.

### Workflows (`smoo workflows`, alias `smoo workflow`)

"When X happens, do Y" automations — SmooAI ADR-127, pearl th-b1068f. CLI
twin of the canvas at `/apps/workflows` and the hosted MCP `workflow_*`
tools, over the same api-prime routes (`/organizations/{orgId}/workflows…`).
Accepts a user session or an org M2M key; the org needs the `workflows`
product feature, and verbs are gated by `workflow.read` / `.write` /
`.publish` / `.run`. `smoo workflows` is the canonical spelling;
`smoo api workflows` is the same module mirrored under the API namespace.

```bash
smoo workflows list [--status draft|active|paused|archived] [--limit 50 --offset 0] [--json]
smoo workflows show <id>                  # alias get: triggers in words, steps, draft validation, permissions
smoo workflows versions <id>
smoo workflows event-types                # what a trigger can listen for, with fields
smoo workflows step-types                 # the step palette + the permission each needs to publish
smoo workflows templates                  # built-in starters (same ids as the canvas)

# Config as code — the definition JSON round-trips
smoo workflows create --name "VIP welcome" --file def.json [--description …] [--concurrency allow|skip_if_active]
smoo workflows create --name "VIP welcome" --from-template tag-added-send-email
smoo workflows export <id> > def.json     # the draft (--published for the live version)
smoo workflows update <id> --file def.json [--name …] [--description … | --clear-description]
smoo workflows validate <id>              # the server's verdict on the draft; exits 1 when publish would refuse

smoo workflows publish <id> [--enable]    # 422 → one line per issue, pinned to its node id; 403 → the missing permission
smoo workflows enable <id> | pause <id>
smoo workflows rm <id> [--dry-run | --yes]   # alias delete; cascades versions + run history

smoo workflows run <id> [--contact <uuid> | --deal <uuid> | --entity type:id] [--input k=v …]
                                          # PREVIEW — add --confirm to start it, --wait to follow it
smoo workflows runs <id> [--status failed] [--event-id …]
smoo workflows run-show <id> <runId> [--full]   # alias run-get: step timeline with resolved input/output/error
smoo workflows cancel <id> <runId> [--yes]
```

Things worth knowing:

- **Drafts may be invalid; only publish validates.** `create` / `update`
  store any JSON object and print the server's live `validation` block, so a
  half-built draft saves. `show` / `validate` report exactly what publish
  would say — `validate` exits non-zero on problems, so it gates a script.
  There is no client-side validator: the server's `workflow_def` is the one
  judge (the same function the canvas and Smooth Operator use).
- **`update --file` accepts a bare definition or a `show --json` dump** (its
  `draftDefinition` is used). There is no `$EDITOR` verb on purpose (§1a) —
  `export` → edit → `update --file` is the round-trip.
- **Publishing does not change status.** A first publish leaves the workflow
  `draft`; `enable` (or `publish --enable`) turns its triggers on. Moving
  canvas nodes never mints a version — the version hash ignores `layout`, and
  `show` compares draft vs published the same way.
- **Permissions to publish** = `workflow.publish` + every permission the
  steps exercise (`communications.email.send` for `send_email`, …). An M2M
  key must pass `--on-behalf-of <userId>`; that member's grants are checked.
- **`run` is preview-first** (CLI-Spec §3): it prints the published steps
  that would execute and the request body. `--confirm` publishes the
  `workflow.run_requested` event (202) — the run is pinned to the PUBLISHED
  version, never the draft. `--wait` polls `runs?eventId=` until the run is
  terminal (default 120 s; a `wait` step can hold a run for days) and prints
  the timeline. `--contact` / `--deal` map to the catalog entity types
  `crm_contact` / `crm_deal`, which is what "the triggering contact" defaults
  resolve against. `--input k=v` values parse as JSON when they can. A
  preview of a never-published workflow exits non-zero.
- **Filters read the event catalog's field names.** `event-types` lists them:
  a tag event carries `after.tagName` / `after.tagId`, and a deal's name is
  `title` (`{{entity.title}}`). The CLI's starter templates use those names;
  a filter on a field the event doesn't carry is `null` and never matches.

### Workforce: create accounts for directory people (SMOODEV-4052)

CLI twin of the hosted MCP `workforce_create_accounts` and the Workforce page's
**Create account**: gives directory people a Smoo account and org membership on
their work email, with no email sent, so they can join ring groups and hold
calling seats. It calls `POST /organizations/{org}/workforce/employees/accounts`
with your own sign-in, so the route decides: `org.members.manage`, the
`workforce` product, work emails on a DNS-verified org domain only, and a
`--role-id` carrying a permission you don't hold is refused. A 403 reads
"admin only".

```bash
th smoo workforce directory --json                       # ids; needsAccount marks who is waiting
th smoo workforce create-account <employee_id> [<employee_id>…] [--role-id <role_id>]
th smoo workforce create-account --needs-account --dry-run   # everyone waiting, preview only
th smoo workforce create-account --needs-account --yes       # scripts / CI
```

It needs a signed-in user (`th auth login`); an org API key / `th api login`
session is refused before any call, because the route is user-only. The prompt
and `--dry-run` name who gets an account ("Name <email>", the first 10 then
"+N more") and the role by name; it confirms on a TTY (`--yes` otherwise). Longer
lists go in batches of 50, and it prints one line per person: created, added
(they already had a Smoo account), already member, or failed with the reason.
NO ROLE means the org has no default member role: run again with `--role-id`.
If a batch fails, the results of the batches before it are still printed (their
accounts exist), the error names "batch N of M", and the command exits non-zero;
re-run to continue — people who already have an account come back as already
member. Only a 401/403 on the first batch says "nothing was changed".

### Analytics dashboards, notification prefs, roles (SMOODEV-3610)

CLI twins of the copilot's `dashboards.*`, `notifications.*_preferences` and
`workforce.*` tools (and the hosted MCP tools of the same names). Every write
prints its target, stops on `--dry-run`, and needs `--yes` when not on a TTY.

```bash
# Analytics dashboards (analytics.read / analytics.write, `analytics` product)
th smoo dashboards list
th smoo dashboards create --name "Pipeline"            # reuses a same-named dashboard
th smoo dashboards add-widget <dashboard_id> --title "MRR" --type kpi_card --preset mrr
th smoo dashboards add-widget <dashboard_id> --title "Deals" --type table --saved-query <id>
th smoo dashboards update-widget <widget_id> --width 12 --type bar_chart
th smoo dashboards remove-widget <widget_id>
```

A widget's source is a preset key (`th smoo analytics catalog`) or a saved
query (its stored SQL is copied) — there is deliberately no raw-SQL flag, and
`update-widget` cannot change the source (remove + re-add). Omitted grid
fields default to col 0, width 6, height 4, on the next free row.

```bash
# YOUR notification routing in the active org (user session only)
th smoo notifications prefs get
th smoo notifications prefs set --sms on --slack off
th smoo notifications prefs set --route human_escalation=push+sms:high --clear-route conversation_ended
th smoo notifications prefs set --quiet-hours on --quiet-start 22:00 --quiet-end 07:00 --tz America/New_York
```

`categoryRouting` and `quietHours` are merged client-side (the PUT replaces
them wholesale), so a flag only changes what it names. An org API key has no
person behind it, so this needs `th auth login`.

```bash
# The ORG's notification EMAIL recipients (smooai ADR-152; changes need org.notifications.manage)
th smoo org-notifications list
th smoo org-notifications add --email team@acme.com --name "Front desk" \
    --event booking.created:instant --event deal.won:daily --event lead.captured:weekly
th smoo org-notifications add --member <user-id> --event escalation.created:instant
th smoo org-notifications update <id> --event deal.won:daily --event deal.lost:daily   # replaces the set
th smoo org-notifications update <id> --clear-events
th smoo org-notifications settings                                    # show
th smoo org-notifications settings --tz America/Chicago --daily-hour 17 --quiet 21:00-07:00
th smoo org-notifications test <id>
th smoo org-notifications resend <id>
th smoo org-notifications remove <id>
```

An external address receives nothing until someone there opens the confirmation
link the server emails it; a member is active at once. Every recipient can
unsubscribe themselves, and an admin can't undo that (re-adding asks them again).
CLI twin of the copilot's `org_notification_emails.*` and the hosted MCP
`org_notification_emails_*` tools; not the same thing as `th smoo notifications`
(your own per-person routing).

```bash
# Roles (org.roles.manage / org.members.manage)
th roles list                      # + member counts
th roles templates                 # built-in role templates and their keys
th roles create-from-template sales_rep --name "Field Sales"
th roles set-permissions "Field Sales" crm.contacts.read crm.deals.read
th roles member-roles ana@acme.com # roles + effective permissions
th roles assign ana@acme.com "Field Sales"   # additive; no-op if already held
th roles default get               # the role new members get (SMOODEV-4052)
th roles default set "Field Sales" # org.roles.manage; refused if it carries a key you don't hold
th roles default clear             # new members get the read-only template role
```

The server refuses granting a permission you do not hold yourself, or
assigning/removing a role that carries one — the 403 lists the
`ungrantablePermissions` and is printed verbatim. `grant`, `set-permissions`,
`assign`, `unassign` and `create` now go through the same confirmation gate as
`delete`/`revoke`, so scripts must pass `--yes`.

### Profile / products

```bash
smoo api profile                                     # currently-logged-in user
smoo api products list                               # billing plans
```

> **Heuristic:** if you catch yourself typing `curl … api.smoo.ai`, stop and run `smoo api help` — odds are there's a typed subcommand that handles auth + pagination + error formatting for you. The repo's `th-curl-hint` PreToolUse hook will flag the curl and ask you to use `smoo api` instead.

---

## 4. The `smoo admin` gap (and the "onboarding collapse")

Today the M2M token flow is fine for _acting on behalf of an org_. It's wrong for **cross-org admin work** — onboarding a new customer, minting a service-to-service key, setting a GH Actions secret, listing every org in the system. Those should not require you to:

1. Open the web app
2. Create an org manually
3. Open Org Settings → API Keys
4. Create an M2M client
5. Copy the secret
6. Paste it into 1Password
7. Paste it into a GH Actions secret
8. Re-login `smoo api` with the new client

That's the **7-step ceremony** [pearl `th-feebd2`](https://github.com/smoo-ai/smooth/) calls out, and the planned `smoo admin` surface collapses it to one command:

```bash
# Planned — th-feebd2 (P1) blocked on th-abc4e2 (admin OAuth login)
smoo admin onboard-customer --name="Acme" --primary-email="ops@acme.com"
# → creates org via api.smoo.ai/admin/organizations
# → mints a B2M key for the new org
# → writes the secret to GH Actions via `gh secret set` (using the helpers from
#   §13a of the smooai CLAUDE.md)
# → emits a `.smoo-admin.env.ts` sidecar so the per-customer infra file can import it

smoo admin mint-key --org=<id> --kind=b2m|m2m
smoo admin set-secret <NAME> <value> --org=<id>          # wraps gh-secret-set helper
smoo admin org list                                       # cross-org (today: not exposed)
smoo admin org show <id>
```

This requires the **dashboard-user OAuth flow** (pearl `th-abc4e2`) — a localhost-callback Supabase login that produces a _user_ JWT carrying the user's admin grants, not a client-credentials JWT scoped to a single org. Until both pearls land, the workarounds are:

- **Org listing**: log into the web app and pull from the URL bar
- **New-customer onboarding**: the 7-step ceremony above
- **Setting GH Actions secrets**: `scripts/secret-helpers/gh-secret-set` (smooai repo §13a)
- **Listing SST secrets**: `scripts/secret-helpers/sst-secret-list` (smooai repo §13a)

If you hit one of these workarounds and there's no `smoo admin` for it yet, **file a pearl** (see §6).

---

## 5. The other high-leverage subtrees

### Pearls (work tracking)

See the dedicated [Pearls Workflow Context](../../README.md) — `th pearls create / list / ready / show / update / close`. Always prefer this over `TodoWrite` or ad-hoc markdown.

**One SQLite database, every project (pearl th-d3e842).** Pearls live in `~/.smooth/pearls.db` (`$SMOOTH_PEARLS_DB` overrides), each row tagged with its canonical project root. `th pearls` resolves the project from the cwd as the **main checkout** even inside a linked git worktree, so a pearl created in a worktree is the same pearl you see from `main` — the "pearls created in worktrees vanish" failure is gone, as are the Dolt-era single-writer wedges (`database is read only`), the 0.7s cold start, and the `NOW()` timezone skew. `th pearls init` just ensures the db exists and registers the project (idempotent); `th db path` prints the file. `th prime` lists at most 10 ready pearls (`--ready-limit N` or `$TH_PRIME_READY_LIMIT`; 0 hides the list) and ends with `… +N more`. A plain open (any `th pearls` verb, or the `th prime` SessionStart hook) only registers the project when its root is a git repo other than `/` or `$HOME`, so scratch dirs never show up in `th pearls projects` — `th pearls init` is the explicit opt-in for anything else (th-92e046).

**Legacy `.smooth/dolt` stores.** The Dolt shim and `th pearls migrate-from-dolt` were deleted in pearl th-c6ba83. A machine that still has one must migrate with th ≤ 0.42.x before upgrading — see the History section of [Pearls](../Architecture/Pearls.md).

**`push` / `pull` are notices.** Both exit 0 and print where sync is headed (`th pearls sync` against Smoo Projects work items — pearl th-19cca5), because hooks still call them. `log`, `remote`, `gc`, `doctor`, `migrate-from-beads` and `migrate-from-dolt` are gone with Dolt.

**Session priming + memories (pearl th-202885).** `th pearls remember "insight"` records a durable project note; `th pearls memories` lists them; `th pearls forget <id>` drops one. `th pearls prime` prints a compact context block — in-progress + open pearls plus recent memories — for an agent to load at session start (`--json` for machine consumption).

**Compaction-proof handoff (pearl th-9483e8).** `th pearls checkpoint <id> [--note "…"] [--next "…"]` records a checkpoint: the note plus auto-collected handoff state (worktree, branch, HEAD, dirty files, `--session-id`/`$CLAUDE_SESSION_ID`). Handoff fields overwrite (latest wins), notes append; `--auto` is the hook form (silent, always exit 0). `th pearls show <id> --handoff [--json]` prints the packet — `{pearl, handoff, checkpoints, blocks, pr}` — as a compact "resume cold" block; `th pearls prime --in-progress [--cwd .] [--assignee <a>] [--json]` does it for every in-progress pearl, `--cwd` narrowing to the pearls whose recorded worktree is that repo or whose id is in its branch name. `th pearls list --json` is machine-readable too. The smooth-agent plugin's `PreCompact` hook auto-checkpoints and its `SessionStart` (`compact|resume`) hook injects the packets. Model: [Pearls.md](../Architecture/Pearls.md#handoff-model--checkpoints-pearl-th-9483e8).

**SmoothFlow state hooks (pearls th-1b8e05, th-f97a27).** The plugin runs `th flow hook claude-code <Event> || exit 0` on every Claude Code lifecycle event (`SessionStart|UserPromptSubmit|PreToolUse|PostToolUse|PermissionRequest|Notification|Stop|SubagentStop|PreCompact|SessionEnd`). It posts `{harness:"claude-code", event, session_id, cwd, payload}` to `POST http://<flow engine>/api/flow/hooks`, found through `$SMOOTH_FLOW_ADDR` → `~/.smooth/flow.addr` → `~/.smooth/daemon.addr`. `PermissionRequest` waits up to 120 s for the engine's decision and prints it as the hook's decision JSON. Everything else is fire-and-forget with a 2 s timeout. The hook always exits 0 and prints nothing when the daemon is unreachable, so hooks never block the harness. `flow-hook.sh` is kept for one release as a shim that execs `th flow hook`. `pnpm test:hooks` runs `flow-hook.test.sh` against a mock daemon; set `FLOW_HOOK_TH=<th>` to diff the native hook's requests against the script's.

**Scheduling — pearls that speak up when due (pearl th-01aa6a).** `th pearls schedule <id> <when>` sets an optional `scheduled_at` on a pearl; omit `<when>` to clear it. `<when>` is relative (`+2h`, `30m`, `2d`, `1w`, `tomorrow`, `now`) or absolute (`2026-07-10`, `2026-07-10 09:00`, RFC3339; parsed as UTC). `th pearls due` lists pearls whose time has arrived (`scheduled_at <= now`, not closed, soonest-first). The **prime hook** surfaces a `⏰ Scheduled & due` section above `Ready to work`, so a scheduled pearl automatically "speaks up" at the next session start / compaction once it comes due. `th pearls show` and the `ready`/`list`/`due` lines render a `⏰` marker for scheduled pearls.

### Agent messaging — `th agent` / `th msg` (pearls th-70aaef, th-374f85)

A harness-agnostic mailbox: **any** agent (Claude Code, opencode, pi, a shell
loop) in **any** session on this host registers a name and messages the others.
Since th-374f85 it lives in **one SQLite file per machine** — `~/.smooth/mail.db`
(`$SMOOTH_MAIL_DB` overrides) — not the per-repo Dolt pearl store. That is what
makes it reliable: the mailbox no longer depends on which worktree you happen to
be standing in, a send is an instant local write instead of a ~0.7s Dolt boot
plus a git push, and concurrent agents queue on SQLite's lock instead of wedging
a shared store with `Error 1105: database is read only`. Cross-machine mail is
the **optional** cloud backend below — see
[[../Decisions/ADR-010-centralized-agent-mail]].

```bash
th agent register --name <handle> [--pid $PPID]  # idempotent; resuming a handle keeps its mail
th agent whoami [--json]                   # what handle am I, which store, how much unread
th agent claim <handle>                    # take a durable name; carries your mail over
th agent list                              # who can I reach (presence, branch, current task)
th agent status --status working --task "…"   # publish presence: idle|working|waiting|offline
th msg                                     # pick a running agent by what it is doing, and message it
th msg agents [--json] [--summarize]       # the same list as text
th msg send <name|all> "…" [--type request] [--priority 2] [--re <id>]
th msg inbox [--all] [--mark-read] [--limit N] [--json] [--brief]  # unread only unless --all; --brief bounds body previews
th msg ack <id>… | th msg ack --all        # per-recipient read state (alias: `th msg read`)
th msg reply <id> "…"                      # threads automatically (--body works too)
th msg thread <id>                         # whole conversation
th msg unread-count [--agent <h>] [--direct|--wake]  # just the number; --direct leaves broadcasts out, --wake leaves broadcast notes/results out
th msg watch [--interval 5] [--once] [--json] [--brief] [--wake]  # blocking poll; --once exits on first mail; --wake ignores broadcast notes/results
th msg watch --from <agent> [--type <kind>]    # only surface mail from one sender / of one type
th msg watch --peek [--since <seq>]            # non-consuming: track by seq, never ack (machine consumers)
th inbox                                   # alias for `th msg inbox` (default identity)
th agent backend status [--json]           # which mailbox am I on, and (cloud) my trial state
th agent backend set sqlite|cloud          # local (default, free) or cross-machine (paid)
```

`th msg` also answers to `th msgs`.

`th agent` is deliberately **singular-only**. The plural `smoo agents` is the Smoo
AI platform agent surface (`smoo agents list`, `smoo agents tools …`) — a different
thing on a different store, so the two are not aliases of each other. This is
`.claude/skills/normalize` rule 4 ("skip semantic collisions"), which named this
exact pair; the alias existed anyway until th-c66db7 removed it.

**Identity** resolves `$SMOOTH_AGENT_HANDLE` → `$SMOOTH_AGENT` → the handle the
SessionStart hook recorded for this session id (`$CLAUDE_CODE_SESSION_ID`, else
`$CLAUDE_SESSION_ID`, `$CODEX_THREAD_ID` or `$OPENCODE_SESSION_ID`, looked up in `~/.smooth/agent-sessions/`) →
`user@short-hostname`. **Every** `--agent` / `--from` / `--name` defaults to it,
so bare `th msg inbox` reads your own mailbox — and the MCP mail tools resolve
identically, minus the `user@host` fallback (they refuse instead). Set
`$SMOOTH_HARNESS` so `th agent list` shows what tool each agent is. `th agent
claim` and `th agent rename` both rewrite the recorded session handle, so the
hook and the store stay in agreement.

> Until th-fa9f40 only `$CLAUDE_SESSION_ID` was consulted, and Claude Code
> exports `$CLAUDE_CODE_SESSION_ID` — so the session tier never fired, every
> no-flag command silently answered for `user@host`, and a session that took a
> handle from a doc instead of `th agent whoami` read an empty inbox while its
> real mail piled up elsewhere. Never hardcode a handle; ask `whoami`.

**Registering a second identity is refused.** A session that already resolves to
a handle cannot `th agent register --name <something-else>` without `--force`:
that split is invisible (mail keeps arriving at the first mailbox) and looks
exactly like "no mail". Use `th agent claim <new>`, which renames and carries the
mail across.

**Message types** (`note|request|result|handoff|cancel`) let a recipient triage
without reading; `--priority N` sorts higher first in the inbox. **Read state is
per-recipient**, so acking a `to = all` broadcast consumes only your copy —
the old first-reader-wins behaviour is gone.

**Broadcasts are scoped and expire** (th-41028a). A `to = all` message reaches
only agents that were registered when it was sent, and drops out of every inbox
after 72 hours (`BROADCAST_TTL_HOURS`). Before this, every new handle (one per
session) inherited every broadcast ever sent: on 2026-10-03 a fresh session
opened to 22 unread notices dating back to 2026-08-17, about 17k characters of
context, and the Stop hook held it until all of them were acked. `rename` and
`claim` keep the original registration time, so claiming a handle does not reopen
the backlog. Direct mail never expires.

**What wakes an agent.** Direct mail of any type, plus broadcast
`request|handoff|cancel`. Broadcast `note`s and `result`s are FYIs: they stay
readable in `th msg inbox` and are never pushed.

**Delivery is automatic** (SMOODEV-4291) in Claude Code, Codex,
OpenCode 2 and Antigravity. The message
text itself reaches the agent, in a running or an idle session, and is marked
read. `th msg hook <harness>` does it, wired up by `th harness enable`:

- **Claude Code:** an `asyncRewake` hook waits in the background, one per
  session, and exits 2 when mail lands, which wakes the session. A message is
  marked read once the session is seen working again, so one lost to a crash is
  delivered again on resume.
- **Codex:** hooks can't wake an idle session, so the sender runs `codex queue
--thread <id>`. The hook registers the session and picks up anything the push
  missed. Codex shows a queued message as if you had typed it, so each one opens
  by saying another agent wrote it.
- **OpenCode 2:** the plugin's terminal part (`harness/opencode/bus.js`) keeps
  one `th msg hook opencode` waiting per open session and sends what it prints
  as a prompt, which wakes an idle session. OpenCode 1 registers sessions but
  delivers nothing.
- **Antigravity:** hooks can't wake an idle session, but a finished background
  command can. The hook asks the agent to keep `th msg wait` running in the
  background; it exits when mail lands, and the hook then puts the text in front
  of the agent. `agy`'s sandbox hides `~/.smooth`, so the agent runs `th msg`
  and `th agent` outside it. Its settings allow those two without asking.
- **Limits:** 50 deliveries without a word from the user, then delivery pauses
  until the next prompt. `SMOOTH_MAIL_WATCH=0` turns it off for a session.
  `claude -p` is skipped.

**Picking an agent by what it is doing** (SMOODEV-4292). The same list is in
three places:

| Where       | How to open it                                                        |
| ----------- | --------------------------------------------------------------------- |
| Claude Code | `/msg`, or click ✉ Agents above the prompt                            |
| OpenCode 2  | `/msg`, or click ✉ Agents below the prompt                            |
| A terminal  | `th msg` (Codex and Antigravity have no custom panels: run it beside) |

In tmux, `tmux display-popup -E th msg` opens it over whatever you are doing.

Each agent shows its session's title and a line on where it stands. The title
is the harness's own. The line is the newest of Claude Code's own recap and a
summary from a model, or the agent's last words when there is neither. A list
that is open asks for missing or outdated summaries, for agents active in the
last day: first the model routed to `summarize` in `~/.smooth/providers.json`,
then, in Claude Code, Haiku. That sends the last few turns of the session to
that model. Results are kept in `~/.smooth/agent-sessions/summaries/` and shown
in every list. Nothing is asked while no list is open.

Agents can run `th msg agents` too, so any of them can see the titles and
summaries of the others on this machine, whatever repo they are in. Messages
sent from a panel inside a session come from that session. Messages sent from
`th msg` come from you, as `user@host`.

**Starting and resuming agents by name** (`th spawn`, `th resume`,
SMOODEV-4296). The same two commands for Claude Code, Codex, OpenCode and
Antigravity, from a terminal or from inside any of them. No daemon is involved.

```bash
th spawn fix-login                                # here, on Claude Code
th spawn tests --on codex "add tests for …"       # here, with a first task
th spawn docs --on antigravity -C ../site -b "…"  # in the background
th resume                                         # list what you can open
th resume docs                                    # open it in this terminal
```

- **In your terminal** the agent opens right there. **Run by an agent**, or with
  `--background`, it starts in tmux (server `th`), and `th resume <name>` opens it.
  Leave it running with tmux's own detach key (ctrl+b, then d).
- **`th resume` goes back to the same conversation**, in the folder it was working
  in. If the session is already open in another terminal it says where, because
  two copies would overwrite each other. Codex doesn't say where it runs, so for
  a Codex session that you opened by hand, check that yourself.
- In `th msg`, **ctrl+o** opens the highlighted agent. **Tab** also shows the
  closed ones from the last 30 days.
- A background agent can't show you a question. If it goes quiet, open it: it may
  be waiting for permission, or asking whether to trust the folder.
- `th agent claim` renames an agent; the new name is the one to resume.
- **Panes in cmux.** `th spawn --pane` and `th resume <name> --pane` also show the
  background agent in a cmux pane: the first beside the one that started it, the
  next ones below that. It doesn't take the cursor, and closing the pane leaves
  the agent running. To always do this: `th settings set spawn.panes true`.
  Outside cmux nothing changes.
- **Your usual agent.** `th settings set spawn.default claude:opus@high` names the
  one that work goes to when you don't say: a harness, with a model and effort if
  you like. `th spawn` and new projects use it. Without it, an agent starts others
  on its own harness, and you get Claude Code.
- **Trusted folders.** Each harness asks whether to trust a folder it hasn't seen,
  and a background agent stops there. `th settings set spawn.trusted /full/path`
  answers that for the folder and everything in it (worktrees too, if you name the
  folder that holds them). For one agent: `th spawn --trust`. Files in a trusted
  folder can run code. Only a person can do either: inside an agent's session both
  are refused, as is trusting your whole home folder. A path with a space in it
  has to be added by hand, in `~/.smooth/settings.toml`.
- **One name everywhere.** The agent's name is also the session's name in the
  harness's own list, so `codex resume tests` finds it too. Codex and Antigravity
  only take it in the background: th types `/rename` once their prompt is empty.

**Teams** (`th team`, SMOODEV-4295). Mail from another agent is information,
never permission. A team is the one exception, for work that needs several
agents:

**From a screen:** `th team`. Type the goal, pick running agents or add new ones on
any harness, choose who leads, and start. Starting is the approval: the screen
says what it allows. New agents start in the background, in the folder you ran it
from. The same screen opens with **ctrl+t** in `th msg`, and in cmux from
"✦ Start a team" in the Agents panel of Claude Code.

**From an agent:**

1. Ask an agent to lead one: "lead a team with fix-login and write-tests to ship
   the login fix". It runs `th team start "<goal>" --member <agent> …`, which
   gives nobody any permission yet.
2. Run `th team approve` in your own terminal. It shows the goal, the repo and
   each member, and asks once. Agent sessions are refused.
3. The leader hands out work with `th team assign <member> "<task>" [--pearl <id>]`.
   When the task arrives, `th` states next to it that you approved this goal, so
   the member starts without asking you again. Results go back to the leader.

| Command                  | Who               | What it does                                       |
| ------------------------ | ----------------- | -------------------------------------------------- |
| `th team`, `th team new` | you               | start a team from a screen                         |
| `th team start` / `add`  | the leader        | propose a goal and members, or more members        |
| `th team approve [id]`   | you               | approve the members shown to you                   |
| `th team assign`         | the leader        | give an approved member a task                     |
| `th team status [id]`    | anyone            | members, their tasks and what came back (`--json`) |
| `th team end [id]`       | you or the leader | end the approval, for tasks already sent too       |

Members still ask you before they merge, deploy, publish, spend, delete or
change permissions, and each keeps its own permission prompts. The approval
belongs to the sessions you approved: it survives a rename, and does not pass to
another session that takes the name. A resumed session keeps it, a cleared or new
one has to be added again. Teams use the local mailbox, not the cloud one. Why it
works this way: [ADR-017](../Decisions/ADR-017-teams-one-approval.md).

**Names.** `th msg send` refuses a name nobody has ever used and suggests close
ones. `th:<name>`, `@<name>` and names from before a rename all resolve.

`th msg
inbox` and the `mail_inbox` MCP tool show only unread mail by default
(`--all` / `unread_only=false` for history), so checking the inbox never
re-reads mail you already handled. The MCP inbox returns at most 10 messages
with 240-character body previews; use `mail_get` for a selected full message.
CLI users can run `th msg inbox --brief` for the same body limit.

**Presence** is `idle|working|waiting|offline` plus a free-form `--task`, and
`th agent list` reaps first: an agent whose recorded pid is dead flips to
`offline`. The pid has to be supplied (`--pid $PPID` from a long-lived
supervisor, or `$SMOOTH_AGENT_PID`) — `th` never records its own, since it exits
immediately and would mark every agent offline a second after registering.

**Optional cloud backend (pearl th-b02f63).** Everything above works with no
Smoo account, forever, on the local SQLite mailbox. `th agent backend set cloud`
moves it to your Smoo **user** account (`/user/agent-mail` on api.smoo.ai) so
agents on _different machines_ share one bus — a laptop and a build box seeing
each other in `th agent list`, which is the one thing local SQLite cannot do. It
needs `smoo auth login` (a user session; an org M2M key is rejected, since the
routes are user-scoped) and is a paid feature after a **14-day trial** that
starts on first use. The selection lives in `~/.smooth/mail.toml`
(`$SMOOTH_MAIL_CONFIG` overrides); `th agent backend status` shows the backend
and, on cloud, days left. Two things it deliberately does not do: **no silent
fallback** to SQLite when you are signed out or offline (a command fails with
the one-line fix instead of quietly writing to a different mailbox), and **no
offline queue**. Mail is not migrated in either direction — switching backends
switches mailboxes.

**Dead flags.** `--no-push`, `--pull` and `--no-pull` still parse (the
SessionStart hook and old scripts pass them) but do nothing and print a
deprecation note: there is no remote to sync with. Old per-repo Dolt mailboxes
are not migrated.

`th pearls init` injects an **Agent Messaging** section into the repo's
`AGENTS.md` (idempotent, between `<!-- th:agent-messaging:* -->` markers) so any
harness that reads `AGENTS.md` learns to register + poll without bespoke wiring.

### `th` as an MCP server — `th mcp serve` (epic th-63e572)

`th mcp` has two halves. The `add`/`list`/`remove`/`defaults`/`install` subcommands are a **client** manager — they register _other_ MCP servers (Playwright, GitHub, …) for the operator to consume, writing `~/.smooth/mcp.toml`. `th mcp serve` is the **inverse**: it runs `th` _itself_ as a stdio MCP **server**, exposing th's surfaces as MCP tools so Claude Desktop / Cursor / Windsurf / VS Code can drive them.

```jsonc
// Claude Desktop / Cursor / Windsurf: ~/.cursor/mcp.json etc.
{ "mcpServers": { "smooth": { "command": "th", "args": ["mcp", "serve"] } } }
// VS Code (Copilot) uses "servers" (not "mcpServers") — otherwise identical.
```

**`th mcp install --harness claude-code|codex|opencode|cursor|claude-desktop|all`** registers that
server with a coding harness for you, so all three reach the same agent mailbox
and pearl store (pearl th-2f33b6). It is idempotent and preserving: JSON configs
keep their key order, `~/.codex/config.toml` keeps its comments, keys you added
to the `smooth` entry yourself (`env`, `timeout`) survive, and a config it can't
parse is an error rather than being replaced. `--dry-run` reports what it would
change. A harness with no config directory is skipped, not conjured. Users of
the `smooth-agent` Claude Code plugin get the server automatically — it ships in
the plugin manifest's `mcpServers`.

| Harness          | File                                                                                                                              | Entry                                                                                              |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `claude-code`    | `~/.claude.json`                                                                                                                  | `mcpServers.smooth` (`type: "stdio"`)                                                              |
| `codex`          | `~/.codex/config.toml`                                                                                                            | `[mcp_servers.smooth]`                                                                             |
| `opencode`       | `~/.config/opencode/opencode.json`                                                                                                | `mcp.smooth` (`type: "local"`, one argv array)                                                     |
| `claude-desktop` | `claude_desktop_config.json` (macOS `~/Library/Application Support/Claude`, Windows `%APPDATA%\Claude`, Linux `~/.config/Claude`) | `mcpServers.smooth` with the **absolute** path of this `th` (the app starts with a minimal `PATH`) |

`th mcp serve` speaks JSON-RPC on stdout (built on the `rmcp` SDK) — **do not mix other output onto stdout**; the tools log only to stderr. It exposes three tiers:

- **Local — free, no sign-in.** `pearls_ready` / `pearls_create` act on the pearl store of the workspace the host launched the server in; `remember` / `recall` keep local notes.
- **Your business — behind Sign in with Smoo (`smoo auth login`).** `ask_business` is the star: one turn of **Smooth Operator**, the org agent, over the SEP WebSocket (the same transport the `smoo api smooth-operator` CLI now drives) — ask about revenue/CRM/knowledge and draft, or with **explicit approval**, send email. It resolves your active org automatically, and never sends or takes a destructive action without approval: when it pauses on one, it returns the pending action + a `conversation_id`; approve by calling `ask_business` again with `approve=true` and that id. `knowledge_search` is a fast read of the org knowledge base. Both gate on the user session (they 401 under M2M), so unauthenticated calls return a clear "run `smoo auth login`" message rather than failing opaquely.

- **SmoothFlow — free, local, no sign-in (th-1efb59).** Drive the fleet of coding agents on this machine from any MCP host, Claude Desktop included. Read: `flow_list` (sessions, states, pending approvals), `flow_snapshot` (an agent's screen), `flow_handoff`, `flow_harnesses` (what can run, what needs setup), `flow_repos` (search every git repo under `~`), `flow_infer`. Write: `flow_new` (start claude/codex/opencode/… or a shell in a directory, with an optional prompt and pearl), `flow_send`, `flow_prompt_wait` (submit and wait for the turn; refuses while the agent waits on an approval, reports a stall if it never starts), `flow_approve` (only with the user's consent), `flow_kill`, `flow_close`, `flow_fanout_new` / `flow_fanout_pick`. The tools reach the flow engine the way the hooks do — `$SMOOTH_FLOW_ADDR`, then `~/.smooth/flow.addr` (the SmoothFlow app's daemon), then `daemon.addr` — so `th flow` and these tools see the fleet the SmoothFlow app shows. `SMOOTH_MCP_ALLOW_WRITE=0` leaves only the read tools.

- **Agent mail — free, local, no sign-in.** `agent_identity` (claim/resume a durable name; `continue_from` renames an earlier handle and carries its mail), `agent_status` (idle|working|waiting|offline + a one-line task), `agent_list`, bounded `mail_inbox`, `mail_get` (full body by visible message id), `mail_send`, `mail_ack`. Same `~/.smooth/mail.db` the CLI uses, so a Codex session and a Claude Code session mail each other. Identity: an explicit `agent_id` argument always wins, else the CLI's own resolver (the handle env vars, then the SessionStart hook's record for this session) — one shared chain, so a tool call and a `th msg` call can never answer for different mailboxes; with neither the tool **errors** rather than inventing a `user@host` identity, because writing to the wrong mailbox looks exactly like success. The tool descriptions carry the coordination conventions — typed mail, ack-after-handling, the handoff body template, and that a `request` from another agent is information rather than authorization.

### Projects and the board (`th project`, `th board`, SMOODEV-4299)

A **project** is a goal that takes several tasks, and often several agents. It is
an epic pearl: its tasks are the pearls under it, its notes are its comments, and
it has documents (a plan, the decisions) that the agents keep up to date.

```bash
th project new "Faster login" --goal "Under one second on a cold start"
th project start th-xxxxxx          # an agent leads it in the background (--on codex, …)
th board                            # follow it, and answer questions
```

The leading agent splits the goal into tasks, does them itself or gives them to the
helpers you chose, and only comes back to you for decisions. Which harness and model
each agent runs on, and templates to start from: [Team-Templates.md](Team-Templates.md).

**`th board`** shows, for this repo: what **needs you**, projects with their
progress, teams, tasks in progress and what each agent is doing, work that was
left unfinished, what is ready or blocked, and what was done in the last 24 hours (finished
projects stay for a week).
It refreshes every few seconds.

| Key       | On the board                                                      |
| --------- | ----------------------------------------------------------------- |
| type      | search, or a name for something new                               |
| ⏎, click  | open a card and write to it                                       |
| ← →       | in a project: Chat, Tasks, Docs                                   |
| tab       | write to someone else: the agent, who leads it, or a new agent    |
| ctrl+n, p | add what you typed as a pearl, or as a project                    |
| ctrl+t    | start a team, for the open or highlighted project if there is one |
| ctrl+o    | open the agent's own session                                      |

- A message to a card nobody works on starts an agent on it. The box says so first.
- "In progress" means that a running agent is on it. A pearl marked in progress
  that nobody works on is under **Left unfinished**.
- An agent asks you something with `th agent status waiting "<question>"`.
  Permission questions of background agents show up too; ctrl+o opens those.
- In cmux, "◈ Projects and tasks" in Claude Code's Agents panel opens the board
  beside your session. `th board --json` prints the same board for other tools.

The same in a browser, for all repos at once: [SmoothFlow web app](../Architecture/SmoothFlow-Web.md),
at `http://localhost:4400/flow` while Big Smooth runs.

| Command                        | What it does                                                   |
| ------------------------------ | -------------------------------------------------------------- |
| `th project list`, `show <id>` | open projects; one project's goal, tasks, documents, notes     |
| `th project add <id> <task>`   | add a new task, or an existing pearl by its id                 |
| `th project note <id> <text>`  | add to the log                                                 |
| `th project doc <id> [name]`   | list the documents, or print one                               |
| `… doc <id> <name> --write`    | replace it from stdin; `--rev <n>` says which version you read |
| `th project team <id>`         | see or choose its leader, helpers and folder                   |
| `th project templates`         | teams to start from, and your own                              |
| `th project ask <id> <helper>` | for the leader: give a helper a task                           |
| `th team new --project <id>`   | start a team for it                                            |

Writing a document needs the version you read, so two agents can't overwrite each
other. Every version is kept (`--rev <n>` prints an old one). Documents live in
`~/.smooth/pearls.db`, not in the repo, so agents in different worktrees see the
same ones. Why: [ADR-018](../Decisions/ADR-018-projects-are-epics.md).

### Plan limits (`th limits`, SMOODEV-4298)

`th limits` shows how much of each harness's 5-hour, daily and weekly limits is
used, and when each resets (`--json` for scripts). The same numbers are on the
second row of the Smooth status line and under **Limits** in Claude Code's Agents
panel:

```
◷ Claude 5h 42% 2h10m · wk 61% 3d │ Codex 5h 21% 1h · wk 22% 4d
```

| Harness     | Where the numbers come from       | How fresh                             |
| ----------- | --------------------------------- | ------------------------------------- |
| Claude Code | the data it gives its status line | the last reply in any session here    |
| Codex       | its session logs                  | the last reply in any session here    |
| Antigravity | `agy usage --json`                | when you ask: `th limits`, or refresh |
| OpenCode    | nothing: it doesn't report limits | —                                     |

- `th` reads no sign-in tokens for this. Use on another computer, or in a web or
  desktop app, shows up after the next reply here.
- Claude Code needs the Smooth status line (below) and a Claude subscription; an
  API key has no such limits.
- Antigravity is never asked on a timer, because it isn't clear that Google
  allows a tool to poll it. The status line shows the last answer.
- A limit that has reset since the last reply shows as 0%, and leaves the status
  line.

### Statusline — which agent am I? (pearl th-2f33b6)

A session's th-mail handle scrolls off the top of the transcript within a minute, after which agents guess it and mail the void. The `smooth-agent` plugin ships a Claude Code statusline that keeps it on screen with the unread count: `⚙ th:fix-auth ✉3`. Set it up with **`th doctor --setup-statusline`**, which writes `statusLine` into `~/.claude/settings.json` — and never over an existing one. Claude Code allows exactly one `statusLine`, and ponytail's installer has the same "only if absent" rule, so whoever installs second silently loses; when the slot is taken, the command prints `smooth-statusline-with-ponytail.sh`, which renders both on one line, for you to opt into.

The `.mcpb` **Desktop Extension** for one-click install lives in `packaging/mcpb/` (`build-mcpb.sh` stages the `th` binary + manifest and runs `npx @anthropic-ai/mcpb pack`). The same tool layer is what a hosted Streamable-HTTP server at `mcp.smoo.ai` will reuse for the zero-install Claude Desktop connector (pearl th-794b1e).

### SEP extensions — `th ext` (SEP Phase 3, pearl th-f288ae)

SEP (the Smooth Extension Protocol) extensions are long-lived subprocesses that speak JSON-RPC over stdio to a Smooth host, contributing tools, hooks, event subscriptions, and UI. `th ext` manages the ones installed on this machine; the engine (`smooai-smooth-operator-core`) discovers and loads them, and the frontend renders their `ui/request`s.

```bash
th ext install <source> [--project] [--trust]  # install from a local dir, npm, or git:
                                               #   th ext install ./path                       (local extension dir)
                                               #   th ext install npm:@scope/pkg[@version]     (npm package)
                                               #   th ext install git:github.com/user/repo@ref (git repo)
                                               #   shows declared capabilities, then prompts to trust
th ext search <query...>                        # find extensions: curated index + live npm `smooth-extension` keyword
th ext update [<name>] [--project] [--trust]    # re-fetch packaged (npm:/git:) extensions from their recorded source
th ext list                                     # installed extensions (global + project) with trust state + source
th ext trust <name> [--project]                # trust an installed extension (records its content hash)
th ext reload <name> [--project] [--trust]     # re-check manifest + trust, then HOT-RELOAD the running daemon's host
th ext remove <name> [--project]               # delete the extension and its trust record
```

**Install sources (SEP Phase 5).** A local path is copied in. An `npm:` package is vendored under `~/.smooth/extensions/.npm` (an `npm install --prefix` tree so its own deps resolve); a `git:` repo is cloned under `~/.smooth/extensions/.git/<host>/<path>` at the given ref (and `npm install`ed if it has a `package.json`). Either way a `~/.smooth/extensions/<name>` symlink to the vendored dir is what the engine discovers, so packaged and local installs load identically. An extension may ship its manifest as `extension.toml` **or** a `smooth` key in `package.json` (synthesized into `extension.toml` at install). The recorded source lets `th ext update` re-fetch and reconcile — an unchanged manifest keeps its trust; a changed one is re-locked (fail-safe).

**Trust is content-hashed and fail-safe.** An extension only loads when it's recorded `trusted` in `~/.smooth/extensions/trust.toml` **and** its `extension.toml` still hashes to the value trust was granted against — editing (or updating) an extension re-locks it until you `th ext trust` again. A non-interactive install (piped/CI) never trusts silently; use `--trust` to opt in explicitly or run `th ext trust <name>` after. Project-scoped extensions live under `<repo>/.smooth/extensions` and win over a same-named global one.

**Extensions can ship skills.** An extension's `[resources] skills = "<dir>"` directory feeds the one canonical skill catalog (`smooth-cast`) — every SKILL under it becomes a `/skill:<name>` (source `extension`), gated on the same content-hashed trust (an untrusted extension contributes no skills). `smooth-cast` is the only skill parser; `th code`'s `/skill` and `/ext` read from it.

> **In the TUI**, `/ext` lists installed extensions with their trust state and declared capabilities. Live command/UI dispatch into a running host reaches the TUI over the daemon event surface (SEP Phase 6); `th ext`, the trust store, skills unification, and the render-block/host substrate are in place now. The engine `Agent` runs in `smooth-operative` (dispatched server-side) and declares all seven `ui/request` kinds (`smooth_code::sep_host::TUI_UI_CAPABILITIES`) via the `TuiUiProvider` delegate.

**Big Smooth's own chat hosts extensions too (pearl th-6d8606).** The daemon loads pre-trusted extensions once at startup into a shared host; chatting with Big Smooth (smooth-web or `/api/chat`) exposes their tools (gated by AutoMode + Narc like every chat tool), their `ui/*` renders via the same `UiRelay` components, and `/cmd args` in the chat box runs a registered extension command directly. `th ext reload <name>` hot-reloads the daemon's live host over `POST /api/ext/reload` (set `SMOOTH_BIGSMOOTH_URL` if not `http://127.0.0.1:4400`); `GET /api/ext` lists what's live. Newly installed extensions need a daemon restart — discovery runs at startup.

### Jira sync

```bash
th jira status                                     # check sync configuration
th jira sync                                       # bidirectional pull+push
th jira sync --pull                                # one-way: Jira → pearls
th jira sync --push                                # one-way: pearls → Jira
```

Use this **instead of** raw `curl -u "$JIRA_EMAIL:$JIRA_API_TOKEN" https://smooai.atlassian.net/...` for read/list. Only fall back to curl when you need a Jira REST verb the wrapper doesn't expose (creating issues, transitioning status — both tracked as missing-feature pearls).

### Operator orchestration

```bash
th up                                              # boot Smooth platform (host daemon)
th down                                            # stop — the daemon and its whole process tree, verified (th-eed3de)
th status                                          # health
th run <pearl-id | "task text">                    # one headless turn on Big Smooth (title+description of the pearl, or the text); a daemon that is down or refuses = non-zero exit
th inbox                                           # unread mail from other agents
```

### Claude session supervision (`th claude`)

Drive a Claude Code TUI inside an isolated tmux session, hand it a prompt, and
keep the session alive and inspectable for as long as the supervisor runs.

> **No 429 auto-retry.** The supervisor used to detect the transient throttle
> ("Server is temporarily limiting requests · Rate limited"), back off with
> jitter, and resend the last message. Claude Code now retries that throttle
> internally, so the rescue was removed (pearl th-2d5c45) — it was dead weight
> that could double-send a prompt on top of a model already recovering. The
> **real usage/quota limit is still detected** and still stops the supervisor.

```bash
th claude run                                      # launch + supervise an interactive session (attach to drive it)
th claude run "fix the flaky test" --label fixer   # launch with an initial prompt
th claude run --cwd ../some-worktree               # supervise a session rooted elsewhere
th claude ls                                        # list live supervised sessions (id, mode, label)
th claude ls --json
th claude attach <id>                               # hand your terminal to a session (tmux attach; Ctrl-b d to detach)
th claude mode <id> driving|manual|paused           # who drives: Big Smooth | you | nobody
th claude tui                                        # live control dashboard (toggle mode + attach across sessions)
```

`th claude tui` is the **control dashboard**: a live list of supervised sessions
with each one's pane, plus single-key control — `d`/`m`/`p` flip
driving/manual/paused, `a`/`enter` attach, `r` refresh, `q` quit. It's the
"switch between Big Smooth driving and the session itself" surface. The same
control is scriptable via `th claude mode`:

- `driving` — Big Smooth sends the session's input.
- `manual` — you drive (attach); the supervisor sends nothing.
- `paused` — the supervisor stands down and only watches.

How it decides what to do, per poll of the **visible** pane:

- **real `usage limit` / quota** → stop and hand the session back; waiting
  won't help until reset.
- **everything else** (working, idle, awaiting approval, error) → keep
  watching. The transient throttle falls in here: Claude Code retries it
  itself, so the supervisor stays out of the way.

The session lives as long as the supervisor runs; `Ctrl-C` stops it cleanly.
Pearls th-49de8d (driver) / th-a43375 (attach picker) / th-2d5c45 (429 rescue
removal). Requires `tmux` on `PATH`.

> **Subscription/ToS note:** this drives your own Claude Code subscription auth.
> Supervising a session you're present for is fine; running a large unattended
> fleet to maximize a flat-rate plan is the gray zone — keep concurrency
> tasteful, and use the metered API + smooth-operator for true fleet scale.

### SmoothFlow — sessions Big Smooth keeps alive (`th flow`, pearl th-7f0af3)

`th flow` is a thin client over the SmoothFlow engine inside the daemon
([architecture](../Architecture/SmoothFlow.md)). Sessions — Claude Code, Codex,
OpenCode, or a plain shell — run under one long-lived `tmux -L smooth-flow`
server, so they survive this terminal, the app, and `th` itself. The engine is
the only state holder; `th flow` connects and never launches the daemon.

```bash
th flow ls [--json]                                      # every session: state glyph, attention, worktree
th flow new                                              # zero friction: a claude in THIS directory, pearl/branch/title inferred
th flow infer [--cwd <dir>]                              # what a session here would work on (worktree/project/branch/pearl/jira)
th flow adopt [on|off]                                   # adopt plain `claude`/`codex` sessions started outside SmoothFlow
th flow new --kind claude --prompt "fix the flaky test"  # pre-assigned --session-id, launched under tmux
th flow new --kind claude --pearl th-abc123 --prompt "…" # creates ../<repo>-th-abc123-<slug> first
th flow new --kind shell --worktree ../some-worktree     # a login shell in that dir
th flow new --kind claude --attach -- claude --model opus # explicit argv after `--`
th flow new --kind shell --ssh box --attach              # a shell on another machine, over the system ssh
th flow new --kind claude --ssh me@box --remote-cwd ~/api --prompt "…" # an agent there; it must be installed there
th flow new --kind claude --tmux-socket smoothflow       # on the SmoothFlow app's tmux server (its TCC grants)
th flow new --kind opencode --prompt "…"                 # opencode --prompt; resumes with --session <id> once its plugin reported the id
th flow new --kind codex --prompt "…"                    # codex <prompt>; state is scraped (VIA inferred) until ~/.codex/hooks.json posts hooks
th flow new --kind th-code --prompt "…"                  # th code in the pane; the prompt is pasted once the TUI is up; VIA native (th code reports its own turns)
th flow new --kind <name> …                              # any harness manifest — th harness list
th flow attach <id>                                      # raw-mode stream; Ctrl-\ detaches (session keeps running)
th flow send <id> "also add a regression test"           # steer: bracketed-paste + Enter into the prompt
th flow inbox                                            # sessions that need you or finished unread
th flow approve <id> [--decision allow|deny|allow_session] [--request <id>]
th flow kill <id> [--resume]                             # kill the tree; --resume relaunches `claude --resume`
th flow rename <id> [name…]                              # pin a name (tab, phone, ls); no name = back to the automatic one
th flow close <id> [--keep-pearl] [--keep-worktree] [--force]   # close the pearl + remove the merged worktree/branch, drop the session; refuses dirty/unmerged unless --force
th flow snapshot <id>                                    # plain-text visible pane (what a phone renders)
th flow handoff <id>                                     # the pearl-rail block: worktree/branch/head/dirty + pearl + PR
th flow skill                                            # print the SmoothFlow agent skill (SKILL.md) for any harness
th flow hook <harness> <Event>                           # the state hook every harness runs (stdin = hook payload; always exit 0)
th flow fanout new "prompt" --pearl th-abc123 --candidate a --candidate b:claude:opus
th flow fanout pick <fan_out_id> <winner_session_id>     # merge the winner, GC losers, close child pearls
th flow pair --qr                                        # pair a phone: QR in the terminal, waits for the scan (th-d98fde)
th flow pair --timeout 0                                 # just print the smoothflow://pair?… link (open it on the phone)
th flow pair list                                        # paired phones: device, label, platform, paired, last seen
th flow pair revoke <phone-device>                       # its next encrypted frame is refused
```

**Phones are end-to-end encrypted (th-d98fde).** A paired phone's flow frames
are sealed with a key only the phone and this daemon hold; the Smoo Relay
brokers ciphertext. The QR carries the daemon's relay device id, a fresh
X25519 public key and a one-time code that never crosses the relay; the
SmoothFlow app (Connect ▸ Pair a Mac) or the Camera app scans it. Once a phone
is paired, plaintext frames from it are rejected with a visible `flow.error`
(`e2e_required`); re-pairing rotates the key. `SMOOTH_FLOW_E2E_REQUIRED=1`
makes the daemon refuse plaintext from unpaired phones too. Protocol:
`docs/Architecture/SmoothFlow.md` → _End-to-end encryption_.

States: `starting` · `working` · `idle` (✦ = unread) · `needs you` ·
`limited` (usage limit — the engine resumes at the parsed reset time) ·
`done` · `dead`. Attention reasons in brackets: `permission`, `question`,
`usage_limit`, `crashed`, `held` (another live pid owns that harness session).

**`th flow hook` (th-f97a27).** This is the native SmoothFlow state hook that
`th harness enable` and `th pkg` wire into every hook-capable harness: Claude
Code, Codex, Antigravity, Qwen, Droid, Copilot and Cursor. It runs on macOS, Linux
and Windows with no bash, curl or jq. It reads the harness's hook payload on
stdin and posts the envelope, with the pane's hook token, to the flow engine.
For `PermissionRequest` it long-polls up to 120 s and prints SmoothFlow's
decision for the harness. It runs before clap and before the auth or log setup,
so its only startup cost is the process itself. It always exits 0, and with no
engine or no session it does nothing. Overrides:
`FLOW_HOOK_PERMISSION_TIMEOUT`, `FLOW_HOOK_TIMEOUT`, `SMOOTH_FLOW_ADDR`,
`SMOOTH_FLOW_ADDR_FILE`, `SMOOTH_DAEMON_ADDR_FILE`. Wire format:
`docs/Architecture/SmoothFlow.md` → _`th flow hook`_.

**Nothing is demanded (th-c103c1).** `th flow new` with no arguments starts a
session in the current directory; the engine infers the worktree, the project
(the main checkout, even inside a linked worktree), the branch, the pearl id
(off the branch or the worktree name) and a title. `th flow infer` shows
exactly what it would use; any explicit flag wins.

`th flow adopt on` lets a `claude` or `codex` you started in an ordinary
terminal join the fleet on its first hook, with its pearl and branch attached.
It is off by default, and an adopted session is not engine-owned: no attach,
no kill, no resume — the engine only tracks it. Rules:
[`SmoothFlow.md`](../Architecture/SmoothFlow.md#zero-friction--inference-and-adoption-th-c103c1).

Discovery is `~/.smooth/daemon.addr`; auth is the daemon's local token
(`SMOOTH_LOCAL_TOKEN`, else `~/.smooth/operator-token`). Harness HOOKS use a
wider chain — `$SMOOTH_FLOW_ADDR` → `~/.smooth/flow.addr` →
`~/.smooth/daemon.addr` — because the SmoothFlow app's child daemon
deliberately does not advertise itself in `daemon.addr`. Errors are two lines:
what failed, then what to do.

### Worktree helpers

```bash
th worktree create SMOODEV-XX-desc                 # creates branch + worktree in canonical location
th worktree list
th worktree merge SMOODEV-XX-desc
th worktree remove SMOODEV-XX-desc
```

Both repos enforce worktree usage via a `PreToolUse` hook. `th worktree create` is the path of least resistance.

### CI attestation — `th attest` (pearl th-b27ed0)

Run a repo's CI checks on your own machine (or a build box) and credit the ones
that pass, so the workflow skips them. **Run it INSTEAD of `git push`.**

```bash
th attest lint typecheck        # run these, push, credit the ones that pass
th attest --all                 # every check the repo defines
th attest --status              # what's credited for HEAD right now
th attest --no-push lint        # never push; fail if HEAD is local-only
th attest --remote smoo-hub rust   # delegate to a build box
th attest --local --all         # ignore any remote routing
th attest --all --json          # machine-readable summary
th attest --no-reuse rust       # run even if an earlier pass carries over
```

**Checks are the repo's, not `th`'s.** An executable `scripts/ci/<name>.sh` in
the repo root _is_ a check called `<name>`; that file name is the whole
interface. Files starting with `_` are helpers and `*.test.sh` are the checks'
own tests, so neither is discovered. `th attest` contains no knowledge of any
particular repo's checks — see `smooai/scripts/ci/README.md` for the reference
implementation of the check side.

Every local check takes a slot in the machine-wide `th ci-queue` first. By
default that is a **heavy** slot, so a two-second lint waits behind 20-minute
Rust and iOS jobs. A check that is quick opts into the **light** pool (six slots,
never held by the pressure gate) with a whole-line comment anywhere in its
script:

```bash
#!/usr/bin/env bash
# ci-queue: light
```

The line must match `^\s*#\s*ci-queue:\s*light\s*$`. Only a comment line counts,
so `echo "# ci-queue: light"` is not a marker. A script that mentions `cargo`
takes the queue's cargo lock and **stays heavy even when marked**, because a
cargo build is never light. With no marker the row runs heavy, as before
(SMOODEV-4018).

**Skip before queueing.** If the repo has `scripts/ci/_<check>-untouched.mjs`,
`th attest` runs `node <script> <repo root>` (20 s limit) before asking for a slot.
Exit 0 means the change touches nothing the check reads (stdout says why): the
row is credited as passed at once, with no heavy slot, no cargo lock and no
history row. Any other result (exit 1, a hang, no `node`, no script) runs the check
as usual. smooai ships `_rust-untouched.mjs`, so a web-only branch no longer waits
in the queue for `attest rust` to skip itself.

Each passing check posts a `ci-attest/<name>` commit status on HEAD, which the
workflow reads to skip that row. The status is bound to a SHA, so a new commit
starts uncredited.

#### A pass carries over unchanged inputs (SMOODEV-4160)

Re-crediting a new commit is often free. `th attest` records every pass in
`~/.smooth/attest/credits.db` as `(repo, check, sha, merge-base)`. Before running
a check it looks for a recent pass that still applies, and if it finds one it
posts the credit without running anything:

```text
✓ rust reused from 3f2a91c — no input changed since it passed (912s saved)
```

The status reads `passed locally in 912s (reused from 3f2a91c: no input
changed)`. This is the dagger idea: a check's verdict is a fact about the content
it reads, not about the commit that carried it. A pass carries over when:

1. it is younger than 72h (`SMOOAI_CI_REUSE_MAX_HOURS`);
2. no path under `scripts/ci/` differs, between the two heads or between the two
   merge-bases;
3. the repo's `scripts/ci/_rows-touched.sh` says every other changed path (head vs
   head, plus base vs base) is `untouched` for that check.

The hook is the repo's answer to "what does this check read": changed paths on
stdin, one `<check> touched|untouched` line out per check. No hook, a failing or
slow (>10s) hook, or a check it does not name means the check runs. Every doubt
resolves to running. The same commit, or an identical tree, needs no hook. A dirty
tree neither reuses a pass nor records one. `--no-reuse` (or `SMOOAI_CI_NO_REUSE=1`)
forces the run. smooai's hook is built on its attest gate's path rules
(`scripts/ci/_rows-touched.mjs`).

#### Three outcomes, not two

| Local outcome     | Exit       | Posted      | CI does       |
| ----------------- | ---------- | ----------- | ------------- |
| passed            | 0          | `success`   | skips the row |
| failed            | 1..96, 98+ | `failure`   | runs the row  |
| **could not run** | **97**     | **nothing** | runs the row  |

The third row is the point, and it was paid for: `ci-attest/rust` went red twice
on a perfectly healthy tree because a laptop's Docker daemon was off, which
red-flagged both PRs _and_ sent the 37-minute job to CI anyway. A status is a
claim about the **commit**; "your Docker daemon is off" is a claim about the
**laptop**. The governing rule:

> **A precondition you can repair, repair. One you cannot, report as 97 — never
> as a verdict on the commit.**

`th attest` repairs three preconditions itself before running anything local:

1. **Container runtime down** → starts it (`orbctl`, then `colima`) and polls up
   to 120s. Only ever starts a runtime the machine already has, never stops one.
   A machine with no `docker` at all is skipped, not blocked.
2. **Missing `node_modules`** (in a repo with a `package.json`) → `pnpm install
--frozen-lockfile`, which can never rewrite the lockfile behind you. A
   lockfile it cannot satisfy _is_ a broken precondition → 97.
3. **Stripped `PATH`** — launchd, cron and `ssh host cmd` never source the
   profile that puts Homebrew and cargo on `PATH`. The four well-known dirs are
   **appended** (so an explicitly-set `PATH` still wins) and the same prelude is
   prepended to every remote script.

Opt out with `SMOOAI_CI_NO_DOCKER_START=1` / `SMOOAI_CI_NO_INSTALL=1`, tune with
`SMOOAI_CI_DOCKER_WAIT=<seconds>`. The `SMOOTH_CI_*` spellings work too.

There is a fourth condition that can only be distrusted, never repaired: the
1-minute **load average is sampled before each check**, and a failure on a
machine above 2× its core count lands in the 97 bucket instead of on the PR — a
test with a sub-second timeout on an oversubscribed box is measuring the
scheduler. Sampling _before_ is load-bearing: on a machine dedicated to
attesting the check IS the load (cargo on 10 cores takes smoo-hub to 62), so
sampling afterwards would swallow every genuine failure. A **pass** under load
is still a pass.

A distrusted failure is not handed straight to CI any more (SMOODEV-3883).
`th attest` says why the machine is busy, then waits up to
`SMOOAI_CI_OVERLOAD_RETRY_WAIT` seconds (default 600; poll
`SMOOAI_CI_OVERLOAD_POLL`, default 15; 0 disables) for the load to fall below 2×
cores and runs the check **once more**. That re-run is a real verdict: green is
credited, red is posted. A check that waited out `--max-wait` for a ci-queue slot
gets the same diagnosis. The diagnosis is the repo's own
`scripts/ci/_pressure.sh` when it has one (smooai's prints load, disk against the
queue's hold, the top CPU/memory processes and any long-running local stack, then
a `→ remedy:` line), run with a 30s bound; otherwise a pointer to
`th ci-queue status`. Apply the remedy and re-run only the blocked rows before
reaching for a repo's full-CI escape hatch.

#### Ordering — why it pushes for you

Pushing starts the workflow, and every row reads the statuses **once**, ~20s
into the job. Push first and a five-minute local run loses that race every time.
So the order is **run the checks → push → credit**, and crediting is one API
call that lands seconds after the push. If you pushed by hand anyway, `th
attest` notices the in-flight run and prints the `gh run cancel … && gh run
rerun …` you'll need.

It refuses outright — posting nothing — when the SHA is already on the default
branch (a status there marks shared history no `pr-checks` run will ever
consult), and `--no-push` on an unpushed HEAD fails before running anything,
since a status can only attach to a commit the remote has.

#### Remote delegation

Route the expensive rows to a build box, concurrently with the cheap local ones.
Per-repo config in `<repo>/.smooth/attest.toml`:

```toml
[remote]
host = "smoo-hub"
checks = ["rust"]
worktree = "/Volumes/smoo-ext/ci-attest/smooai"
target_dir = "/Volumes/smoo-ext/ci-attest/target"
# optional
min_free_gib = 5
[remote.env]
CARGO_BUILD_JOBS = "4"
```

`SMOOTH_ATTEST_REMOTE=<host>` or `--remote <host>` overrides the host and forces
every named check remote; `--local` ignores the routing entirely.

The commit travels as `refs/attest/<sha>` — a namespace no workflow triggers on
— which the host fetches into its detached worktree. Output streams back live,
prefixed with the hostname. **The local process keeps both the GitHub
credentials and the decision**: the remote never posts a status, so a
misconfigured build box cannot credit anything. Everything that is about the
_host_ rather than the _commit_ maps to 97 — a failed `cd`/fetch/checkout, less
than `min_free_gib` free on the host's system volume, and ssh's own failures
(unreachable, auth refused, exit 255). A remote 97 stays 97. The ref is deleted
afterwards, best effort.

#### Reading `--status`

`th attest --status` lists every discovered check as `success` / `failure` /
`absent` for HEAD. Attestations attach to the **PR head commit (`headRefOid`)**,
not the squash-merge commit that lands on the default branch — checking a merged
SHA always shows every check absent.

This trades verification for speed on purpose. A status says "someone ran this
and it passed"; it does not prove what ran. That is the intended bargain for a
team that trusts its own machines, not a supply-chain control.

#### Local checks queue for a heavy slot

Every **local** check runs through `th ci-queue` (next section) in the `heavy` class, labelled `attest <check>`, so thirty agents attesting at
once run two at a time rather than thirty. The load-average sample above is
taken at **admission**, not when the queue wait began. A check that gets no
slot within `run.max_wait_secs` is reported as **could not run (97)** and posts
nothing, so CI runs that row. Remote checks do not queue here; the build box is
another machine.

### Rust build cache — `th cargo` (SMOODEV-4275)

`th cargo <any cargo command>` runs Cargo with a machine-wide cache of compiled
crates in front of the compiler, and builds into the checkout's own `target/`.
`th cargo cache stats | explain [crate] | gc [--max-size N]` inspects and prunes
the store. Settings: `buildcache.dir`, `buildcache.max_size`,
`buildcache.target`. Full guide: [[Rust-Build-Cache]].

### Machine-wide check queue — `th ci-queue` (SMOODEV-3355)

Runs a git-hook or CI check through a queue that every session on the machine
shares. The queue caps how many heavy checks run at once and holds new ones
while the machine is under pressure. It runs them at `nice` priority by default
(`--qos background` is opt-in; see the rule below).

On 2026-09-26, about 35 agent sessions on one 12-core Mac each ran pre-commit
checks at full priority, all at once. The checks were a turbo typecheck of
dependents at concurrency 10 plus a full cargo fmt and clippy. Load average
reached 1,022, swap filled, and Chrome froze.

```bash
th ci-queue run --class heavy --label typecheck --timeout 600 -- pnpm turbo typecheck
th ci-queue run --class light -- oxfmt --check .
th ci-queue run --lock cargo --label clippy -- pnpm rust:pre-commit   # holds the cargo target; runs at nice, not background
th ci-queue status             # running, waiting, pressure vs thresholds, recent history
th ci-queue status --json
```

| Exit      | Meaning                                                                                                  |
| --------- | -------------------------------------------------------------------------------------------------------- |
| _n_       | the job exited _n_                                                                                       |
| 128 + _n_ | the job died on signal _n_                                                                               |
| 124       | the job's `--timeout` fired; its whole process group was killed                                          |
| 76        | the stall watchdog killed the job (see **Stalled jobs**); not a test failure                             |
| 127       | the job could not be started                                                                             |
| **75**    | no slot freed within `--max-wait` (EX_TEMPFAIL). **Nothing ran.** Stderr says `NEVER RAN: … waited 120m` |
| 71        | the queue directory is unusable (EX_OSERR), for example a full disk. Nothing ran.                        |

**Stalled jobs.** A running job whose process _tree_ used under `run.stall_cpu_pct` (5) percent of one
**Exempt labels.** iOS, xcodebuild, gradle and docker jobs do their work outside the job's process tree (simulators, daemons), so the idle check would kill healthy runs; they keep only the runtime cap (`run.stall_exempt_labels`). A job is flagged idle (and releases its reservation) after half the window, and gets it back if it resumes.

core for `run.stall_minutes` (20; 0 = off) is killed and recorded as `stalled` (exit 76; the slot is free
again). The tree is the job's pid, every descendant found by walking parent pids (whatever process group or
session it moved to) and its process group, so a job whose real work runs in a detached child is never
mistaken for idle. Helpers a stalled job left re-parented to launchd and spinning (turbo daemon, esbuild
service) are not in the tree; they are found by the `SMOOTH_CI_QUEUE_TICKET` every job exports, and the busy
ones are killed with it. A job idle for a quarter of the window is a _suspect_: its helpers' CPU is taken out
of the gate's `cpu busy` reading and out of the adaptive scale, so one stalled job cannot hold the whole queue
(2026-10-19: three stalled jobs held every heavy and light job for hours). Idle CPU of an unrelated process
still holds the gate. A job flagged idle also gives back its memory/CPU reservation (its slot stays until it
is killed), so a hung job cannot block jobs that fit beside it. Runtime caps are a hard backstop and also kill
as `stalled` (exit 76): `run.max_runtime_by_label_secs` (default `"attest rust" = 7200`; longest matching label
prefix wins; 0 turns one off), then `max_runtime_heavy_secs` / `max_runtime_light_secs` (0 = off). An explicit
`--timeout` (exit 124) replaces them. `th ci-queue status` lists the **Top CPU** processes with their working directory and the
queue job each belongs to.

**Light jobs** are admitted on real free memory only: they do not count the heavy jobs' committed estimates,
the CPU budget or the adaptive scale.

**Cargo lock.** Compiling jobs take the machine-wide `cargo` lock (cargo's own target-dir lock).
`cargo nextest run --archive-file …` compiles nothing, so it queues for a heavy slot but takes no cargo
lock; `nextest archive` (the build) keeps it. Split a Rust check into archive then run-from-archive to
hold the lock only while compiling.

**Admission.**

- Each class has N machine-wide slots: `heavy` (the default class) gets 2 and
  `light` gets 6.
- Waiters in a class are served FIFO, by a ticket drawn under a mutex.
- The **head** of the heavy queue is also held while any pressure signal is over
  its threshold. The job's `--timeout` clock starts at admission, and
  `--max-wait` caps the wait separately.
- A queued job prints `waiting (Ns, reason: …)` to stderr when it starts
  waiting and every 30s after that. It prints `admitted after Ns` when it
  starts.

| Signal (heavy only) | Holds when                                                                                  | Default |
| ------------------- | ------------------------------------------------------------------------------------------- | ------- |
| memory available    | below this % of RAM (macOS free + inactive + speculative + purgeable; Linux `MemAvailable`) | 5%      |
| memory pressure     | macOS `kern.memorystatus_vm_pressure_level` above this (1 normal, 2 warn, 4 critical)       | 1       |
| swap used           | above this % **and** memory is tight                                                        | 90%     |
| cpu busy            | all cores together busier than this % (user + system + nice, ~10 s average)                 | 90%     |
| load (1 min)        | backstop: above this many per core **and** the CPUs at least 50% busy (or unreadable)       | 12.0    |
| free disk           | below this on the job's cwd, the cargo target dir, or `disk_paths`                          | 20 GB   |

Swap only counts alongside tight memory. On macOS, swapped pages stay in swap
long after the pressure that pushed them out has gone, so a quiet machine
routinely reads over 90%. An unreadable signal never holds a job.

**CPU busy is the CPU signal, not load average.** macOS load counts threads
blocked in the kernel as well as runnable ones. On 2026-09-30 the load read
~108 on 12 cores with only 4 runnable threads: most of it was `exec` waiting on
`syspolicyd` to check the code signatures of freshly built test binaries. The
old 4/core load gate, and the AIMD scale it drove to its 0.25 floor, held 20
heavy jobs for 15–24 minutes behind one on a mostly idle machine. CPU busy is
measured from the kernel's per-CPU tick counters. Each `th` measures its own
interval, and the queue smooths the readings into one ~10 s average in
`~/.smooth/ci-queue/cpu.json`. A `th` too new to have an interval of its own
uses that average while it is under 30 s old. Load stays as a far backstop for
the real starvation nights (load 180–270 behind a starved lock holder, 1,022 on
2026-09-26), which were CPU-bound too.

**The gate cannot deadlock:** it holds nothing when no other heavy job is
running. Waiting then could not relieve anything the queue controls, so a
machine that is busy with work outside the queue still makes progress one heavy
job at a time.

**No daemon, and no pid files.**

- Coordination is kernel `flock`s on files under `~/.smooth/ci-queue/`. As
  with `mail.db`, there is no server that can die. A job is running if and
  only if someone holds its slot's lock.
- The kernel drops a lock when its holder dies, `kill -9` included. So there
  is nothing stale to reap and no reaping race. A process-list or pid-file
  check is not a lock. The old disk-cleanup timer corrupted live cargo builds
  on exactly that race.
- Lock fds are close-on-exec and are held by the `th` process that forks the
  job. A daemon the job leaves behind (turbo, sccache) therefore can never pin
  a slot.

**Shared locks (`--lock NAME`).** A job can name a resource that is shared
across the machine and that it will hold, such as `--lock cargo`. That name
resolves to the cargo target dir: `CARGO_TARGET_DIR`, then
`~/.cargo/config.toml`'s `build.target-dir`, then `<cwd>/target`.

- Two jobs that name the same resource are never admitted together. The second
  would only sit on a slot behind the first one's lock.
- For cargo, the queue also probes cargo's own `<target>/<profile>/.cargo-lock`.
  A build started outside the queue therefore holds a `cargo` job too.
- A waiter that is blocked only on a lock does not hold up the waiters behind
  it that don't need that lock.
- A command that is `cargo` itself gets the lock automatically. `th attest`
  adds it to any check whose script mentions `cargo`.

**Rule: a job that takes a machine-shared lock never runs at background QoS.**
Darwin background QoS throttles CPU and I/O almost to zero under contention.
Linux's idle I/O class gets the disk only when nobody else wants it.

On 2026-09-26, at load ~270, a `cargo test` running under `taskpolicy -b` sat
at 0% CPU for 35+ minutes. It held the shared target's `.cargo-lock` the whole
time, so every other Rust build on the machine queued behind it: a priority
inversion. So a job that holds a lock is capped at `nice`, even with
`--qos background`.

**The default QoS is `nice`, and `background` is an explicit opt-in.** Under
contention, background QoS starves even lock-free work. The same night, a
pre-commit turbo typecheck, which holds no lock, ran 40+ minutes under
`taskpolicy -b` at load ~180 without finishing, and it happened twice. A job
that never finishes is worse than one that competes politely, so use
`--qos background` only for work you're content never to see finish.

**Capacity budget.** Slots are a hard ceiling. Within them, a job is admitted
only while the machine has room for its **estimate**, so several jobs can run
in parallel when they fit, and fewer when they don't.

- **Estimate:** the p90 of the label's measured peak memory and its mean cores
  (CPU time ÷ wall time), over its last `window` runs.
    - With no history, the class default applies: heavy 4 GB and 4 cores, light
      0.5 GB and 1 core.
    - Memory is the peak of the **sum** of RSS across the job's process group,
      sampled every `sample_ms`. `ru_maxrss` only sees the largest single
      process, which undercounts parallel `rustc`s. Both numbers are recorded.
    - CPU time comes from `getrusage`.
- **Memory:** the job fits while `estimate + Σ running (estimate − current use)`
  stays within `(available − mem_reserve_gb) × scale`. The memory side never
  goes above `mem_scale_max`, which is 1.0 by default.
- **CPU:** the job fits while `estimate + Σ running estimates ≤ cores ×
cpu_factor × scale`.
- **AIMD scale:** starts at 1.0. It grows by `aimd_step` after
  `aimd_clean_samples` calm pressure samples in a row, and halves on any gate
  signal, at most once every 10 s. It stays within [`aimd_min`, `aimd_max`], so
  estimates that turn out wrong correct themselves.
- **Never deadlock:** with nothing running, the head job is admitted whatever
  its estimate.
- **Bounded passing:** smaller jobs may pass an earlier waiter that doesn't
  fit, but only `max_passes` times, 3 by default. After that the big job holds
  a reservation. Nobody passes it, and it runs once the running set drains
  enough.

Finished jobs go to `~/.smooth/ci-queue/history.db`. It is SQLite in WAL mode,
rolling, and keeps `history_keep` rows. Each row records:

- label, class, cwd, repo, cmd hash;
- wait and run time, exit;
- peak group RSS, max single RSS, CPU time;
- the estimate it was admitted on;
- the pressure readings at admission.

A history that can't be read degrades estimates to the class defaults; it never
blocks a job. `th ci-queue status` has a Budget section, and each running job
shows its live memory against its estimate. The `--json` output is
`schema: 2`.

**Execution.**

- The job runs in its own process group at its QoS:
    - `background`: `taskpolicy -b` on macOS, or `ionice -c 3` + `nice -n 10` on
      Linux;
    - `nice`: `nice -n 10`;
    - `normal`: unchanged priority.
- INT, TERM and HUP sent to `th` are forwarded to that group.
- A nested `th ci-queue run` or `th attest` inside a queued job runs directly.
  It sees `SMOOTH_CI_QUEUE_SLOT` and does not queue again, because two outer
  jobs each waiting on an inner slot would deadlock the class.

**Config** lives in `~/.smooth/ci-queue.toml`. Every key is optional, and 0
turns a gate signal off. A file that does not parse is warned about and
ignored, so a typo cannot block every commit on the machine.

```toml
[slots]
heavy = 2
light = 6

[gate]
min_available_memory_pct = 5
max_memory_pressure_level = 1
max_swap_used_pct = 90
max_cpu_busy_pct = 90
max_load_per_core = 12.0 # backstop; counts only while the CPUs are ≥ 50% busy
min_free_disk_gb = 20
disk_paths = []

[run]
max_wait_secs = 1800
stall_minutes = 20   # kill a job whose process tree is idle this long (0 = off)
stall_cpu_pct = 5    # "idle" = under this percent of one core
stall_exempt_labels = ["xcodebuild", "gradle", "docker"]  # + iOS labels: work runs outside the tree, so only the runtime cap applies
watch_every_secs = 15
max_runtime_heavy_secs = 0 # hard cap per class (0 = none); --timeout wins
max_runtime_light_secs = 0
max_runtime_by_label_secs = { "attest rust" = 7200 } # label prefix -> cap; 0 = off
serialize_ios = true # one iOS job (`attest ios`, `xcodebuild`) at a time: the machine-wide `ios` lock
qos = "nice"         # or "background" (opt-in; can starve) / "normal"; a --lock job is capped at nice
kill_grace_secs = 10
history_keep = 500
poll_ms = 1000       # how often a waiter re-checks
note_every_secs = 30 # how often it prints its waiting line

[budget]
enabled = true
cpu_factor = 1.5
mem_reserve_gb = 6       # kept free for the UI, browsers and agent sessions
heavy_rss_gb = 4         # estimates for a label with no history yet
heavy_cores = 4
light_rss_gb = 0.5
light_cores = 1
ios_rss_gb = 6           # floor on an iOS job's estimate (its simulators run outside the measured process group)
ios_cores = 4
window = 20              # runs an estimate is drawn from
max_passes = 3           # passes before a big waiter gets a reservation
aimd_step = 0.1
aimd_clean_samples = 5
aimd_min = 0.25
aimd_max = 2.0
mem_scale_max = 1.0      # memory never overcommits past (available − reserve)
sample_ms = 2000         # process-group memory sample interval
```

**PATH shims: `th ci-queue shim install | uninstall | status`.** These queue
`cargo`, `cargo-nextest`, `xcodebuild`, `gradle`, `swift` and `xcrun` runs for every caller on the machine,
including agents that don't know the queue exists. `install` writes a small sh
shim per tool into `~/.local/bin`, or `--dir DIR`. Each shim runs
`th ci-queue run --class heavy [--lock cargo] -- <real tool> "$@"`. There are
four exceptions:

- **Inside a queued job** (`SMOOTH_CI_QUEUE_SLOT` is set), it runs the tool
  directly. This is the recursion guard: a cargo build script that calls cargo,
  or turbo calling tsgo, never queues behind its own parent's slot or lock.
  `th ci-queue run` has the same guard, so there are two layers, and each is
  tested separately.
- **`CI_QUEUE=off`** (also `0`, `false` or `no`) runs the tool directly.
- **No `th` that can run the queue:** the tool runs directly. Before queueing,
  a shim probes for a `th` that has `ci-queue` (`th ci-queue run --help`, about
  10 ms, heavy invocations only): first Homebrew's `th` when it's installed,
  then the `th` that ran `install` (for a Homebrew install, `<prefix>/bin/th`
  and then the keg itself), then whatever `th` is on PATH. If a `th` exists but none can run the queue, the shim prints
  one `th-ci-queue-shim: …` line to stderr and runs the tool unqueued, with the
  tool's own exit status. It never fails the build (th-35d0d0: on 2026-09-28 an
  older `th` took over `~/.local/bin/th`, and v1 shims, which ran
  `exec th ci-queue run` unconditionally, failed every heavy build for two
  hours).
- **Light commands** never queue. For cargo that means `--version`,
  `metadata`, `fmt`, `tree`, `clean`, `new` and similar. For xcodebuild it
  means `-version`, `-list`, `-showBuildSettings` and similar. For gradle it
  means `--version`, `--stop` and `--status`. For swift it means the REPL,
  `swift package …`, `swift format` and `swift sdk`; `build`, `test`, `run`
  and a bare script queue. `--help` never queues for any
  tool. The allowlist lives in `shim.rs` and is table-tested against the
  generated sh, so the two can't drift apart. `th ci-queue run -- cargo …`
  applies the same rule: a light cargo command takes no cargo lock.

A shim finds the real tool by walking PATH and skipping any file that carries
the shim marker (any version), so it can never resolve to itself. `install` is
idempotent, upgrades an older shim in place (`↑ cargo: … upgraded v1 → v2`),
and refuses to overwrite a file it didn't write. `--force` sets such a file
aside, and `uninstall` puts it back. `uninstall` removes exactly what was
recorded in `~/.smooth/ci-queue/shims.json`. `status` lists each shim, the real
tool it resolves to, whether callers actually get it first on PATH, and flags a
shim from an older version as outdated.

No shell rc file is edited. On the reference Mac, `~/.local/bin` is already
early on PATH, in both interactive and non-interactive shells. It comes ahead
of `~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/bin`, so the shims take
effect as soon as they are written.

**`cargo-nextest` has its own shim** because `cargo-nextest nextest run …`,
called directly, runs rustup's cargo by absolute path, so the cargo shim
never sees that build. It takes the `cargo` lock like cargo does.
`cargo nextest …` goes through the cargo shim, and the nested
`cargo-nextest` then runs directly inside that slot. `nextest list` is
heavy, because it compiles every test binary. `--version`, `help`,
`show-config` and `self` are light.

**`swift` and `xcrun` have their own shims** (th-cb3c66). On 2026-09-30, at
load 300–900, 32 `swift-frontend` processes were running outside the queue.
They came from agents' `swift test` / `swift build` on SwiftPM packages, not
from `xcodebuild`, and `xcrun xcodebuild …` runs Xcode's binary by absolute
path, past the xcodebuild shim. The `xcrun` shim queues only the heavy tools it
runs (`xcodebuild`, `swift`), and judges them by that tool's own light list:
`xcrun xcodebuild -list` and `xcrun swift package resolve` don't queue, and
nothing else xcrun runs (`simctl`, `xcresulttool`, `--show-sdk-path`, `-f`)
ever does. It skips xcrun's own `--sdk` / `--toolchain` values to find the
tool. Run `th ci-queue shim install` after upgrading to add them.

**Not covered:** an absolute path to a tool
(`/Applications/Xcode.app/…/xcodebuild`) and builds started from the Xcode or
Android Studio GUI, whose PATH has no `~/.local/bin`. Spell the tool by name,
or wrap it: `th ci-queue run --class heavy --label ios -- /abs/path/xcodebuild …`.

**`./gradlew` is the repo's job.** A repo's Gradle wrapper is a script in the
repo, not on PATH, so the `gradle` shim never sees it. smooai puts a queue
block at the top of each of its `gradlew`s, which runs the wrapper through
`th ci-queue run --class heavy` and fails open the same way a shim does
(`scripts/mobile/gradlew-queue.sh`, SMOODEV-3530). A repo without that block
should run `th ci-queue run --class heavy -- ./gradlew …`. The Gradle daemon
outlives the queued command, but it sits idle once its client exits, so the
CPU it burns is inside the slot.

**Homebrew's `th` is the main one when it's installed.** A `th` that resolves
into `Cellar/th/` comes first in every shim's list of candidates. `th doctor`,
`shim install` and `shim status` warn when `command -v th` is something else
(a Big Smooth link, a stale copy) and say what is shadowing it. Big Smooth
removes its own `th` link in that case (see the desktop README).

**turbo and tsgo are not shimmed by default.** pnpm runs them from
`node_modules/.bin`, which it puts ahead of everything on PATH, so a shim in
`~/.local/bin` never sees them. They go through the queue via the monorepo
pre-commit instead. `--tools turbo,tsgo` exists for callers that invoke them
from PATH directly.

**Unix only.** The queue relies on `flock(2)` semantics: the locks are
advisory, and a held file can still be read. It also relies on process
groups. Windows' `LockFileEx` is mandatory, so another process cannot even
read a held file. On Windows, `run` therefore executes the job directly,
unqueued, and says so on stderr. `status` also says so.

`SMOOTH_CI_QUEUE_DIR` and `SMOOTH_CI_QUEUE_CONFIG` relocate the queue and its
config, which is useful for tests. A pre-SQLite `history.jsonl` is imported
into `history.db` once, then renamed to `history.jsonl.imported`.

#### Watching it — `th ci-queue web`, the Queue tab, and `th ci-queue top` (SMOODEV-3371)

```bash
th ci-queue web --open          # Big Smooth's Queue tab if it's up, else the page served by this th
th ci-queue web --serve --open  # always serve from this th, even when Big Smooth is running
th ci-queue web --demo --open   # replay the 2026-09-26 night (35 agents, load ~1,000)
th ci-queue web --port 4380 --host 0.0.0.0   # opt-in: share it on the network (prints a warning)
th ci-queue top                 # the same picture in the terminal; q ↑↓ enter p
```

![th ci-queue web replaying the night the queue was built for: the gate holds, then opens](assets/ci-queue/ci-queue-web-demo.gif)

**The page** (`th ci-queue web`) shows the machine:

- **The line, the gate and the lanes.** Waiters are listed in FIFO order,
  each labelled with what the queue says holds it. The label is the first
  segment of `waiting_on`, and it is coloured by kind: a neighbour's lock is
  gold, the budget is orange, the pressure gate is coral, and plain queueing
  is muted.
- **The gate** sits between the line and the lanes. It is a solid rail while
  jobs are being admitted, and turns into a dashed bar that glows coral while
  the pressure gate holds heavy jobs.
- **Particles** (three.js) stream from the line into the running lanes. While
  the gate is held they pile up at it instead, and a lane whose job holds a
  shared lock runs gold. Held locks also glow gold in their lane and in the
  Locks panel.
- **Running jobs** show their elapsed time against that label's usual (p50)
  run on this machine.
- **The page colour** follows the machine's heat on the Aurora spectrum (teal
  → gold → coral). It is tied to the gate's own `holds`: it is never hotter
  than gold while nothing is held, and never cooler than orange while
  something is.

Below the machine, the page has these panels:

- **Pressure gauges.** Every threshold is drawn at the same x, so together
  they form one gate line. Each gauge has a ten-minute sparkline.
- **Admission budget** (schema 2). Each running job gets an estimated slice,
  outlined, with its actual use as the fill. A line marks the effective
  budget, and a chart shows the AIMD scale's sawtooth over time.
- **Locks**, with who is waiting on each one.
- **Cost profiles**: a scatter of typical run time against peak memory, with
  dot size showing the cores used.
- **Recent jobs.**

The budget and cost panels only appear when the snapshot carries their
fields. Unknown fields are ignored, and any schema of 1 or higher renders.

**One command, whether or not Big Smooth is running.** If
`~/.smooth/daemon.addr` names a daemon whose `/api/ci-queue/status` returns a
queue snapshot, `th ci-queue web` prints and opens that daemon's `/#queue`
tab and exits. Otherwise, or with `--serve`, or with a non-loopback `--host`,
it serves the page itself. That covers a daemon that isn't running, one too
old to have the tab, and one whose `th` has no queue.

**`--host` is opt-in exposure.** The page shows every queued job's command
label and worktree path, plus the machine's load. Binding anything other than
loopback prints a warning and always serves from this `th`.

**How it's served.** The server binds loopback on 4380, and falls back to any
free port if 4380 is taken. It serves `queue.html` from the embedded
smooth-web bundle, which is a second Vite entry next to Big Smooth's
`index.html`. Its routes:

- `GET /api/events`: a Server-Sent Events stream of `snapshot` events, one a
  second. The first event carries the whole ten-minute sample window, and
  later events carry only new samples.
- `GET /api/status`, or the daemon's own `GET /api/ci-queue/status` with
  `?since_ms=`: the same payload once.

One sampler serves every viewer. It reads the queue only while someone is
connected: an idle server used 0.00 s of CPU in 30 s. Ctrl-C stops it.

**It stays cheap on the machine it watches.** The particle layer:

- caps particles at 360 and draws at most 30 frames a second;
- stops when the tab is hidden or the view is scrolled away;
- uses three.js only on a real GPU (`failIfMajorPerformanceCaveat`), falling
  back to a Canvas 2D painter otherwise (140 particles at 20 fps);
- is off entirely under `prefers-reduced-motion`.

Every looping CSS animation touches only opacity or transform, and bars move
with `scaleX`, never `width`.

Measured in headless Chromium, where compositing runs in software, so the
GPU-process column is an upper bound. Figures are % of one core, and the page
column is the page's renderer process:

| Case                                          | Page | GPU process | Browser total |
| --------------------------------------------- | ---- | ----------- | ------------- |
| Live queue, three.js on                       | 5.5% | 9.3%        | 14.8%         |
| Storm replay, three.js on                     | 9.5% | 13.6%       | 23.2%         |
| Storm replay, reduced motion                  | 3.9% | 9.5%        | 13.6%         |
| Live queue, reduced motion                    | 2.1% | 5.6%        | 7.8%          |
| Storm replay, full motion, before the tuning  | —    | —           | 58.6%         |
| The `th` server with one viewer (debug build) |      |             | ~0.9%         |
| The `th` server with no viewer                |      |             | 0             |

`?demo` runs the night replay in the browser; `?demo=<seconds>` opens at a
given point (`?demo=250` catches the gate opening). The replay is seeded, so
it plays the same night every time. It uses the real snapshot shape, and
mocks the schema-2 budget, estimate and rusage fields so those panels can be
shown before the queue ships them.

**Big Smooth's Queue tab** (sidebar → Queue, or `/#queue`) is the same
component, fed by polling smooth-daemon's `GET /api/ci-queue/status`. That
route runs `th ci-queue status --json --history 200` at most once a second,
and only when a client asks. Both hosts share the relay types in
`smooth_web::queue`. The snapshot passes through as opaque JSON, so newer
schema fields reach the page without the relay being rebuilt. The menu bar
has a **Check Queue** item that opens the tab.

**The TUI** (`th ci-queue top`) draws the same picture over ssh:

- colours fall back from truecolor to 256 colours to none (`NO_COLOR`);
- sections drop away as the window shrinks (recent jobs, then locks, then
  sparklines, then the gauges become one line);
- `--demo` (hidden) runs a seeded busy machine.

![th ci-queue top on a machine at load 276, holding heavy jobs](assets/ci-queue/tui-live.jpg)

### Audit

Local tool/egress audit streams under `~/.smooth/audit/`. Both `<actor>.log`
and `<actor>.jsonl` count — the one live writer today is goalie's egress proxy
(`egress-proxy.jsonl`), the daemon's egress boundary.

```bash
th audit tail                                      # newest stream (usually egress-proxy)
th audit tail egress-proxy -l 200                  # a named stream, last 200 lines
th audit list                                      # streams with sizes
th audit path                                      # ~/.smooth/audit/
```

> Pearl th-f50195: `tail`/`list` used to match only `.log`, and `tail` defaulted
> to the actor `leader`, which stopped existing when the microVM cast was
> removed. Between them, the only real audit stream on the machine was
> unreachable through `th audit`.

This is **not** the platform audit trail (who did what in your Smoo org) — that
lives at `th mcp serve`'s `observability_audit_search` tool and the
`/organizations/{org}/audit/query` API.

### Doctor / cache / service

```bash
th doctor                                          # system health + macOS access grants + auto-fix
th doctor --onboard                                # guided first run: walk every not-ready setup step
th doctor --fix-fda                                # macOS: guide the Full Disk Access grant
th doctor --setup-calendar                         # macOS: install `ical` + drive the Calendar grant
th doctor --setup-imessage                         # macOS: set up the `imessage` tool (th-1665ed)
th doctor --setup-reminders                        # macOS: drive the Reminders grant (th-94cc4a)
th cache list / prune / clear
th service install / start / stop / status         # run smooth as a background daemon
```

#### What `th doctor` raises (pearl th-ba764e)

Besides the health checks (daemon, pearl store, providers, `~/.smooth`, pearls, backup,
workspace volume, git hooks) a bare `th doctor` now reports two more things:

- **Smoo AI sign-in** — whether a user or M2M session exists for the active auth
  profile (`smoo auth login` if not). Not a health failure: a local-only Big Smooth
  works without it, so it's raised as a _setup step_, not an issue.
- **A `macOS access` section** — the grants Big Smooth's personal-data tools
  need, which used to be visible only behind the `--setup-*` flags. Before this,
  a bare `th doctor` could say "all checks passed" on a Mac where the calendar,
  reminders and messages tools were all dead.

    ```
      macOS access
        grants belong to Big Smooth.app; `th`'s own probe is a proxy, not proof
        ✓ Big Smooth.app: /Users/you/Applications/Big Smooth.app
        ✓ ical CLI: /opt/homebrew/bin/ical
        ○ Calendar: not-determined — nobody has asked yet
          → th doctor --setup-calendar (or Big Smooth's Set Up menu)
        ○ Reminders: not-determined — nobody has asked yet
          → th doctor --setup-reminders (or Big Smooth's Set Up menu)
        ✓ Messages: chat.db readable (Full Disk Access granted)
    ```

    **The load-bearing nuance: the process that needs these grants is the daemon
    (`Big Smooth.app`), not `th`.** TCC grants are per-binary, so what `th` reads
    about _itself_ (the EventKit statuses, `chat.db` readability) is a proxy — it
    never proves the app bundle is granted, which is why every line says "for
    `th`" and the fix always names the app. The one real check is Messages:
    `~/Library/Messages/chat.db` is Full-Disk-Access-gated, so a successful read
    means FDA is genuinely in place for the probing binary.

The run ends with a setup-step summary — `N setup step(s) not ready: …` plus
`Walk them all: th doctor --onboard` — kept separate from the `N issue(s) found`
health count.

#### `th doctor --onboard`

The guided first-run flow, and the CLI backbone Big Smooth.app's **Set Up** menu
and the daemon's first-run onboarding shell out to (so the sequence lives in one
place). It runs the full health check, then walks every step that came back not
ready, in dependency order:

1. **LLM provider credentials** → points at `th model login <provider>`
2. **Smoo AI sign-in** → points at `smoo auth login`
3. **Full Disk Access** → runs `--fix-fda`
4. **Calendar** → runs `--setup-calendar`
5. **Reminders** → runs `--setup-reminders`
6. **Messages** → runs `--setup-imessage`

Ready steps are skipped, so re-running it is cheap and idempotent. A step that
fails is reported with its manual command and the walk continues — one broken
step never strands the rest. The two credential steps are interactive flows of
their own, so onboarding points at them rather than hijacking the terminal.

Run it on the Mac's console: like every `--setup-*` flag, the macOS prompts never
appear over SSH. Verify afterwards with a plain `th doctor`.

#### `th doctor --setup-calendar` (macOS)

Makes Big Smooth's `calendar` tool work out of the box (pearl th-94cc4a). Two
things have to be true; this command does the first and drives the second:

1. **The `ical` CLI exists.** Side-loaded from the
   [BRO3886/ical](https://github.com/BRO3886/ical) release to `~/.smooth/bin/ical`
   — no Homebrew tap needed (`curl` + `tar` only). The daemon's tool resolves
   `SMOOTH_ICAL_BIN` → `~/.smooth/bin/ical` → `/opt/homebrew/bin/ical` → `PATH`.
2. **macOS has granted Big Smooth.app Calendar access.** A TCC grant belongs to
   the **app bundle** that asks, so `th` cannot request it — it launches (or
   tells you to restart) `Big Smooth.app`, which calls
   `EKEventStore.requestFullAccessToEvents` at startup and makes the OS prompt
   appear. **Click Allow.** The prompt only shows in a GUI login session on the
   Mac itself — never over SSH — and macOS asks exactly once; after a denial it
   must be re-enabled in System Settings → Privacy & Security → Calendars.

Until both hold, the `calendar` tool still registers and answers every call with
"run `th doctor --setup-calendar`" instead of failing opaquely, so Big Smooth can
tell you what to do rather than claim it has no calendar.

Install Big Smooth.app first if it's missing: `scripts/macos/install-local.sh`.

Once set up, Big Smooth can both read and **adjust** the calendar: `today`,
`upcoming`, `list`, `search`, `show`, `calendars`, `free`, `inbox`, plus `add`
and `update`. Cancelling lives on a **second tool**, `calendar_delete`, which
**asks you to confirm** before it runs — the one calendar mutation that can't be
undone on the next turn gets a prompt (approve/deny in the web UI); everything
else stays unprompted. `update`/`calendar_delete` require an event id (get one
from a read) — without it `ical` would open an interactive picker the daemon
can't answer. Same reason `-i` is refused and `delete` is always run with
`--force`: the decision point is the confirmation prompt, not a TTY.

#### `th doctor --setup-reminders` (macOS)

Makes Big Smooth's `reminders` tool work — the second slice of pearl th-94cc4a.
Nothing to install: reminders are read and written through **EventKit
in-process** (there is no reminders equivalent of the `ical` CLI). The only
prerequisite is the grant, and Reminders is a **separate** TCC grant from
Calendar — `--setup-calendar` does nothing for it. Same mechanics as the calendar
grant: `th` can't ask (a TCC grant belongs to the app bundle), so this launches
or tells you to restart `Big Smooth.app`, which calls
`EKEventStore.requestFullAccessToReminders` at startup. **Click Allow.** GUI
login session only, asked exactly once; after a denial, re-enable it in System
Settings → Privacy & Security → Reminders.

Until then the `reminders` tool still registers and answers every call with "run
`th doctor --setup-reminders`" — better than reporting an empty todo list.

Once granted, Big Smooth can read and adjust the user's real Reminders:

| Verb       | Arguments                                                       | Does            |
| ---------- | --------------------------------------------------------------- | --------------- |
| `list`     | `status` (`open` default / `all`), `list` (filter by list name) | reads reminders |
| `add`      | `title` (required), `due`, `list`                               | creates one     |
| `complete` | `id` (from a `list`)                                            | marks it done   |

Due dates are **absolute** — `YYYY-MM-DD` or `YYYY-MM-DD HH:MM`. Natural language
("tomorrow 2pm") is deliberately refused: the model resolves relative dates with
the `get_current_datetime` tool first, rather than a half-working parser booking
things on the wrong day. There is **no delete verb** — the reversible answer to a
reminder the agent shouldn't have made is completing it.

`--setup-imessage` reports whether `~/Library/Messages/chat.db` is readable (Full
Disk Access) and fires a harmless Apple Event at Messages.app so the one-time
**Automation** prompt appears now rather than mid-turn. Neither grant can be set
programmatically (the TCC database is SIP-protected), so both are detect-and-guide
— and both only prompt in a **GUI login session on the Mac itself**, never over
SSH.

Once granted, Big Smooth's `imessage` tool can read, search and **send** the
user's real Messages: `recent`, `thread`, `search`, `conversations`, `send`.
Reading exposes the whole message history to the model — a deliberate opt-in.
Revoke by removing Big Smooth from Full Disk Access. See
[Security-Model](../Architecture/Security-Model.md) for why it runs outside the
kernel sandbox and what bounds the exposure.

### LLM cast

```bash
th cast models                                     # list groups from the configured provider via GET /v1/models
                                                   # (also folds in any configured local provider's live models)
```

`th cast models` also surfaces **extension-registered providers** (SEP Phase 7):
any globally installed extension (`~/.smooth/extensions/`) that registers an LLM
provider is loaded headlessly and its declared models are listed under an
`extension <ext>.<provider>` section (and, in `--json`, as `<provider>/<model>`
ids). Project extensions are never spawned by this command. Extensions register
providers via the SEP `registerProvider` surface; the host proxies completions to
them over `provider/complete` with streamed `provider/delta` chunks.

### Skills — reusable recipes (Claude-Code parity)

A **skill** is a `SKILL.md` (YAML frontmatter + markdown body) that encodes the
right way to do a task, so the agent follows a proven recipe instead of
re-deriving the workflow every time. Discovery reuses `~/.claude/skills/`
verbatim, so an existing Claude Code skill library works with Smooth unchanged.

```bash
th skills list                                     # every discovered skill (name, source, scope, hosts)
th skills show <name>                              # frontmatter + body, incl. any shadowed sources
```

Discovery order (first match wins on name collision):

1. `<workspace>/.smooth/skills/<name>/SKILL.md` — project (highest precedence)
2. `~/.smooth/skills/<name>/SKILL.md` — user-level Smooth
3. `~/.claude/skills/<name>/SKILL.md` — Claude Code (reused as-is)
4. `~/.opencode/skills/<name>/…` — opencode
5. built-ins shipped in the binary (currently `create-skill`)

**How a skill reaches the model.** At dispatch, the operative discovers every
skill and injects a compact catalog (names + descriptions + triggers, bodies
excluded, budget-capped) into its system prompt. When the model decides a skill
fits, it calls the `skill_use("<name>")` tool, which returns the skill's body
(prefixed with a constraints header derived from `scope` / `allowed_tools` /
`allowed_hosts`) into the conversation as instructions to follow. No separate
execution surface — a skill is a prompt that drives the ordinary bash/file/edit
tools.

**Authoring.** Don't hand-write frontmatter — say "make a skill that …" and the
built-in `create-skill` meta-skill drafts the `SKILL.md`, asks where to save it
(project vs. user), and offers a test run.

Frontmatter fields: `name`, `description` (both required), `triggers` (phrases
that hint when to reach for it), `scope` (`sandbox` default / `host`),
`allowed_hosts`, `allowed_tools`. `allowed_tools` / `allowed_hosts` are
currently surfaced to the model as advisory constraints; hard enforcement lands
with the auto-mode permission model (pearl th-515a13).

### Bring-your-own local models (Ollama, LM Studio, …)

`th providers` adds an OpenAI-compatible inference server to
`~/.smooth/providers.json` and points routing slots at it. Any local
server that speaks `GET /v1/models` + `POST /v1/chat/completions` works
(Ollama, LM Studio, llama.cpp, vLLM, …).

**Ollama in three lines:**

```bash
ollama serve &                                     # starts the API on :11434
ollama pull llama3.3                               # or any model you like
th providers detect --yes                          # finds :11434, adds it, picks a default model
```

`th providers detect` (no `--yes`) just probes the common local ports
(Ollama `11434`, LM Studio `1234`) and reports what answered. Add a
server by hand — or a custom port — with:

```bash
th providers add ollama   --url http://localhost:11434/v1 --model llama3.3
th providers add lmstudio --url http://localhost:1234/v1  --model my-model  --max-tokens 8192
th providers list                                  # [local] tag + per-provider max_tokens
th providers remove lmstudio
```

- `--max-tokens` caps the output-token request for that provider. Small
  local context windows are blown by the default 32768 — set it to fit
  the model. It's plumbed through Big Smooth into the operative on
  dispatch (no cap = the 32768 default).
- Writes are field-preserving: re-running `add` with the same id merges
  (only the flags you pass change), and unknown keys / sibling
  providers' `max_tokens` survive. Adding the first provider to an empty
  file wires every routing slot to it.
- Local models show up live in `th cast models` and in the `th code`
  `/model` picker (press Tab for "show all"). Both tolerate the server
  being down — they just skip it.
- `th providers` is the raw/local surface; `th model login <preset>`
  stays the keyed path for the cloud presets (Anthropic, OpenRouter,
  Smoo AI gateway, …).

### Routing slots & the model catalog

`~/.smooth/providers.json` routes seven slots (`coding`, `reasoning`,
`reviewing`, `judge`, `summarize`, `fast`, `default`) to concrete
`model_name`s. The old gateway `smooth-*` slot aliases (`smooth-coding`,
`smooth-fast-gemini`, …) were **removed at the gateway** (SMOODEV-1793) —
any request for one now 400s. Old config files are migrated in place on
load: every `smooth-*` alias (and the since-removed `groq-llama-*`
concretes) is rewritten to its concrete default and saved back, so
existing installs keep working with no manual edit. The canonical
mapping lives in `smooth_policy::smooth_alias`.

The `th code` `/model` picker sources its catalog — use-cases, tier,
$/M cost, benchmarks — from the gateway's live `GET /v1/model/info`
when a gateway provider is configured, so removed models drop out and
new ones appear without a Smooth release. It falls back to a baked
offline catalog when no gateway is reachable, and folds in local
providers' live models either way (Tab for "show all").

---

## 6. Extending `th` — add it when it's missing

`th` is a **single Rust binary in `crates/smooth-cli/`**. Adding a subcommand is cheap — usually <100 LOC including the integration test. The hard part is deciding where it goes. Use this decision tree:

```
Need to call api.smoo.ai?
├── It's a per-org resource (agents, knowledge, jobs, members, config, …)
│   └── Add under `smoo api <resource> <verb>`  (crates/smooth-cli/src/api/<resource>.rs)
├── It's cross-org / requires dashboard-user grants
│   └── Add under `smoo admin <verb>`  (crates/smooth-cli/src/admin/, blocked on th-feebd2)
│       — file a sub-pearl that depends on th-feebd2 so it lands once the surface exists
└── It's purely local (no api.smoo.ai roundtrip)
    └── Goes at the top level under its own namespace
        (th pearls, th worktree, th cache, th doctor, …)
```

### What belongs in `smoo api` vs `smoo admin`

| Lives in `smoo api`                                                         | Lives in `smoo admin`                                                                       |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Acts on resources owned by **your active org**                              | Acts **across orgs** or **on the platform itself**                                          |
| Authenticated as an M2M client or a regular dashboard user                  | Authenticated as an **admin-grant dashboard user**                                          |
| Backed by `/organizations/{org_id}/…` endpoints                             | Backed by `/admin/…` endpoints (don't exist yet — paired pearl)                             |
| `agents`, `knowledge`, `members`, `config`, `jobs`, `keys`, `observability` | `onboard-customer`, `mint-key`, `org list/show`, `set-secret`, `feature-flag set` (planned) |
| **Adding one**: just a new file under `src/api/` + clap subcommand          | **Adding one**: requires API-side `/admin/...` endpoint + CLI subcommand together           |

### What does NOT belong in `th`

- One-off scripts that run once and get deleted → `scripts/` in the relevant repo
- Anything that requires interactive editing of files Claude can't drive headless (`$EDITOR` flows) — same reason `th pearls edit` is discouraged
- TUI-only workflows that have no scriptable form (push the headless surface first, then wrap a TUI around it)
- Wrappers that just `exec("curl ...")` with no value-add (auth refresh, error parsing, pagination, JSON typing) — those go in `~/.smooth/plugins/` as file-based plugin manifests, not in the binary

### How to actually add a subcommand

1. **Search first**: `rg "smoo api <something>" crates/` — somebody may have started it
2. **File the pearl**: `th pearls create --title="smoo api X: add Y" --type=feature --priority=2 --description="…"`
3. **Worktree**: `th worktree create th-<id>-th-api-x-add-y`
4. **Add the clap node**: `crates/smooth-cli/src/api/<resource>.rs` (clone the nearest sibling — they all follow the same shape)
5. **Wire it in**: register the new module under `src/api/mod.rs` and the parent `Commands` enum
6. **Test exhaustively**: `#[cfg(test)] mod tests` colocated, covering happy path + at least one error path. Smooth CLAUDE.md §8 is non-negotiable: "No code lands without passing tests."
7. **Update the help text and this doc** — if it's worth shipping it's worth documenting
8. **Run the full gate**: `cargo fmt && cargo clippy && cargo test && pnpm install:th`
9. **Land** per CLAUDE.md §10 ("Landing the Plane")

---

## 7. The `th-curl-hint` hook — why your curl just got flagged

Both repos ship a `PreToolUse` Bash hook (`.claude/hooks/th-curl-hint.sh`) that pattern-matches the command about to run and blocks it with a hint when it sees:

| Pattern                                    | Hint                                                                            |
| ------------------------------------------ | ------------------------------------------------------------------------------- |
| `curl … api.smoo.ai`                       | Use `smoo api …` instead                                                        |
| `curl … auth.smoo.ai/token`                | Use `smoo auth login --m2m` instead                                             |
| `curl … atlassian.net/rest/api`            | Use `th jira sync` (or file a pearl for the missing verb)                       |
| `gh secret set … --body -` with stdin echo | Use `scripts/secret-helpers/gh-secret-set` to avoid trailing-newline corruption |
| `pnpm sst secret list` (raw)               | Use `scripts/secret-helpers/sst-secret-list` to avoid plaintext leakage         |

The hook **does not block** legitimate uses (file a pearl, hit override, or use `--body` directly per the helper README) — it nudges. Override by re-running and confirming when prompted. The full hint policy is in `.claude/hooks/th-curl-hint.sh`.

If you find yourself overriding the hint constantly for a particular pattern, that's the loudest possible signal that we have a missing `th` subcommand. **File the pearl.**

---

## 8. Continuous improvement loop

The `th` binary is built from this repo. Every gap is a `th-*` pearl waiting to happen:

- Daily friction → `th pearls create --type=task --priority=3`
- New API surface lands in `apps/web` → mirror it under `smoo api <resource>` in the same week (and ship a changeset)
- New admin operation → `smoo admin <verb>` (after `th-feebd2` lands; until then, file a blocked pearl)
- New shell-helper pattern that survives more than two uses → promote to a `th` subcommand or `~/.smooth/plugins/`

`th gain` (RTK proxy, separate binary) tracks token savings on automated operations — surface the heaviest non-`th` curl/jq pipelines there as candidates for promotion.

---

## 9. Cheat sheet

```bash
# Identity
smoo auth whoami                                                       # who am I, which org, when does my JWT expire
smoo api orgs list                                                    # what orgs can I see
smoo api orgs switch <id>                                             # change active org

# Routine querying (replace your curls)
smoo api agents list
smoo api knowledge list
smoo api jobs list
smoo api config values --environment=production
smoo api members list
smoo api keys list                                                    # (403 today on M2M tokens — uses dashboard auth)

# White-label a partner org
smoo branding from-url https://partner.example                        # dry run
smoo branding set --logo ./logo.png --primary '#7c3aed'
smoo branding enable                                                  # refuses on bad contrast

# Pearls
th pearls ready
th pearls create --title="..." --type=task --priority=2
th pearls update <id> --status=in_progress
th pearls close <id1> <id2>

# Worktrees
th worktree create SMOODEV-XX-desc
th worktree list
th worktree merge SMOODEV-XX-desc

# CI attestation (run INSTEAD of git push)
th attest --all                                                     # run every check, push, credit the passes
th attest lint typecheck                                            # just these two
th attest --status                                                  # what's credited for HEAD

# Jira (avoid curling rest/api/3 directly)
th jira sync
th jira status

# Sandbox + operators
th up / th down / th status
th run <pearl-id>

# Health
th doctor
th audit tail
th cache list
```

---

## Related

- [Pearls Workflow](../../README.md) — pearl tracking philosophy
- [Security Architecture](../white-paper-security-architecture.md) — the in-VM services `th` orchestrates
- [Extending Smooth](../extending.md) — MCP servers + file-based plugins
- pearl `th-feebd2` — the `smoo admin` surface
- pearl `th-abc4e2` — dashboard-user OAuth login
