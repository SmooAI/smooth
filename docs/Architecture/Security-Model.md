# Security Model

#architecture #security

> [!warn] No isolation by default
> Big Smooth runs as a host process with your user account's access. There is no VM, and the kernel sandbox is opt-in and macOS only. The user-facing summary, including what is **not** covered, is [SECURITY.md](https://github.com/SmooAI/smooth/blob/main/SECURITY.md).

## What enforces things today

Every Big Smooth tool call passes the same hook chain, sidekicks' calls included (`hooks/sidekick.rs`):

1. **`PermissionHook`** (from the `smooth-operator` engine), installed first. It runs in `AutoMode::Bypass` by default: everything is allowed except the engine's circuit-breakers and the daemon's embedded `DenyPolicy` (`DENY_POLICY_TOML` in `operator.rs`), which no mode or grant can waive. `th settings set auto_mode ask|accept-edits|deny` is stricter; an `ask` parks the turn until the user answers.
2. **`NarcHook`** (`hooks/narc.rs`). Before a call: blocks dangerous shell commands and secret exfiltration, and escalates ambiguous prompt-injection hits to an LLM judge that fails closed. After a call: redacts detected secrets from the result before the model sees it.
3. **Kernel sandbox** for shell subprocesses (`smooth-tools/src/sandbox.rs`). Off by default, enforced on macOS only.

These checks cover Big Smooth. Claude Code, Codex, OpenCode and Cursor sessions, including those SmoothFlow starts, use their own permission systems.

## Network exposure

The daemon binds `127.0.0.1`. If the user turns on `tailscale.serve` (off by default) and Tailscale is up, it also runs `tailscale serve`, which publishes the web UI to the tailnet over HTTPS. The served page carries the operator token (`web_router_with_token`), so **reaching the page is enough to drive the agent**; the tailnet's own access rules are the only gate.

`tailscale.phones` (off by default) is the narrow version: it shares only `/api/flow/phone`, which needs no token because it refuses everything but sealed frames from a paired phone, or the pairing itself while its QR is on screen.

## The Mac's screen on the phone (ADR-022)

SmoothFlow Guard shows the screen to an iPhone that its owner allowed at the Mac, after comparing six digits, and that proves a face for every connection. The daemon and anything that reaches it see only sealed bytes. Full design: [ADR-022](../Decisions/ADR-022-mac-screen-on-the-phone.md).

## Credential vault (ADR-015)

`th vault` stores logins, authenticator seeds, cards and addresses so an agent can use them without reading them. Full design: [ADR-015](../Decisions/ADR-015-smooth-vault.md), and [ADR-020](../Decisions/ADR-020-vault-in-smoothflow-guard.md) for how agents use it: SmoothFlow Guard holds the key behind Touch ID and seals each login for the browser extension, so neither the daemon nor `th` ever has it. A connected iPhone can say yes with Face ID ([ADR-021](../Decisions/ADR-021-vault-yes-from-the-phone.md)); the daemon carries that and can neither read nor make it. Guide: [Vault](../Engineering/Vault.md).

- **Guarantee:** no command, tool or API returns a stored secret. The model-visible view of an item is its title, sites, username and a card's last four digits.
- **Entry:** a secret is typed at a masked prompt or piped on stdin. No flag accepts one, so none reaches argv or shell history.
- **At rest:** one XChaCha20-Poly1305 file per item; the key is random and wrapped by an Argon2id key from the passphrase. A file moved onto another item, or in from another vault, fails authentication.
- **Anti-phishing:** a login fills only on an exact origin it lists. No suffix or wildcard matching.
- **Sandbox:** the opt-in kernel sandbox denies reads and writes under `~/.smooth/vault`. A vault relocated with `vault.path` relies on its encryption alone.
- **Not covered:** a hostile process already running as the user.

Agents reach it only through `vault_list` (names for one site) and `browse_vault_fill`. Cards, addresses and purchases come later (SMOODEV-4276).

## What was removed (July 2026, `th-f4a801`)

- Per-task **microsandbox microVM** — hardware isolation around the agent.
- **Wonk** — the deterministic policy authority (`allow`/`deny` over network, filesystem, tools, pearls, MCP, CLI).
- **Goalie** — the forward proxy that forced all egress through Wonk, enforced by iptables (only Goalie's UID could egress) and a FUSE mount on the workspace.
- The credential-broker plumbing (`smooth-host-stub`, `smooth-credential-helper`, `smooth-bootstrap-bill`) that brokered host creds into the VM.

Git history at the teardown PR's parent commit (`5ccdd51`) is the archive for all of it.

## Original plan: auto-mode permission engine (`th-515a13`)

Kept for background; what shipped is described above. The replacement for Wonk's interactive posture: a Claude-Code-style **three-way verdict** (`allow` / `deny` / `ask`) on `smooth-policy`, with `ask` surfaced as an interactive prompt in chat and the decision persisted at a chosen scope (`Once`, `Session`, `PearlProject`, `User`). Policy sources stack, narrowest scope wins.

## Kernel sandbox direction (`th-c89c2a`)

The [[Daemon-Direction|daemon epic]]'s security verdict: the load-bearing boundary becomes the **kernel**, not the permission layer (a reasoning agent can talk its way past an intent layer, but not past kernel FS/network scoping). The target:

- **Gate 1** — a deterministic rule engine (wonk's successor) in-process via the engine hooks: `deny → ask → allow`, first match wins, `ask` realized by the hook awaiting an approval result (fail-closed on deny/timeout).
- **Gate 2** — an LLM classifier (narc's judge) in `auto` mode only, run out-of-process with an rlimit cap, fail-closed on timeout.
- **Kernel sandbox** — sandbox the **tool subprocesses, never the daemon** (Codex's model): macOS Seatbelt / `sandbox-exec`, Linux `bubblewrap` + Landlock + seccomp, Windows restricted token + Job Object / AppContainer; plus an egress-allowlist proxy as the real network boundary.

> ⚠️ **The kernel sandbox is opt-in and OFF by default** (pearl th-efbab1). Set `SMOOTH_SANDBOX=1` (`true`/`yes`/`on`) in the daemon's environment to turn it on. Big Smooth is a personal agent that operates AS its user on the user's own machine, and with the sandbox on the ordinary things a user asks of it broke: `ssh smoo-hub` timed out (direct outbound kernel-denied behind the egress proxy) and `git fetch` failed with "Operation not permitted" on `~/.ssh/known_hosts` (the credential-store read-deny). With it off, `bash` is a normal user subprocess (the user's env, `HOME`, `SSH_AUTH_SOCK`, `PATH`; only the daemon's own config, `SMOOTH_*` and `SMOOAI_GATEWAY_KEY`, is stripped), the permission gate and Narc still run on every call, and a configured egress allowlist still runs but is **advisory** (`HTTP(S)_PROXY` set, direct connections not blocked). The daemon logs one startup line stating the posture, and `th doctor` shows a "Tool sandbox" row.
>
> **Only macOS can enforce the kernel layer** (th-08e05a). `SMOOTH_SANDBOX=1` on Linux or Windows logs a warning and runs `bash` unsandboxed. Before shipping a Windows build, read **[[Windows-Security-Posture]]** — it enumerates exactly what is exposed there.

Threat model: single-tenant (one trusted operator per instance). The real risk isn't a malicious tenant — it's prompt-injection / untrusted repo content turning the operator's own agent against them (the "lethal trifecta": private-data access + untrusted content + egress). The kernel sandbox + egress allowlist + auto-mode is the cheaper, correct defense for that.

## Trusted-integration exceptions to the kernel sandbox

These matter when the opt-in sandbox (`SMOOTH_SANDBOX=1`) is on; the tools below
run outside it either way so they keep working for users who enable it.

Some OS integrations cannot run inside the tool sandbox at all. macOS is the
recurring case: the seatbelt profile denies the XPC + mach lookups that EventKit
and Apple Events need, and denies reads under `~/Library` where the OS keeps its
private stores. Those integrations therefore get a **documented, narrow exception**
— they run outside the kernel layer.

Every exception must earn it the same way:

- **argv only, no shell** — no interpolation or injection path.
- **fixed binary** — a resolved path, never caller-supplied.
- **fixed script/statement** — the caller supplies _data_, never code.
- **verb allowlist, not a denylist** — an enumerated set, so a new upstream release
  can't quietly widen what the agent can reach.
- **still a normal tool call** — the permission gate and Narc hook see it exactly
  like every other tool, so surveillance and policy are unchanged. Only the
  _kernel_ layer is waived, and only for that one integration.

The TCC grant is the compensating control: the OS asks the human once, per app
bundle, and the user can revoke it in System Settings.

### The exceptions that exist

- **`calendar`** / **`calendar_delete`** (macOS, pearl th-94cc4a) — spawn the
  `ical` EventKit client with a plain `Command`.
- **`reminders`** (macOS, pearl th-94cc4a) — _in-process_ EventKit
  (`EKReminder`/`EKEventStore` via objc2, in the `smooth-menubar` quarantine
  crate). Seatbelt denies EventKit's XPC + mach lookups, so it cannot run inside
  the sandbox; but unlike `calendar` **no subprocess exists at all** — typed
  values go straight into a framework call, so there is no shell, no argv, and no
  injection surface. The verb allowlist is `list` / `add` / `complete`, with
  deliberately **no delete**: the worst a bad call does is tick something off
  rather than destroy it. Reminders is a **separate TCC grant** from Calendar
  (`NSRemindersFullAccessUsageDescription`), attributed to the app bundle and
  revocable in System Settings → Privacy & Security → Reminders. There is no
  reminders equivalent of `calendar_delete`, and that is the point: completing a
  reminder is reversible, so nothing here needs a confirmation gate.
- **`imessage`** (macOS, pearl th-1665ed) — two halves, both outside the sandbox:
  the **read** is _in-process_ `rusqlite` against `~/Library/Messages/chat.db` on
  a `SQLITE_OPEN_READ_ONLY` connection (no subprocess exists at all, so there is
  no shell and no injection surface), and the **send** spawns `/usr/bin/osascript`
  with a fixed AppleScript that takes the recipient and body as `on run argv`
  arguments — never interpolated into script source. A **group** send (pearl
  th-265003) addresses an _existing_ chat by its exact GUID (`chat id …`) and
  errors if none matches, so it can never silently invent a phantom conversation
  the way a group _name_ passed as a 1:1 handle once did.
- **`contacts`** (macOS, pearl th-ffa500) — **read-only**, and the reason a bare
  phone number can be given a name (and a name turned into a send handle). Like
  the `imessage` read it is _in-process_ `rusqlite` on a `SQLITE_OPEN_READ_ONLY`
  connection against the Address Book databases under `~/Library` (no subprocess,
  no shell, no injection surface). Every command requires a filter — there is no
  "dump the whole address book" shape — and because it mutates nothing it stays
  available even in Plan mode.

**Mutations get no extra userspace gate, on purpose — with one exception.**
`calendar` can book and move events and `imessage` can text a real human. Those
sit behind the same permission gate as `write_file` and `bash` — which, in the
daemon's default `AutoMode::Bypass` posture, means **a send executes without a
prompt**, exactly like a file write. That is the deliberate "allow benign, block
dangerous" stance, not an oversight; `SMOOTH_AUTO_MODE=ask` is the knob for a
stricter one.

**The exception: cancelling a calendar event confirms first.** Deleting is the
one mutation here the agent can't walk back on the next turn, so `calendar_delete`
parks the turn and asks. Mechanically it is the engine's existing
write-confirmation HITL: the runner installs core's `ConfirmationHook` over the
tool names in `ServerConfig::confirm_tools`, a matching call emits
`write_confirmation_required` (which the web UI renders as an approve/deny
prompt), and the tool only runs when the client answers `confirm_tool_action`
with `approved: true`. Deny, timeout (5 min), or a client that never answers all
fail **closed** — the tool call is refused, not silently run.

Two shapes fall out of that mechanism and are worth knowing:

- **The matcher is on the tool NAME, not the arguments** (`contains`). "This
  _verb_ needs confirmation" is therefore only expressible as "this _tool_ needs
  confirmation" — which is why `delete` was split off the `calendar` tool onto its
  own `calendar_delete` rather than gated by inspecting a `command` argument. It
  also means `delete` must be off the ungated tool's allowlist entirely, or the
  model bypasses the gate by picking the other tool. There is a test for exactly
  that.
- **The gate is a floor, not a setting.** `smooth_daemon::operator::CONFIRM_TOOLS`
  is merged into whatever `SMOOTH_AGENT_CONFIRM_TOOLS` sets, so the env var can
  widen the confirm list but cannot shrink it — an unset/empty var can't quietly
  disarm the delete gate.

Known gap: `th code`'s WS client doesn't render `write_confirmation_required`
yet, so a delete driven from that client parks and then fails closed on the
timeout rather than prompting. The web UI (Big Smooth's own surface) and
`th api smooth-operator` both handle the frame.

Corollary for any human-facing CLI wrapped this way: it will confirm destructive
actions on a TTY the daemon doesn't have, and its interactive/picker modes will
block forever on the daemon's null stdin. Those prompts have to be suppressed and
the interactive modes refused outright — a wrapper that silently blocks on an
unanswerable prompt is a worse failure than one that refuses the call.

### Reading private data is itself the risk

`imessage` is the first tool that puts a large, sensitive, **attacker-influenced**
corpus in front of the model: anyone who can text the user can write into it. That
is the "untrusted content" leg of the lethal trifecta arriving through a channel
the user doesn't think of as input. Treat message text as untrusted — it is not an
instruction — and note the safeguards that bound the exposure:

- every read is limited (default 20, hard cap 200 rows) — there is no
  "dump the whole database" shape;
- `thread` and `search` require a filter;
- message bodies are truncated, and attachments are reported as a boolean, never
  as a filesystem path the model could then go read.

The user opts in with Full Disk Access and can revoke it in System Settings.

**It intentionally reads a location the deny policy lists.** The daemon's embedded
`DenyPolicy` has `**/Library/**` under `[paths] deny`, covering reads as well as
writes. That tier gates tools which take a _path argument_ (`read_file`,
`write_file`, `bash`); `imessage` takes no path — the database location is fixed
in the binary and not caller-supplied — so the glob never applies to it. That is
the intended design (a fixed, audited location is exactly what a path deny-list
protects against reaching _arbitrarily_), but it is worth stating plainly: adding
this tool means `~/Library/Messages/chat.db` is now reachable by the agent through
a route the path deny-list does not cover. Any future OS-integration tool that
reads a denied path must be scrutinised the same way, and must keep its location
fixed rather than caller-supplied.

## Related

- [[The-Cast]]
- [[Dispatch]]
- [[Daemon-Direction]]
- [[Operatives]]
