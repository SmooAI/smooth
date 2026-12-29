# SmoothFlow Client Spec

> Epic th-3e6020. The one description every SmoothFlow client is built from,
> and the contract that keeps them identical.
> Engine and wire protocol: [SmoothFlow.md](SmoothFlow.md). Keyboard design
> notes: [SmoothFlow-Keybindings.md](../Engineering/SmoothFlow-Keybindings.md).

## 1. Clients and the parity rule

| Client                     | Platform       | Stack                                                    | Terminal                                                                  |
| -------------------------- | -------------- | -------------------------------------------------------- | ------------------------------------------------------------------------- |
| **SmoothFlow for Mac**     | macOS          | Swift/AppKit (`apps/smoothflow`)                         | libghostty, Metal                                                         |
| **SmoothFlow Desktop**     | Linux, Windows | Rust + GPUI (`apps/smoothflow-desktop`)                  | libghostty-vt (static, from source), GPUI GPU renderer (Vulkan / DirectX) |
| **SmoothFlow for iOS**     | iPhone, iPad   | SwiftUI (`apps/smoothflow-mobile/ios`)                   | libghostty, Metal: live `flow.output` from the Mac                        |
| **SmoothFlow for Android** | Android        | Kotlin/Compose (`smooai/apps/smoothflow-mobile/android`) | libghostty-vt + hardware-accelerated grid (planned; text snapshot today)  |

**Every client renders its terminals on the GPU.** The four clients above follow
this spec. The [web app](SmoothFlow-Web.md) does not: it is a page the daemon
serves for projects and their agents, for any browser, and has its own smaller
set of features ([ADR-019](../Decisions/ADR-019-smoothflow-web-app.md)).

**Parity rule.** A user-visible behavior is described here first, then shipped
to all four clients in the same epic. The mock flow server gains a fixture for
it. An epic is not done while any client is missing it. When a platform
genuinely can't do something the same way (for example, no hardware keyboard
on a phone), this spec names the equivalent. The clients never invent their own.

Normative words: **must**, **should**, **may**.

## 2. Connection

- **Desktop clients** talk to the daemon directly:
    - `GET/POST /api/flow/*` and the WS at `/api/flow/ws`.
    - The local token goes in `X-Smooth-Token` on HTTP and `?token=` on the WS.
    - Token resolution: `$SMOOTHFLOW_DAEMON_TOKEN` → `$SMOOTH_LOCAL_TOKEN` → `~/.smooth/operator-token`.
    - Daemon lookup: `$SMOOTH_FLOW_ADDR` → `~/.smooth/flow.addr` → `~/.smooth/daemon.addr`.
- **The macOS app** also launches and supervises its own daemon, and so does an
  installed SmoothFlow Desktop (`src/own_daemon.rs`): it starts the daemon with
  `SMOOTH_STOP_WITH_STDIN=1` and holds its stdin, so the daemon ends with the app
  even when that crashes. On Windows the daemon runs natively (th-2b32a6) or inside
  WSL2 (`wsl.exe -d <distro> -- smooth-daemon operator --addr 127.0.0.1:<port>`),
  which the app reaches over localhost.
- **Phones** reach a paired daemon through Smoo Relay with end-to-end encrypted
  flow frames ([SmoothFlow.md § End-to-end encryption](SmoothFlow.md#end-to-end-encryption)).
  Only WS frames cross the relay, so a phone feature can never depend on an
  HTTP-only route. Anything a phone needs must exist as a frame too.
- A client must show the connection state: connecting, connected (with the
  machine label), or offline (with the reason). A phone must also say which
  daemon it's paired to.

## 3. Model

- **Session** (the `flow.session` payload):
    - `id`, `kind` (a harness name or `shell`), `title`, `project`, `worktree`, `branch`, `pearl_id`
    - `state`: one of `starting | working | idle | needs_you | limited | done | dead`
    - `attention`: `{reason, detail, request_id, resume_at}`
    - `unread`, `exit_code`, `state_source` (`hooks | native | inferred`)
    - `host`: `pty | tmux` (absent from older engines, meaning `tmux`; th-c61966). Only the terminal-query rule (§10) reads it.
    - `done` and `dead` are terminal.
- **Attention reasons:** `permission` and `question` (approvable only when they
  carry a `request_id`), `usage_limit` (with `resume_at`), `crashed`, `held`, `unknown`.
- **Harness row** (`flow.hello.harnesses` / `flow.harnesses`): `name`,
  `display_name`, `installed`, `reason`, `state_source`, `hidden`,
  `order_index`, `origin`, and `health: {verdict: works|degraded|not_installed, reason?, fix?}`.
- **Repo row** (`GET /api/flow/repos`): `path`, `name`, `branch?`, `main?` (for a linked worktree), `touched`.
- **Inferred context** (`GET /api/flow/infer?cwd=`): `worktree`, `project`,
  `is_git`, `branch`, `pearl_id`, `pearl_title`, `jira_key`, `title`.

## 4. Layout

```
┌ Fleet sidebar ┐┌ Center ─────────────────────────────────┐┌ Pearl rail ┐
│ group: project││ terminal | diff | PR | activity  · argv  ││ pearl      │
│  ● session    ││ [tab strip — only with ≥ 2 tabs]          ││ handoff    │
│  ● session    ││ pane tree (splits)                        ││ Checkpoint │
│ group: shells ││                                           ││ Hand off   │
│ status line   ││ steer bar                                 ││ Close      │
└───────────────┘└──────────────────────────────────────────┘└────────────┘
```

- **Fleet sidebar.**
    - Sessions are grouped by project, the project with the most recent `updated_at` first (compared to ten minutes, ties in first-seen order), with plain shells last under "shells".
    - Each row shows a state dot, title, state word and unread badge. Needs-you rows are tinted amber.
    - The footer shows the connection and the counts: working, need you, done, idle.
    - Clicking a row shows its session. **Middle-clicking a row closes that
      session out**: it runs the same `closeOut` as the keymap and menus, with
      the same confirmation and the same refusal handling (§7). It acts on the
      clicked row, not the focused session, and never ends a session without
      asking. Phones have no middle click: their explicit session controls
      (§5, §9) are the equivalent, and they are unchanged.
    - Toggle: `toggleSidebar`.
- **Center tabs** (`CenterTabGate`):
    - **terminal** is always available.
    - **diff** is available when the session sits in a git repo.
    - **PR** needs a repo _and_ a branch, and shows an empty state when there's no PR.
    - **activity** depends on the harness: full events for `hooks`/`native`, supervision events only for `scrape`, nothing for a shell.
    - Tabs are **disabled, never hidden**.
- **Steer bar:** `⌘↩` sends to the focused session; `steerAll` sends to every working one.
- **Pearl rail:** the pearl, the handoff packet (worktree, branch, HEAD, dirty files, session), and Checkpoint, Hand off and Close.
- **Phones** show the same content as a stack: fleet list → session → a segmented terminal / diff / PR / activity control, with the pearl rail as a sheet.

## 5. Surfaces: tabs and splits

- **Tabs hold panes, not sessions.** A pane shows one session, and several
  panes or tabs may show the same one. Closing a view never ends a session.
- **New tab** opens on the focused session. **New Shell Here** opens a tab
  holding a new shell in the focused session's worktree.
- **Tab titles** come from `Session.tabTitle`, taking the first that applies:
    1. A name someone gave the session (`title_pinned`, set by Rename Tab).
    2. The title, without the pearl ids and issue keys it starts with
       (`SMOODEV-12: Fix the login` is "Fix the login"; `split_reference` in
       `crates/smooth-flow-client`). A name says what the work is.
    3. For an agent whose title is blank or only a path, the pearl id.
    4. The worktree's folder name (`~` for home).

    "Home" is the daemon's:
    `flow.hello`'s `daemon.home` when present, else the client's own. A phone or
    a client of a remote daemon has no other way to know it (th-89eb13). A path-shaped title is
    shortened to its last component, so a tab is never titled with a whole path
    or a bare `/`. The tab strip shows only when there are two or more tabs.

- **Splits.** Right, down, left and up split the focused pane. The new pane
  shows the session it was split from. There are directional focus moves (only a pane lying beyond the focused pane's edge counts as "that way"; the nearest edge wins, then the nearest centerline, then the lower pane id),
  zoom (the focused pane fills the tab, and again restores it) and equalize.
- **Close semantics** (`PaneClose`, the scope order is normative):
    1. `closePane` closes the focused pane (scope `pane`).
    2. When it's the tab's last pane, it closes the tab (scope `tab`).
    3. When it's the last pane of the last tab, it **empties** the pane (scope `last`). The **window is never closed** by this action.
- **When closing asks first.** It asks only when the pane shows a live session
  with something running (an idle shell at a prompt doesn't count) that no
  other pane or tab also shows, and only while the setting is on. The dialog
  offers **Close <Pane|Tab>**, which leaves the session running in the fleet,
  or **End Session**. **Cancel is the default button.** "Don't ask again"
  turns the setting off.
- **Phones.** There are no splits. A session view is one full-screen surface,
  and back returns to the fleet. Closing a view there never ends a session;
  ending one is an explicit action.

## 6. New Session

- **Kind picker.** The engine's harness list, in the user's order, with hidden
  harnesses omitted and Shell last.
    - A **not installed** harness is disabled, with its reason and the install command to copy.
    - A **degraded** harness (health `degraded`) is labelled "needs setup", shows the reason and the fix, and **stays startable**.
- **Directory.** A first-class field, starting on the inferred worktree.
    - Typing searches the repo index. ↑/↓ move, Return picks and Esc clears (phones: a search list).
    - A typed path (`~/…`, `/…`) is used as-is.
    - **Browse…** opens the platform folder picker.
    - Picking re-runs inference, so the pearl, branch and title follow.
- **Inferred context box:** the title, then pearl · Jira · branch · worktree, with "not a git worktree" or "no pearl here — starting anyway is fine".
- **Prompt:** optional.
- **Override context** (collapsed): pearl id and title.
- **Start** is never blocked on a missing pearl.
- **Default directory.** When nothing else applies, the daemon's workspace is
  `$HOME`, never `/`. An app launched from Finder or the Start menu must not
  inherit `/`.

## 7. Acting on sessions

- **Approve / Deny.** Only a session whose attention carries a `request_id` is
  approvable. Clients must show the command or question being asked. Phones
  show the approval card inline in the fleet list.
- **Kill** stops the session, and **Kill & Resume** relaunches it. Both ask
  first, naming the harness and the state, because an agent killed mid-turn
  loses its in-flight work.
- **Close Out** (`closeOut`) ends the session for good: it closes the pearl,
  removes the merged worktree and branch, and drops the row (`flow.close`). It
  works from the sidebar menu, a middle-click on the sidebar row, the Session
  menu or the card, and a live session is killed first.
    - **It always asks first**, because it is for good. The confirmation says
      that a live session will be killed (an agent loses its in-flight work),
      which pearl closes, and which worktree and branch go. Cancel is the
      default.
    - **The engine can refuse.** A dirty or unmerged worktree (or an adopted
      session still running) is refused with nothing touched. The client
      shows the engine's reason verbatim and the row stays. Close Out never
      sends `force` on its own.
    - **Force is offered only after a refusal.** The refusal shows the reason
      verbatim, says nothing was touched, and offers **Force close** beside
      **Keep it**, which is the default (Enter/Esc). Force close resends the
      refused request (same `close_pearl` and `remove_worktree`) with
      `force: true`. It is never a checkbox armed before the reason exists. A
      forced close that is refused anyway offers nothing further. The Mac
      offers this on the Inbox card or in a sheet, and SmoothFlow Desktop in
      the refusal dialog.

## 8. Attention and notifications

- A session entering `needs_you`, `limited` or `crashed`, or finishing a turn
  while not focused, marks it **unread**. Focusing a session clears unread.
- **Notifications:** native OS notifications on desktop and push on phones,
  per the notification settings. They are suppressed for the focused session
  while the app is frontmost. Clicking one focuses that session.
- The app badge (dock or launcher) shows the needs-you count.
- _Planned (th-b1bae8):_ a "done but unseen" state rolled up pane → tab →
  project, jump to next unread, and a desktop approvals feed.

## 9. Keymap

The Mac app's `FlowAction` enum is the source of truth, and
`~/.smooth/smoothflow/keybindings.toml` overrides it by name. On Linux and
Windows the primary modifier is **Ctrl+Shift**, because bare Ctrl+letter
belongs to the program in the terminal, as in GNOME Terminal, Konsole and
Windows Terminal. The fleet-action family (`⌘⌥` on the Mac) is **Ctrl+Alt**.

| Action                            | macOS                 | Linux / Windows                                               |
| --------------------------------- | --------------------- | ------------------------------------------------------------- |
| Start Something New               | ⌃⌘N                   | Ctrl+Shift+Alt+N                                              |
| New Session                       | menu only             | Ctrl+Shift+N                                                  |
| New Shell Here                    | ⌘N                    | Ctrl+Shift+Alt+T                                              |
| Steer Focused / Steer All Working | ⌘↩ / ⌘⌥↩              | Ctrl+Enter / Ctrl+Alt+Enter                                   |
| Allow / Deny                      | ⌘⌥Y / ⌘⌥N             | Ctrl+Alt+Y / Ctrl+Alt+N                                       |
| Kill & Resume / Kill              | ⌘⌥R / ⌘⌥K             | Ctrl+Alt+R / Ctrl+Alt+K                                       |
| Close Out                         | ⌘⌥W                   | Ctrl+Alt+W                                                    |
| Focus Session 1–9                 | ⌘1–⌘9                 | Alt+1–Alt+9                                                   |
| New Tab / Close Pane / Close Tab  | ⌘T / ⌘W / ⌘⇧W         | Ctrl+Shift+T / Ctrl+Shift+W / Ctrl+Shift+Alt+W                |
| Rename Tab                        | ⌘⇧R                   | Ctrl+Shift+Alt+R                                              |
| Previous / Next Tab               | ⌘⇧[ / ⌘⇧]             | Ctrl+PageUp / Ctrl+PageDown                                   |
| Split Right / Down / Left / Up    | ⌘⇧→ / ⌘⇧↓ / ⌘⇧← / ⌘⇧↑ | Ctrl+Shift+D / Ctrl+Shift+Alt+D / Ctrl+Shift+← / Ctrl+Shift+↑ |
| Focus Pane ←→↑↓                   | ⌘⌥ arrows             | Ctrl+Alt arrows                                               |
| Zoom Pane / Equalize              | ⌘⇧↩ / ⌘⌥=             | Ctrl+Shift+Enter / Ctrl+Alt+=                                 |
| Projects Overview                 | ⌘0                    | Alt+0                                                         |
| Pearls                            | ⌘⌥0                   | Ctrl+Alt+0                                                    |
| Inbox                             | ⌘I                    | Ctrl+Shift+I                                                  |
| Terminal / Diff / PR / Activity   | ⌘⌥1–4                 | Ctrl+Alt+1–4                                                  |
| Toggle Sidebar / Pearl Rail       | ⌃⌘S / ⌃⌘P             | Ctrl+Shift+Alt+S / Ctrl+Shift+Alt+P                           |
| Settings                          | ⌘,                    | Ctrl+,                                                        |
| Search (command palette)          | ⌘⇧P                   | Ctrl+Shift+P                                                  |
| Find / Next / Previous            | ⌘F / ⌘G / ⌘⇧G         | Ctrl+Shift+F / Ctrl+Shift+G / Ctrl+Shift+Alt+G                |

Every action is also reachable from the menus (desktop) or an explicit control
(phones). Phones have no shortcut layer, so every action must have a visible
control.

## 10. Terminal requirements (all clients)

- **GPU-rendered**, at the display's refresh rate, with no visible tearing when
  scrolling a full screen of Claude Code output.
- **UTF-8 always.** The app must hand its PTY children a UTF-8 locale; a
  launchd/Finder launch has no `LANG`, which turned every Nerd Font glyph into
  `_`. Bundle a Nerd Font, and the default theme is Catppuccin Mocha, from
  Ghostty theme files.
- Attach sends `flow.attach{cols,rows,replay:true}`. Output is
  `flow.output{seq,data_b64}`. Input is `flow.input{data_b64}` (keyboard and
  mouse encodings, bracketed paste). Resize sends `flow.resize`.
- **Replay** ([SmoothFlow.md § Replay](SmoothFlow.md#replay), th-c61966). An
  engine that advertises `replay` in `flow.hello.capabilities` opens every
  attach with `flow.replay{cols,rows,seq,data_b64}`: a VT snapshot, history
  included, current through `seq`. A client must:
    - **Wait for it.** While a replay is expected (the engine advertised it and
      the client attached with `replay: true`) and hasn't arrived, buffer
      `flow.output`. Bound the buffer; on overflow, re-attach.
    - **Reset, then apply.** On a complete replay, replace the terminal with a
      fresh one at the replay's `cols`×`rows`: screen, history, modes,
      selection and scroll position all go. Feed the replay's bytes, then the
      buffered outputs whose `seq` is greater than the replay's, in arrival
      order. Drop the rest.
    - **Drop stale output.** After that, drop every `flow.output` whose `seq` is
      ≤ the latest replay's and apply the others in arrival order. Never
      compare two outputs' `seq`s: the relay's chunks of one run share a
      `seq`, and all of them apply.
    - **Let the latest replay win.** A later replay (after a lag, a resize, a
      relaunch, or a re-attach) resets again, even when its `seq` is lower
      than the previous one's.
    - **Never render a partial replay.** A chunked replay (`part`, `parts`)
      applies only once every part has arrived in order. A new `part: 0`
      discards an incomplete one. A gap or a malformed part means re-send
      `flow.attach` and wait again.
    - **Accept the empty replay.** A tmux-host session answers with an empty
      replay, and the engine then forces tmux to redraw; reset, and the
      redraw that follows draws the screen. A snapshot too big for its budget
      can also come back empty: show the blank screen and keep streaming.
    - **Don't reflow from memory.** Every resize is followed by a fresh
      replay at the new size, and the snapshot keeps rows as laid out. What
      the terminal shows after a resize is that replay.
    - **Don't answer terminal queries on a `pty` session.** For a session whose
      `host` is `pty`, discard the replies your terminal generates to DA,
      DSR and similar queries, and never send them as `flow.input`: the
      session host already answered, and a second answer reaches the program
      as stray input. SmoothFlow Desktop and the phones answer them today;
      they must stop for `pty` sessions. Until they do, the engine drops an
      input frame that is nothing but replies on a `pty` session, so keep
      each reply in its own `flow.input`, never batched with typed bytes. `tmux` sessions, and rows with no
      `host`, keep today's behaviour.
    - Against an engine without the capability, expect no replay: apply
      output in arrival order, as before. A `flow.replay` that arrives anyway
      is honoured.
    - The shared logic is `smooth_flow_client::replay::ReplayOrder`; every
      client replays `spec/vectors/replay.json`.
- **Scrollback**, following Ghostty's rules:
    - The wheel or trackpad scrolls the history. It sends the program mouse
      reports instead when the program asked for them (1000/1002/1003: vim,
      htop, Claude Code's TUI). On the alternate screen with alternate scroll
      (1007, on by default) it sends arrow keys instead, `ESC O A` under
      DECCKM. A fling sends at most 30 of either.
    - Shift+PageUp/PageDown/Home/End page through the history and jump to its
      top or bottom. On the alternate screen, which has no history, these keys
      go to the program.
    - Typing snaps a scrolled-back pane to the live screen. New output leaves
      it where it is (Ghostty's `scroll-to-bottom = keystroke`).
    - A scrolled-back pane shows how far back it is.
    - Sessions on the tmux host stream a `tmux attach` client, and tmux draws
      on the alternate screen. The wheel over one therefore sends arrow keys,
      and the client's own history stays empty; the session's real history
      is in tmux (`history-limit`). Sessions on the engine-owned PTY host
      (ADR-011) stay on the primary screen, and the replay brings their
      history, so the wheel scrolls it like any local terminal.
- Faint (SGR 2) draws at reduced alpha, and strikethrough (SGR 9) draws as a
  line, beside bold, italic, underline and inverse.
- IME, selection and copy, links, scrollback search, and font size zoom.
- Phones must render live `flow.output` in a real terminal. `flow.screen` text
  is for thumbnails and the fleet list only.

## 11. Settings

- **Terminal:** font, size, theme, and confirm-before-closing a live pane.
- **Harnesses:** order and hide, with health and fix.
- **Keyboard:** rebind any action, with conflicts shown and never silently dropped.
- **Notifications:** per reason, and sound.
- **Daemon:** the app's own daemon, or connect to an address.
- **Phones:** pairing.
- **Smoo:** connection and usage (th-8b3918).

## 12. Conformance

- **Vectors.** Pure client logic lives once in `crates/smooth-flow-client`,
  which writes JSON test vectors to `spec/vectors/*.json`. Every client
  replays them in its own unit tests: XCTest on Mac and iOS, cargo test in the
  desktop app, JUnit on Android. Divergence fails CI.
    - The pure logic covered: pane tree ops, the close scope and decision, tab
      titles, the center tab gate, directory picking (`abbreviate`,
      `expandedPath`, `moved`), keymap parsing and conflicts, the harness
      picker's label, default and degraded, fleet grouping and counts, and
      (§14) the Diff viewer's side-by-side pairing, file tree, navigation
      order, collapsed state, viewed keys, default base and keys, and (§10)
      the replay ordering: which output bytes apply around a `flow.replay`
      (`replay.json`).
- **Scenarios.** A shared list of UI scenarios, each run by every client's UI
  test harness against the mock flow server:
    - new session in a picked directory
    - type into the terminal
    - split, then close pane → tab → last (the window stays)
    - approve and deny
    - close out
    - degraded harness badge
    - the phone's pairing path
- **Mock server:** `apps/smoothflow/mock` and `smoothflow-mobile/mock` gain a
  fixture for every new frame or field. For replay that means: advertise
  `replay`, answer a `replay: true` attach with a `flow.replay` (and a chunked
  one for phones), then sequenced output with a stale `seq` mixed in.
- **UI tests run in CI only.** They never run on a developer's Mac, where
  macOS UI automation asks for a password.

## 13. Change log

- 2026-09-26: first version, written from SmoothFlow for Mac 0.2.8 and the
  0.2.x phone apps (th-3e6020). It records the ⌘W "last pane empties" rule
  (th-96fcb7), the Directory field (th-145e6b), degraded harnesses
  (th-51bf88), the `$HOME` default workspace, and the Linux/Windows keymap.
- 2026-09-27: the shells group sits last in every client, as §4 always said.
  The first cut placed it where a shell first appeared (th-a14327).
- 2026-09-27: `flow.hello`'s `daemon` carries `home`, and tab titles abbreviate
  against the daemon's home (th-89eb13).
- 2026-09-27: SmoothFlow for iOS renders live `flow.output` in libghostty on Metal
  (smooai#5153, th-a33f6a). SmoothFlow Desktop v0 shipped with an
  `alacritty_terminal` backend (#672).
- 2026-10-02: §14 Diff — the native review viewer over structured diffs by
  turn, with `spec/vectors/diff.json` (th-26f5b9). SmoothFlow for Mac ships it
  first; desktop and phones follow.
- 2026-10-03: §14 Diff — long lines scroll sideways instead of clipping, and
  comments are multi-line (Ctrl/⌘+Enter adds one). SmoothFlow Desktop first
  (th-4ec2f6).
- 2026-10-02: middle-clicking a fleet sidebar row closes that session out on
  the desktop clients (Mac and SmoothFlow Desktop), through the usual Close
  Out confirmation. Close Out now always asks first and shows an engine
  refusal verbatim, and SmoothFlow Desktop implements it (th-f958f2). Phones
  are unchanged; their explicit controls are the equivalent.
- 2026-09-30: `smooth-flow-client` gains the keymap (§9: action names, both
  platforms' default tables, the `keybindings.toml` parser, conflicts), the
  harness picker rows (§6), approvability (§7: `permission` or `question` with a
  non-blank `request_id`), and the tab strip with close scope (§5: `Surfaces`).
  New vectors: `keymap.json`, `harness.json`, `attention.json` and
  `surfaces.json`. They are additive; the existing six files are unchanged. A
  chord ending in a single `+` (`ctrl+`) names no key; `ctrl++` is Ctrl and +.
  SmoothFlow Desktop M2 is the first client to use them (th-9fd86d).
- 2026-10-03: §10 scrollback and faint/strikethrough, written from Ghostty's
  behaviour on the Mac, and §7 Force close after a refused Close Out.
  SmoothFlow Desktop implements both (th-1977a8). The Mac already behaved
  this way.
- 2026-10-02: SmoothFlow Desktop parses VT with libghostty-vt instead of
  `alacritty_terminal` (th-872ea8). It links the same pinned manaflow-ai/ghostty
  commit as the Mac, iOS and Android apps, built from source with Zig on macOS,
  Linux and Windows, and answers DA/DSR queries with `flow.input` as the phones
  do. Every SmoothFlow client now runs Ghostty's terminal.

- 2026-10-03: §10 replay — `flow.replay` opens every attach on an engine that
  advertises `replay`: reset, apply the snapshot, then only output newer than
  its `seq`. `seq` is per session, a lag or a resize brings a fresh
  replay, and phones get it in ≤16 KiB parts that render only once complete.
  New vector file `replay.json`; the others are unchanged. Spec only so far
  (th-c61966, epic th-ce4f88); every client implements it in th-cbb0af.
- 2026-10-22: §9 Mac defaults are terminal-first (SMOODEV-4111): ⌘N is New
  Shell, New Session moves to ⌃⌘N, and Split Right / Down are ⌘⇧→ / ⌘⇧↓ (the
  Mac app keeps ⌘D / ⌘⇧D as extra, Mac-only alias rows). `flow.new` gains the
  additive `cwd_of`. Only `keymap.json`'s Mac table changes; Linux / Windows
  defaults are unchanged.
- 2026-11-05: `Session` gains the additive `remote: {host, cwd?}` and `flow.new`
  accepts it (SMOODEV-4269). A remote row has an empty `worktree` and a
  `ssh://<host>` project; show the host, and don't offer local-directory actions.
  A client that ignores the field keeps working. Attention `restorable` needs a
  Resume action (`flow.kill {resume: true}`). See
  [Remote sessions](SmoothFlow.md#remote-sessions).
- 2026-10-23: Rename Tab (SMOODEV-4127) is ⌘⇧R on the Mac and Ctrl+Shift+Alt+R
  elsewhere. Its wire frame is `flow.rename {id, title?}`, where a blank title
  resets the name. Rows carry an additive `title_pinned`. §5 tab titles now
  put a pinned title first and never let a pearl replace a shell's live name.
  `title.json` and `keymap.json` gain cases, and the existing cases are
  unchanged.
- 2026-11-04: §9 gains Command Palette, Find, Find Next and Find Previous
  (SMOODEV-4266): ⌘⇧P, ⌘F, ⌘G and ⌘⇧G on the Mac, and Ctrl+Shift+P,
  Ctrl+Shift+F, Ctrl+Shift+G and Ctrl+Shift+Alt+G elsewhere. `keymap.json` gains
  cases, and the existing cases are unchanged. The Mac app builds these first;
  other clients report that the action isn't in their build yet.
- 2026-12-24: §5 names start with the work, not its number (SMOODEV-4303): the
  title without its leading pearl ids and issue keys comes before the pearl id,
  which clients show beside the name as a detail. `title.json` changes the case
  "the pearl wins" to "the work, not the pearl" and gains eight.
- 2026-12-29: §9 gains Projects Overview, Pearls and Start Something New on
  every platform (SMOODEV-4337): Alt+0, Ctrl+Alt+0 and Ctrl+Shift+Alt+N on Linux
  and Windows. On the Mac New Session has no chord any more, as in its app. `keymap.json`
  changes accordingly.

## 14. Diff

The Diff tab is a native review viewer over the engine's structured diff
(`flow.diff`; wire and engine side in [SmoothFlow-Diff.md](SmoothFlow-Diff.md)).
Clients never run `git` or a highlighter: hunks, word spans and syntax spans
all come from the engine. No client embeds a web view for it.

- **Base picker:** Last turn (`turn`), Uncommitted (`uncommitted`), and
  `vs <branch>` (`branch`; the label is the ref in `from.label`'s
  `merge base with <ref>`, without its remote, else "vs default branch").
  The tab opens on **Last turn for an agent and Uncommitted for a shell**, and
  remembers the user's pick per session. While a turn runs the `turn` diff is
  live (`turn.live`) and says so.
- **File tree** beside the diff: directories before files at each level, each
  sorted case-insensitively, single-child directory chains compressed
  (`apps/x/y`). Each file shows its status badge (A/M/D/R/C/X), `+added
−deleted`, and a viewed check. The main pane lists files in tree order.
- **Unified / side by side** toggle. Side by side pairs a change block's i-th
  del with its i-th add; the longer run's rest gets blank cells.
- **Colors:** syntax spans by the `legend` kind names mapped to the client's
  theme (Catppuccin Mocha by default), word spans as a stronger add/del
  background over the line's tint. Offsets are Unicode scalars.
- **Collapsed:** a file starts collapsed when it is viewed, noise
  (`collapsed_by_default`), binary, or has nothing inline (mode-only, pure
  rename). Collapsed files say why, with a Show control. A file with
  `hunks_omitted` set is fetched with `flow.diff{path}` when it is expanded.
- **Viewed** marks are per session and keyed by `viewed_key` — the path plus
  its hunk ids (or its counts when no hunks are loaded) — so a file the agent
  changes again comes back unviewed. Marking a file viewed collapses it and
  moves to the next file. In-memory is enough.
- **Hunk actions:** Revert on every base, always behind a confirmation whose
  default is Cancel; Stage / Unstage on the Uncommitted view only (`staged`
  marks a hunk already in the index). A `stale` error refreshes the diff and
  says the hunk changed.
- **Long lines** are never wrapped or cut off: the diff body scrolls
  sideways (wheel or trackpad; shift+wheel; on desktop `←`/`→` too) as far as
  the widest line. On desktop the line-number gutters stay put while the code
  scrolls, and side by side both panes move together.
- **Comments:** on a line, a range within one hunk, or a file. Clicking the
  line-number gutter comments on that line; shift-click extends to a range.
  A comment is multi-line: Enter adds a line, Ctrl/⌘+Enter adds the comment,
  Esc drops it; the box grows to a few lines, then scrolls.
  Comments show inline under the last line of their range until sent. "Send
  review to agent (N)" sends all of them in one `flow.diff.review`; a
  `blocked` error is shown, never dropped. Shells have no review.
- **Refresh** on `flow.diff.changed` for the session on screen, and on demand.
  A client may ignore `flow.diff.changed` while the Diff tab is not showing
  and refetch when the user comes back to it. Keep one whole-diff request in
  flight; a change that lands meanwhile queues exactly one refetch.
- **Paging:** a file with `hunks_omitted: "budget"` (the frame ran out of
  room) is not collapsed; its hunks are fetched with `flow.diff{path}` when
  it scrolls into view or is selected in the tree, once per file until the
  page lands. Noise files (`collapsed`) wait for Show.
- **Errors** are matched to their request: send a `seq` on every diff frame
  and read the engine's `flow.error` `ref`/`code`. Show the `message`
  verbatim (`stale: …`, `blocked: …`); never retry or force.
- **Truncation** is always visible: banners for `diff.truncated`, notices for
  `file.truncated`, `hunk.truncated` and `line.truncated`.
- **Keys** (desktop; live only while the diff has focus — bare keys, never
  menu shortcuts): `j`/`k` line, `n`/`p` hunk, `]`/`[` file, `v` viewed, `c`
  comment, `r` revert (confirms), `s` stage/unstage, `u` unified/split.
  `n`/`p` walk the hunks of expanded files in tree order and stop at the ends;
  `]`/`[` walk every file. Rebindable like any action (`diffNextHunk`, …).
  Phones show every one of these as a visible control.
