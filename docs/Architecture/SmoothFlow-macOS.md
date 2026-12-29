# SmoothFlow — the macOS shell

Pearl th-f7f823 (lane B of the SmoothFlow epic th-6ac036). Source: `apps/smoothflow/`.

SmoothFlow is the native macOS fleet console for Smooth agents: a sidebar of
every session grouped by project, a real terminal per session (libghostty), an
inbox of what needs a human, and a pearl rail. **The app holds no state.** Every
fact on screen arrived as a `flow.*` frame from the engine (`smooth-flow`, lane
A, hosted in `smooth-daemon`); every decision leaves as a `flow.*` frame. The
protocol is [`smoothflow-protocol.md`](../../apps/smoothflow/mock/protocol.md)
(v0 contract, mocked by `apps/smoothflow/mock/server.mjs`); the engine's own
account is [`SmoothFlow.md`](SmoothFlow.md). The shell was built against the
mock and then integrated with the real engine (section below).

![main](assets/smoothflow/main.png)

## Shape

```
apps/smoothflow/
├── project.yml                  xcodegen spec (the .xcodeproj is generated, gitignored)
├── Info.plist / entitlements.plist   hand-maintained — see "xcodegen traps"
├── LaunchAgents/…daemon.plist   SMAppService agent, copied to Contents/Library/LaunchAgents
├── Resources/   SmoothFlow.icns + SVG masters, MenuBarTemplate.png (status item glyph)
├── Sources/
│   ├── Flow/        FlowFrame (codec) · FlowStore (reducer) · FlowClient (WS) · DaemonAddress · DaemonManager
│   ├── Terminal/    GhosttyRuntime (one ghostty_app) · TerminalSurfaceView (NSView per session) · TerminalFind · TerminalLink
│   ├── Browser/     BrowserURL (what may load) · BrowserPaneView (WKWebView + URL bar)
│   ├── UI/          MainWindow (AppKit split) · CenterViewController (tabs, splits, steer bar)
│   │                FleetSidebar · PearlRail · InboxView · Sheets · SettingsView (SwiftUI in NSHostingView)
│   │                CommandPalette (⌘⇧P: AppKit panel and field over a SwiftUI list)
│   ├── Permissions/ Permissions (TCC status + asks) · AttentionNotifier (attention → UNNotification)
│   └── App/         AppController (coordinator) · AppDelegate (menus, shortcuts)
├── Tests/           XCTest: frame codec, store reducer, notification mapping, address resolution
├── mock/server.mjs  zero-dependency mock flow engine (node)
└── scripts/         ensure-ghosttykit.sh · ghosttykit.lock · build-release.sh · bump-version.sh · tcc-probe.sh
```

AppKit owns the window, splits, terminal, tab strip, steer bar and menus;
the list/card/form surfaces (sidebar, rail, inbox, sheets, settings) are SwiftUI
hosted in `NSHostingView` — same product, a third of the lines.

## Terminal: libghostty in MANUAL I/O mode

The engine owns every PTY (agents run under tmux on the engine side). The
shell therefore uses the manaflow-ai/ghostty fork's **manual I/O surface
mode** (`GHOSTTY_SURFACE_IO_MANUAL`): ghostty spawns nothing, `flow.output`
bytes are pushed in with `ghostty_surface_process_output`, and whatever the
user types comes back out of the `io_write_cb` already terminal-encoded and is
sent as `flow.input`. Upstream ghostty has no such API — this is why the pinned
`GhosttyKit.xcframework` is the fork's prebuilt (see `scripts/ghosttykit.lock`;
`ensure-ghosttykit.sh` verifies the sha256 and refuses anything else). It is
linked as the raw static archive + module map (`OTHER_LDFLAGS` /
`SWIFT_INCLUDE_PATHS` in `project.yml`), not as an xcframework dependency: the
moment a SwiftPM package (Sparkle) is in the project, Xcode's build description
rejects the fork's xcframework with "There is no XCFramework found at …" even
though it is right there. Fetch it **before** `xcodegen generate` — a project
generated against a missing `Vendor/` fails the same way after the fetch.

One `TerminalSurfaceView` per session, created on first focus and kept for the
session's life, so scrollback lives in the surface. Keys go through
`interpretKeyEvents` (IME/dead keys work) then `ghostty_surface_key`; mouse,
scroll (precise + momentum bits), resize (`flow.resize` on grid change), focus
and content scale are forwarded. The surface area is a stack of **tabs**, each
holding a **binary split tree** of panes (nested `NSSplitView`s — no
third-party splitter, bonsplit's submodule is not vendored here); see
[SmoothFlow-Keybindings.md](../Engineering/SmoothFlow-Keybindings.md).

On a `pty` session (`flow.session.host == "pty"`) the surface uses
`GHOSTTY_SURFACE_IO_MANUAL_MIRROR` instead (`TerminalSurfaceView.ioMode`):
the same manual I/O, but ghostty's parser doesn't answer DA/DSR and similar
queries, because the session host already did (ADR-014). A tmux session keeps
`GHOSTTY_SURFACE_IO_MANUAL`, since tmux swallows its client's answers.

### A tab switch stays off the slow path (SMOODEV-4127)

Each surface tab keeps its own `PaneTreeView`, stacked in one area with only the
active one visible, so a switch is a hide and a show. It does not rebuild split
views or re-parent surfaces. `TerminalSurfaceView` pushes a size to Ghostty only
when the pixel size changed, and ignores re-parent notifications that leave the
window and scale the same. `SurfaceTabBar.change` restyles the strip in place
unless a tab came or went.

A tree can be built before it has a size (at launch, or on a restored tab's
first show). Its saved fractions then wait for the first `layout`, so the split
view's default division never overwrites them.

To measure it, `TabLatency` logs queue, handler and on-screen times per action:

```bash
log stream --predicate 'subsystem == "ai.smoo.smoothflow" AND category == "latency"' --level debug
```

### The layout survives a relaunch (SMOODEV-4238, ADR-014)

Tabs, each tab's split tree and divider fractions, focus, zoom, the active tab
and which session each pane shows are saved as one JSON value in the app's
defaults (`surfaceLayout`; `Sources/UI/SavedLayout.swift`). The save is
debounced 0.5 s after any change and also runs in `shutdown`. On launch,
`buildSurfaceArea` restores it with fresh pane ids. Leaves are saved by
position, because `PaneID`s are process-local.

Panes re-render as their sessions arrive from the engine. A live session is
re-adopted, a dead agent is resumed and a shell reopens in its last directory
(see [SmoothFlow § pty host](SmoothFlow.md#pty-host)), so the panes fill back
in. A pane whose session the engine no longer knows comes back empty. It is
never removed, and a corrupt or newer-version value is ignored.

## Projects and their agents (SMOODEV-4303)

The sidebar starts with your projects and the agents on them, the same ones the
[web app](SmoothFlow-Web.md) and `th board` show. Sessions are listed below them.

They are in one list, the newest first, whichever folder they are in. One that was quiet
for 14 days with nobody on it is left out; Search and Pearls still find it. Agents
that another agent started are below that agent. How that is told, and which closed agents can be resumed: [SmoothFlow for iPhone](../Engineering/SmoothFlow-iOS.md). Sessions that ended over
a day ago are folded into "Ended earlier"; nothing is deleted.

| Click                              | You get                                                                   |
| ---------------------------------- | ------------------------------------------------------------------------- |
| a project                          | everybody's terminal: the leader on the left, helpers beside it           |
| an agent                           | that agent alone, with the whole tab, and its task and messages beside it |
| **Resume** on a closed agent       | the same conversation, running again                                      |
| **Only this**, **Show all** or ⌘⇧↩ | from the team to one agent, and back                                      |
| Overview (⌘0)                      | every question that waits for you, and the projects in progress           |
| Pearls (⌥⌘0)                       | every pearl of every project, in 3D                                       |
| a folder                           | its page: what it is, where things stand, who works there, files, commits |
| **Start** (⌃⌘N)                    | say what you want; an agent or a team gets going                          |

Agents that join or leave get and lose their pane by themselves. **Closing a pane
or a tab never ends an agent**; opening the project again brings it back. An agent
that runs in a window of its own is watched here, and you can write to it or take it over.

**Start** asks one thing: what you want to work on. Where it happens is filled in
with the folder used last; a new folder or a repository to clone goes in `projects.dir`
(`~/dev`). Who works on it is one agent of your usual kind, or the team you pick
under Change…. One agent just starts. Only a team gets a project, with tasks when the
work splits up. A folder is trusted without asking only if it is made here and empty.

How it is built, in `Sources/Board/`:

- **`BoardStore`** polls `GET /api/board` every 3 s, less often while the window
  is hidden.
- **A project is a tab** (`SurfaceTab.board`). `sync(crew:)` makes its panes match
  who is on it and leaves dividers alone unless somebody came or went.
- **`AgentTerminal`** joins one agent's terminal to a libghostty surface over
  `/api/board/terminal`. The app keeps one per agent on screen, and reconnects.
- **`BoardPanel`** (right rail) and **`BoardPage`** (over the center) are SwiftUI;
  there is no web view in them. `BoardStore.follow` reads one card's `Story` every
  3 s while its view is there and the window can be seen. `Stories` keeps what was
  read, so a project opened before is there at once, and half-written messages.
- **`FolderPage`** needs nobody to fill it in. It reads `GET /api/board/folder?root=`
  every 15 s while it is open; the rules are in
  [SmoothFlow for iPhone](../Engineering/SmoothFlow-iOS.md#a-folders-page). `FolderBrief`
  (`Sources/Shared/`) is the same file in both apps. Files open from the disk:
  Markdown in the page, the rest in Quick Look.
- **A tab with nothing in it is not shown** in the panel (Tasks, Docs, Changes).
- **`Prose`** draws the Markdown agents write, with the system's parser. It never
  loads anything: a picture shows as its description, and only `http(s)` links open.
- **Actions on a session** (Allow, Kill, Steer, …) are off while a project is on
  screen, because the session they would reach is out of sight.
- A saved layout keeps a project's tab as a place, not as panes.

### The pearls in 3D (SMOODEV-4313)

**Pearls** shows You in the middle, every project as a sphere of its own pearls, and
the links between them. A project that is part of another one hangs on it, the rest
hang on You (`th pearls projects`). Drag to look around, scroll or use WASD to fly,
type to find a pearl. **Open** on a pearl goes to the project or agent that has it. If
nobody does, a card tells what it is about and can start an agent.

- `PearlsPage` reads `GET /api/board/graph` once each time it opens. Amber is only for
  pearls whose agent waits for you, never for a high priority.
- `Sources/PearlSpace/` has no part of the app in it, and the iPhone app builds it too: `Space` places everything, and
  the same pearls always get the same places. `SpaceRenderer` (Metal) draws only when
  something moves. `SpaceView` has the controls, for Mac and iPhone.
- The far view is computed from the window's shape, so every project is in sight.
- The Windows and Linux app has its own port of these rules in
  `apps/smoothflow-desktop/src/pearls/`; a pearl has the same place in both.

## Browser pane (SMOODEV-4270)

A browser pane is a leaf of the same split tree as a terminal pane, so splits,
zoom, directional focus, ⌘W and tabs all work on it unchanged. `SurfaceTab.browsers`
maps a pane to its URL, and a pane is a browser or shows a session, never both.
The `BrowserPaneView` lives inside its `SessionPane`, which `PaneTreeView` keeps
across a relayout, so a split or a zoom does not reload the page. A restored tab
loads its pages the first time it is shown.

**Opening one.** ⌘⇧L (Browser ▸ New Browser Pane) fills the focused pane if it is
empty and otherwise splits right, with the keyboard in the URL bar. Picking a
session in the sidebar never overwrites a page: with a browser focused, the
session goes to the tab's first terminal pane, or to a new split if there is none.

**Terminal links.** `AppController.performLink` is the single hook, set as each
surface's `performLink`. It takes what `TerminalLink.resolve` already decided. A
web page goes to `CenterViewController.openLink`, which reuses the tab's browser
pane or opens one beside the terminal and leaves the keyboard in the terminal.
Everything else (mail, ssh, files) keeps `TerminalLink.perform`. Settings ▸
Terminal ▸ _Open ⌘-clicked web links in a browser pane_
(`browser.openTerminalLinks`, on by default) sends web links to the default
browser instead.

**Site data: non-persistent.** All panes share one in-memory
`WKWebsiteDataStore.nonPersistent()`. Cookies and storage end with the app, and
nothing a page leaves is written to disk. This console opens links that agents
print, which are untrusted, and an in-memory store means such a link never lands
in a long-lived signed-in session. The cost is signing in again after a relaunch.
An app-specific persistent store would keep logins, and it is a one-line change in
`BrowserWebSetup` if that turns out to be the better trade.

**A page gets no bridge.** There are no script message handlers and no user
scripts. `BrowserPaneView` refuses downloads, camera and microphone, and it keeps
`target=_blank` and clicked `window.open` in the pane. Script cannot open windows
by itself. Web Inspector is off. Agent control of the browser is not built.

**A page cannot take the keyboard.** A page's `focus()` makes WebKit call
`makeFirstResponder` on the window directly, and that ignores
`acceptsFirstResponder`, so a page loading beside a terminal could take keystrokes
meant for an agent. `BrowserSafeWindow` (the main window's class) turns those calls
down. The web view takes the keyboard only from the app, from a recent click in it,
or from Tab.

**Only http and https.** `BrowserURL` has the rules:

| Where                                   | Rule                                                                                                  |
| --------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| URL bar                                 | `http://`, `https://` or a bare host. Every other scheme is refused, as are `file:` and `javascript:` |
| URL bar, disguises                      | control characters, whitespace, backslashes, `user@host` and paths are refused                        |
| Bare host                               | https, except a local one (`localhost:3000`, `smoo-hub`, `.local`, private IPv4), which gets http     |
| Top-frame navigation (links, redirects) | `http` and `https` only, checked in `decidePolicyFor`, and never handed to macOS                      |
| A page's own frames                     | also `about`, `data` and `blob`, which stay in the page's sandbox                                     |
| A saved URL                             | the bar's rules again, because the saved value is editable. A failure leaves the pane empty           |

`Info.plist` sets `NSAllowsArbitraryLoadsInWebContent`, because App Transport
Security otherwise blocks plain http in a web view, and dev servers speak it. The
key covers `WKWebView` only.

**Saved layout.** `SavedTab.browsers` (leaf position → URL) is optional, and it is
left out of the JSON when a tab has no browser. `SavedLayout.version` stays 1: a
layout from before this decodes, and an older build reading a newer layout shows
those panes empty. Only the URL is saved, so history and site data do not come
back. The URL is saved whole, so a token in a query string lands in the app's
defaults.

Not built: find in page (⌘F does nothing on a browser pane), file uploads, and
downloads.

Known gap: WebKit blocks some ports outright (port 1, for example) and reports
nothing to the navigation delegate, so such a URL leaves a blank page with no
message. A refused connection on any other port does show a message.

## Daemon lifecycle and TCC — the part cmux gets wrong

macOS attributes a TCC decision to the **responsible process**, and only an app
bundle's main executable launched through LaunchServices can _ask_. A daemon
started from a terminal inherits the terminal's grants and can never prompt, so
"grant Calendar to Smooth" silently fails. SmoothFlow therefore never adopts a
daemon it did not start:

- **Child mode (default):** the app spawns `smooth-daemon operator --addr 127.0.0.1:<free port>`
  (binary: bundled `Contents/MacOS/smooth-daemon` → `~/.cargo/bin` → `PATH`),
  restarts it with backoff if it dies, and kills it on quit. The daemon writes
  `~/.smooth/daemon.addr` as usual so `th flow` finds it.
- **Start at login (Settings ▸ General):** `LoginItem` registers the app itself
  with `SMAppService.mainApp`. It is on unless the person unticks it in the
  first-run setup; that first answer is given once, and only by an app in an
  Applications folder. Later changes here or in macOS's Login Items stay.
- **LaunchAgent mode (Settings ▸ Daemon):** `SMAppService.agent` registers
  `Contents/Library/LaunchAgents/ai.smoo.smoothflow.daemon.plist` (fixed port
  8791). Only offered when the daemon is bundled, i.e. release builds.
- **tmux:** the app starts the `smoothflow` tmux server itself
  (`tmux -L smoothflow`) and kills it on quit — see the matrix for why.
- `SMOOTHFLOW_DAEMON_ADDR` / Settings ▸ Daemon override the address for the
  mock server. `~/.smooth/daemon.addr` is deliberately **not** consulted: it
  advertises whichever daemon started last, terminal ones included.
- `SMOOTHFLOW_DAEMON_BIN` / Settings ▸ Daemon ("launch this binary") points a
  dev build at an engine built elsewhere (it wins over bundled → `~/.cargo/bin`
  → `PATH`). This is how the integration below was run.
- The child is spawned through a one-line `sh` supervisor that exits with the
  app: macOS has no parent-death signal, and an app crash used to leave the
  daemon (and its supervision loop) running — seven such orphans were found
  after one day of shell development. The supervisor records the daemon's pid
  in `~/.smooth/smoothflow-daemon.pid` (`$SMOOTHFLOW_DAEMON_PIDFILE`).

### Quit (th-6198bf)

Every quit sender — ⌘Q, the app and status-item menus, AppleScript `quit`,
`NSRunningApplication.terminate()` (what the release lane uses to install over
a running copy) — arrives as `NSApplication.terminate(_:)`, and
`applicationShouldTerminate` takes the daemon down **before** answering
`.terminateNow`: save the layout, disconnect, stop the child daemon, kill the
app-owned tmux server. That kill reaches tmux rows only. Since ADR-014, the
default `pty` sessions are `setsid` hosts that outlive the quit, and the next
launch re-adopts them. It never answers `.terminateLater` (nothing to forget to reply to) or
`.terminateCancel` (quit means quit); `applicationWillTerminate` runs the same
idempotent shutdown for the paths that skip the delegate question.

The stop is **bounded**. It used to be `terminate()` + `waitUntilExit()` on the
main thread, which blocks for exactly as long as the child tree takes to die —
and a daemon that ignores SIGTERM never does, so the Quit Apple event was
handled, `applicationWillTerminate` ran, and the app simply never exited (the
0.2.0 symptom: "quit did nothing, had to kill the pid"). Now the supervisor
itself escalates — TERM the daemon, wait up to 3 s, SIGKILL it — and the app
waits at most 5 s for the supervisor before SIGKILLing the supervisor and the
pid it recorded. Reproduced and pinned with a `trap '' TERM` daemon: quit
completes in ~4 s instead of never; a TERM-honoring daemon is gone in ~1 s.

### What the child daemon is started with

| env                          | value                                  | why                                                                                 |
| ---------------------------- | -------------------------------------- | ----------------------------------------------------------------------------------- |
| `SMOOTH_FLOW_TMUX_SOCKET`    | `smoothflow`                           | agents run under the **app-owned** tmux server (the TCC story below)                |
| `SMOOTH_LOCAL_TOKEN`         | `~/.smooth/operator-token` or new      | every `/api/flow/*` route but `/hooks` is token-gated; app and child agree          |
| `SMOOTH_OPERATOR_DB`         | `~/.smooth/smoothflow-operator.db`     | never share Big Smooth's operator store                                             |
| `SMOOTH_FLOW_DB`             | `~/.smooth/smoothflow-flow.db`         | a second daemon on the same `flow.db` marks our rows "process vanished" (th-4f7866) |
| `SMOOTH_ALLOW_SECOND_DAEMON` | `1`                                    | Big Smooth may be running; we are a separate product on our own port                |
| `SMOOTH_TAILSCALE_SERVE`     | `0`                                    | Big Smooth owns the tailnet port; phones get their own share (`tailscale.phones`)   |
| `SMOOTH_RELAY_DEVICE_ID`     | `~/.smooth/smoothflow-relay-device-id` | its OWN relay identity — Big Smooth's is `~/.smooth/relay-device-id` (th-a1bb12)    |
| `SMOOTH_RELAY_LABEL`         | `<host> · SmoothFlow`                  | what a phone's device list calls this daemon                                        |
| `SMOOTH_RELAY_KIND`          | `flow`                                 | relay presence kind: SmoothFlow phones prefer it, Big Smooth phones skip it         |

The token rides as `?token=` on the WebSocket and `X-Smooth-Token` on HTTP.

### Two daemons, one machine

Big Smooth (`th up` / the Big Smooth app) and the SmoothFlow child are two
`smooth-daemon` processes on one Mac. They must not share anything that names
a machine-wide singleton. Every isolation knob, and what went wrong before it:

| Resource        | Big Smooth                                 | SmoothFlow child                                                                                               | Without it                                                                                                            |
| --------------- | ------------------------------------------ | -------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| HTTP/WS port    | `:8899` app / `:4400` `th up`              | a free port per launch (`--addr 127.0.0.1:0`-style pick in `DaemonManager`)                                    | bind failure                                                                                                          |
| single-instance | `~/.smooth/daemon.lock`                    | `SMOOTH_ALLOW_SECOND_DAEMON=1`                                                                                 | the child refuses to start                                                                                            |
| operator store  | `~/.smooth/operator-storage.db`            | `SMOOTH_OPERATOR_DB=~/.smooth/smoothflow-operator.db`                                                          | shared conversations + SQLite lock fights (th-2c8c1f)                                                                 |
| flow store      | `~/.smooth/flow.db`                        | `SMOOTH_FLOW_DB=~/.smooth/smoothflow-flow.db`                                                                  | Big Smooth supervised our rows on its socket → "process vanished" (th-4f7866)                                         |
| tmux server     | `tmux -L smooth-flow`                      | `SMOOTH_FLOW_TMUX_SOCKET=smoothflow` (the app-owned server, TCC)                                               | panes attributed to the wrong process                                                                                 |
| tailnet         | `tailscale serve` → `:443`                 | `SMOOTH_TAILSCALE_SERVE=0`                                                                                     | the child re-pointed the tailnet port at itself                                                                       |
| `daemon.addr`   | written                                    | not written (a `SMOOTH_ALLOW_SECOND_DAEMON` instance never advertises, #546)                                   | `th flow` and clients discovered the child instead of Big Smooth (th-3e6b1b)                                          |
| relay identity  | `~/.smooth/relay-device-id`, `kind=daemon` | `SMOOTH_RELAY_DEVICE_ID` from `~/.smooth/smoothflow-relay-device-id`, `kind=flow`, label `<host> · SmoothFlow` | both dialed `relay.smoo.ai` as ONE device; presence flapped and phones landed on whichever connected last (th-a1bb12) |

The relay id is minted once by the app (`RelayIdentity.load`, mode 600, same
`daemon-<12 hex>` shape the daemon mints for itself) and passed down on every
launch, so the pairing QR and the phone's remembered daemon stay stable across
app restarts. The daemon side also holds an advisory lock per device id
(`~/.smooth/relay-locks/<device>.lock`): a second local daemon that resolves
the same id — say `th up` next to the Big Smooth app — logs an error and stays
off the relay until the first exits, rather than racing it. Phones: the relay
(`rust/relay-ws`, SMOODEV-3142) accepts `kind=flow`; SmoothFlow mobile lists
`flow` and `daemon` peers and auto-picks a lone `flow` one, Big Smooth mobile
keeps listing `daemon` peers only.

**The relay link follows the Smoo session, not just the socket (th-37c286).**
The app spawns its child daemon at launch whether or not you are signed in, and
a daemon that booted before sign-in used to sit on a socket the relay never
registered as a peer: phones' `list_peers` came back empty, identical to "Mac
offline", until a daemon restart. Now `relay.rs` watches the credentials file
(every 5s) and the relay's `{"type":"connected"}` auth ack, with the rules as
pure functions in `crates/smooth-daemon/src/relay_status.rs`:

| Credentials / socket                      | The link does                                       | `relay.state`                    |
| ----------------------------------------- | --------------------------------------------------- | -------------------------------- |
| no session                                | dials nothing                                       | `signed_out`                     |
| session on disk, expired past renewal     | dials nothing                                       | `session_expired`                |
| a session appears (login, heartbeat)      | dials at once, no retry timer                       | `connecting` → `authenticating`  |
| socket open, no ack within 15s            | logs `CONNECTED BUT UNAUTHENTICATED`, re-dials      | `unauthenticated` (never online) |
| ack received                              | registered as a peer                                | `online`                         |
| token rotates before the ack              | re-dials with the new token                         | `authenticating`                 |
| token rotates after the ack               | keeps the socket (the relay checks at connect only) | `online`                         |
| a different user signs in                 | re-dials as that user                               | `authenticating`                 |
| logout, or expiry the heartbeat can't fix | closes the socket                                   | `signed_out` / `session_expired` |

`GET /api/flow/pairings` carries it as `relay: {state, detail, since}`, and
Settings ▸ Phones shows it (re-read every 5s while the pane is open), so
"signed out", "up but not authenticated" and "unreachable" read as three
different things.

### TCC matrix (measured 2026-09-07, macOS 26.4, Developer-ID-signed ad-hoc-equivalent build)

Probe: `scripts/tcc-probe.sh` — prints the responsible pid
(`responsibility_get_pid_responsible_for_pid`, `scripts/responsible.c`; root-free
unlike `launchctl procinfo`), an FDA read (`open()` on TCC.db — `stat()` is not
gated), and `smooth-daemon tcc calendar`.

| Permission            | Who asks                                                                   | Who inherits                                     | How verified                                                                                                                                                        |
| --------------------- | -------------------------------------------------------------------------- | ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Notifications         | app (`UNUserNotificationCenter.requestAuthorization`)                      | n/a — only the app posts                         | `Permissions.refresh()` reads `getNotificationSettings`                                                                                                             |
| Calendar              | app main executable (`EKEventStore.requestFullAccessToEvents`)             | daemon, tmux server, every pane, grandchild tmux | prompt appears (screenshot below); pane in app's tmux: `calendar: granted`, `ical calendars` lists calendars; terminal shell: `not-determined`                      |
| Reminders             | app (`requestFullAccessToReminders`)                                       | same as Calendar                                 | same code path; `smooth-daemon tcc reminders`                                                                                                                       |
| Full Disk Access      | nobody can prompt — Settings pane deep link + re-probe on activate         | daemon, tmux, panes                              | pane in app's tmux: `fda=denied` while the same probe from the terminal (cmux has FDA) is `granted` — attribution follows the app, not the user                     |
| Automation (Messages) | **Allow Messages** opens Messages if needed, then asks off the main thread | children                                         | `AEDeterminePermissionToAutomateTarget`: `askUserIfNeeded: true` asks, `false` only reads. It answers only while Messages is open, so the last answer is remembered |

**The card.** For Use Mac apps, See the screen and Full Disk Access, the button opens the right list
in System Settings with a small card under the window (`PermissionCard.swift`). It holds the icon of
the app to add, to drag into the list. It follows the window and closes when the permission is on or
Settings is closed. From macOS 27.3 on, only the Accessibility list is assumed to take a dropped app;
for the others the card says to use the switch or **+**.

Only **SmoothFlow Guard** needs Use Mac apps and See the screen. If the plain SmoothFlow is allowed
too, Settings says to switch it off, because everything it starts inherits it.

**Attribution findings (the question the lane was asked):**

| Process                                                                    | Responsible pid                   | Notes                                                                                                                                      |
| -------------------------------------------------------------------------- | --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| SmoothFlow launched via `open`                                             | itself                            | launched from a shell instead: responsible = the terminal, FDA/Automation read as _granted_ — a false reading. Always test through `open`. |
| `smooth-daemon` child of the app                                           | the app                           |                                                                                                                                            |
| `tmux -L smoothflow` server started by the app (daemonizes, ppid 1)        | **the app**                       | daemonizing does not break attribution                                                                                                     |
| pane inside that server                                                    | the app                           | `calendar: granted` after the app's grant                                                                                                  |
| tmux server started _from inside_ that pane (models daemon → tmux → agent) | **the app**                       | any depth inherits while the app lives                                                                                                     |
| the same servers **after the app quits**                                   | **themselves** (`bash`, `tmux`)   | attribution is lost the moment the responsible app exits; what an orphan then gets depends on its own binary's TCC rows — unpredictable    |
| relaunched app adopting the surviving server                               | still the old server → **itself** | adoption does not re-attribute                                                                                                             |

So: **a daemon restart is fine (the app is still the responsible process), an
app quit is not.** SmoothFlow kills its `smoothflow` tmux server on quit and
recreates it on launch (`DaemonManager.startTmuxServer` does `kill-server` first),
and the engine resumes agents with `--resume` — quitting the console is a
fleet restart by design, never a fleet with unattributed processes. Lane A's
engine must launch agents under `tmux -L smoothflow` (the app-owned server)
for this to hold — filed as a follow-up pearl.

![settings](assets/smoothflow/settings.png)

### Two build traps that silently kill every prompt

Both were hit while measuring the matrix, both produce `granted=false`, no
error, status `notDetermined`, nothing in tccd's log:

1. **xcodegen's `info:` and `entitlements:` keys regenerate those files** as
   near-empty plists. `project.yml` therefore points at them with plain
   `INFOPLIST_FILE` / `CODE_SIGN_ENTITLEMENTS` build settings and the files
   are hand-maintained. `build-release.sh` greps both back out of the signed
   app and fails the build if either is missing.
2. **Hardened runtime without `com.apple.security.personal-information.calendars`**
   (same for `.reminders`) — known from Big Smooth (th-36da65), still true.

## Integration with the real engine (2026-09-08)

Run against `smooth-daemon` built from lane A's branch (`th-7f0af3-flow-engine`),
launched by the app via `SMOOTHFLOW_DAEMON_BIN`. Everything below was driven
through the app (keystrokes into the ghostty surface, ⌘⌥R, ⌘⌥Y, the steer
bar) and cross-checked with `th flow ls/snapshot` against the same daemon.

| Path                                                  | Result                                                                         |
| ----------------------------------------------------- | ------------------------------------------------------------------------------ |
| `flow.hello` → sidebar                                | fleet listed, first **live** session focused                                   |
| shell session: attach → output → typed input → output | `echo ROUNDTRIP-42` round-trips through the surface                            |
| window resize → `flow.resize`                         | `tput cols; tput lines` follows the window (124×43 → 92×39)                    |
| claude session (`reply with the word ok`)             | starting → working → idle from hooks; steer bar sends `flow.send`, reply lands |
| `flow.kill{resume:true}` (⌘⌥R)                        | relaunched as `claude --resume <id>`, surface re-attaches under the new pid    |
| `PermissionRequest` hook → inbox card → ⌘⌥Y           | the long-polled hook returns `decision.behavior = allow`; session → working    |
| `flow.snapshot` / `GET …/handoff`                     | pane text and the pearl rail (branch, HEAD, dirty count, resumable session id) |

What did not match the mock, all fixed on the shell side:

- **Text frames only.** The engine's WS loop reads `Message::Text`; the shell
  sent binary and every frame was silently skipped.
- **Token.** The engine gates every flow route (additive to v0). The shell
  now resolves the same token the daemon provisions.
- **Ghostty actions off the main thread.** The real engine's first attach is a
  full redraw; ghostty then raises actions from its renderer thread and
  `MainActor.assumeIsolated` trapped (crash on first attach). Off-main actions
  are copied and hopped to main.
- **Resize never reached the engine.** `ghostty_surface_size` still reports the
  old grid right after `ghostty_surface_set_size`; the grid is re-read shortly
  after and only real changes become `flow.resize`.
- **Re-attach.** After a reconnect (`flow.hello`) or a relaunch (a `flow.session`
  with a new pid) the engine has no attachment for us; surfaces re-attach.
  Done/dead rows are never attached (the engine refuses, and it was the first
  thing the app focused).
- **`flow.error.ref`** may be any JSON, not just an int.

Engine-side findings filed as pearls (not patched here): th-f4073b
(`handoff.dirty[0]` loses its first character), th-3e6b1b (a second daemon
overwrites `~/.smooth/daemon.addr`), th-4f7866 (a daemon supervises rows on a
socket it does not own → "process vanished").

Additive frames the shell already decodes for the engine follow-up:
`flow.event {id, event_id, at, kind, text}` (the **activity** tab, ⌘⌥4 — amber
only on the kinds that mean "needs you"), `flow.handoff {id, …GET body}` (pushed
pearl rail), and the client sends `flow.hello {client:"smoothflow", version}`
on connect.

| Claude session, steered from the bar           | Inbox card from a real `PermissionRequest` hook |
| ---------------------------------------------- | ----------------------------------------------- |
| ![claude](assets/smoothflow/engine-claude.png) | ![inbox](assets/smoothflow/engine-inbox.png)    |

![shell](assets/smoothflow/engine-shell.png)

### Harness kinds through the app (2026-09-08, engine @72c995eb)

`flow.new` with `prompt: "reply with the word ok"` for each kind, then steer,
then `flow.kill{resume:true}`. The daemon's `PATH` came from the app, which
does **not** contain cmux's CLI shim directory, so `claude` resolved to the
real binary; a daemon started from a cmux terminal would not (th-5c5457).

| kind     | launched?                                                                                                                                                                                                                                 | state source                                                                                   | steer        | kill + resume                                                                                    |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------ | ------------------------------------------------------------------------------------------------ |
| claude   | yes — engine default `claude --session-id <uuid> <prompt>`, real `~/.local/bin/claude`                                                                                                                                                    | hooks: starting → working → idle in ~5 s                                                       | yes          | yes — `claude --resume <id>`, same transcript, surface re-attaches                               |
| opencode | **not with the engine default**: `opencode "<prompt>"` treats the prompt as the `[project]` positional, exits 0, and is reported `done` (th-b423aa). Yes with explicit argv `~/.opencode/bin/opencode --prompt "<prompt>"` — replied `ok` | none — no hooks and the scraper only knows Claude's pane, so it sits at `starting` (th-069c9e) | yes (`pong`) | relaunch of the original argv = a **fresh** opencode session (no `-s <id>`); surface re-attaches |
| codex    | **no** — there is no codex CLI on this machine (only cmux's shim, and only inside cmux's PATH): exit 127, three resume attempts, then `dead` · `crashed`                                                                                  | —                                                                                              | —            | —                                                                                                |

| Claude                                       | OpenCode (explicit argv)                         | Codex (no CLI installed)                   |
| -------------------------------------------- | ------------------------------------------------ | ------------------------------------------ |
| ![claude](assets/smoothflow/kind-claude.png) | ![opencode](assets/smoothflow/kind-opencode.png) | ![codex](assets/smoothflow/kind-codex.png) |

Shell-side fix from this pass: a done/dead row's surface no longer sends
`flow.input`/`flow.resize` (the engine answered "not running" for each and it
landed in the rail).

### TCC probe from a pane the real engine created

`scripts/tcc-probe.sh` run inside `fs-…`, a shell session the engine launched
on the app-owned `tmux -L smoothflow` server:

```
engine-pane  pid=69299  ppid=60248  responsible=58932(SmoothFlow)  fda=denied  calendar=calendar: granted
terminal     pid=69721  ppid=65831  responsible=1385(cmux)         fda=granted calendar=calendar: not-determined
```

The Calendar prompt appeared **for SmoothFlow** the moment the probe ran
`smooth-daemon tcc calendar` in that pane (the ad-hoc signature changes per
build, so a rebuilt Debug app is asked again); after Allow the pane reads
`granted`, while the same probe from the terminal is `not-determined` and reads
FDA the other way round. Attribution follows the app through the real
engine's daemon → tmux → pane chain, exactly as the matrix predicted.

## Terminals beside agents

A split in a project's or agent's tab puts a terminal beside the focused agent, in that agent's
folder. It belongs to the agent: it stands under it in the sidebar, is shown with it when the agent
has the tab to itself, and comes back when the agent is opened again, also after a relaunch
(`AppController.children`, `SurfaceTab.sync`). When the agent ends, its terminals run on and move to
the terminals at the bottom of the sidebar.

## Pasting pictures and files

⌘V pastes text as before. A picture with no text is saved as a PNG in the app's temporary folder
(readable only by you, cleared by macOS) and its path is pasted, which coding agents turn into an
attachment. Copied files paste their paths. In a terminal on another computer both only beep,
because that computer can't open the file (`TerminalPaste.swift`). Files and pictures dropped on a
terminal do the same, also from apps that write the file only when it is dropped (Photos, Mail).

## Terminal font (th-bcd819)

The panes use **JetBrainsMono Nerd Font** (OFL, four faces in
`Resources/Fonts`, ~10 MB), registered for the process at launch with
`CTFontManagerRegisterFontsForURL(.process)` — nothing is installed for the
user. libghostty already compiled in JetBrains Mono + a Symbols Nerd Font
fallback, which is why starship glyphs rendered before; now the font is named,
picked, and the same face carries the app's own monospace text (`Theme.mono`:
pearl rail, activity, paths, sheets), so chrome and panes match.

Precedence, highest first (`TerminalFont.overrides`):

1. **Settings ▸ Terminal** — family (bundled first, then every installed
   fixed-pitch family), size, ligatures. Saved to UserDefaults and applied live
   to every open surface through `ghostty_app_update_config`.
2. **The user's Ghostty config** — a `font-family` / `font-size` in
   `~/.config/ghostty/config` (or the Application Support config) is left alone.
   `config-file` includes are not followed.
3. **The bundled default** at 13 pt.

Ghostty treats `font-family` as a list (a repeat adds a fallback), so the
overrides clear each key (`font-family =`) before setting it. Ligatures off
becomes `font-feature = -calt/-liga/-dlig`.

### The 0.2.1 blank-prompt bug was tmux, not fonts

Brent's starship prompt rendered `_` for `❯` and blanks for the branch / cloud
icons in the shipped 0.2.1 while Ghostty.app drew them. The release binary's
embedded Symbols Nerd Font was fine (an isolated 0.2.1 copy fed the same
glyphs through the mock rendered every one). The cause: a Finder-launched app
has **no `LANG`**, the child daemon inherits that, and **tmux treats a client
without a UTF-8 locale as a non-UTF-8 terminal and draws `_` for every
non-ASCII cell** — the daemon's `tmux attach` is exactly such a client, and its
bytes are what the pane shows. (A dev build launched from a terminal inherited
`LANG`, which is why it never showed.) Two fixes: the engine passes `-u` to
every tmux client (`smooth-flow/src/tmux.rs`), and the app gives the child
`LANG` / `LC_CTYPE` (`DaemonManager.utf8Locale`, the user's locale when
`/usr/share/locale` knows it, else `en_US.UTF-8`) so agents' shells speak UTF-8
too. `GlyphUITests` runs the engine with no locale and asserts the streamed
`flow.output` carries `❯ \u{e0a0} ☁` intact.

The **theme** not applying was separate and older: `theme = …` resolves under
libghostty's resources dir, which Ghostty.app sets for itself and SmoothFlow
never did. The bundle now carries `Contents/Resources/ghostty/themes` (Ghostty
1.3.1's set, MIT) and `GhosttyRuntime` exports `GHOSTTY_RESOURCES_DIR` before
`ghostty_init` (an explicit env value is respected; an installed Ghostty.app's
dir is the fallback).

![terminal font](assets/smoothflow/terminal-font.png)

## Attention → notifications

`AttentionNotifier.notification(for:settings:)` is a pure map from a session
to a notification (or nil). Every reason — permission, question, usage limit
(with resume time), crashed, held, finished — has its own toggle in
Settings ▸ Attention (`NotifySettings`, UserDefaults). The notification's
`userInfo` carries the session id and request id; clicking it focuses the
session, and permission notifications carry Allow / Deny actions that send
`flow.approve` straight from Notification Center. One live notification per
session (identifier `session:<id>`), cleared when the session is focused.

![inbox](assets/smoothflow/inbox.png)

### Closing a session out (th-883ce9, th-fe75ca)

Close-out is the shell side of `flow.close`
([SmoothFlow.md](SmoothFlow.md#flow.close)), reachable from three places:

| Where                                      | Applies to                            |
| ------------------------------------------ | ------------------------------------- |
| Sidebar row ▸ right-click ▸ **Close Out…** | any session, running included         |
| **Session ▸ Close Out…** (⌘⌥W by default)  | the focused session, running included |
| Inbox ▸ finished card ▸ **Close…**         | a finished session (where it started) |

The menu item is `FlowAction.closeOut`, so its chord is rebindable in
Settings ▸ Keyboard like every other action (th-27baa4).

Until th-fe75ca only the last one existed, so the answer to "close this
session" was _finish it first_ — which is not an answer for the sessions you
actually want to stop. A live row closes the same way: the engine kills it
before anything else, and the sheet says so before you confirm
(_"still running — closing kills it first"_), with the button reading **Kill
and close** instead of **Close session**.

It never fires blind. `SessionClose.decide(session:handoff:)` — a pure function
over the session and its `Handoff` packet, unit-tested apart from any AppKit
presentation — produces every toggle, default and line of copy the sheet shows,
each action named with its target AND with what it destroys: _close pearl
`<id>` · `<pearl title>`_ (on when the row has a pearl), _remove worktree
`<path>` / and delete branch `<branch>`_ (on when the row lives in its own
worktree — the main checkout, and a projectless shell row, are never offered),
plus the live dirty-file count when there is one. The rule is stated up front:
a dirty or unmerged worktree is refused with nothing touched.

**Merged state is deliberately not precomputed.** The engine reveals it at the
only moment it matters, by refusing the close; a flag cached in the shell would
be a second source of truth that can disagree at the instant of the close. For
the same reason force is never a checkbox you can arm beforehand — it appears
only after the refusal has been read.

The frame carries a client `seq`; the engine echoes it as `flow.error.ref`, so
a refusal lands on **that card** in the engine's words with **Force close**
(resends with `force`) and **Keep it**. A close started where there is no card
— the sidebar menu, the Session menu — gets the same offer as its own sheet
instead of vanishing into the rail. Success is just `flow.session.removed`: the
card and the sidebar row go. The mock (`mock/server.mjs`) refuses `fs-3034dddd`
until forced, so the XCUITests cover the refusal from both entry points without
a real worktree.

## Center tabs: what each session gets (th-68d10a)

Terminal, Diff, PR and Activity are always in the strip. A tab the focused
session can't use is **disabled with a tooltip saying why**, never hidden: a
tab that appears and vanishes on conditions you can't see is its own friction.
The rule is `CenterTabGate` (`Sources/UI/CenterTabGate.swift`), a pure
function over the session row, its handoff packet and the harness list:

| Tab      | Available when                                   | Otherwise                                                     |
| -------- | ------------------------------------------------ | ------------------------------------------------------------- |
| Terminal | always                                           | —                                                             |
| Diff     | the session is in a git repo (packet has `head`) | disabled: "Not in a git repository"                           |
| PR       | a repo **and** a branch (not detached)           | disabled; with no PR yet it shows "No PR for this branch yet" |
| Activity | the harness's `state.source` is `hooks`/`native` | `scrape` → a thin view (supervision only); a shell → disabled |

Diff and PR follow the worktree, not the session kind: a shell in a worktree
gets both, and a shell in the main checkout still gets Diff (uncommitted work on
`main` is worth seeing) and PR's empty state. Until the packet loads, a branch
on the session row stands in for "is a repo", so a worktree session doesn't
start greyed out and flicker on. The Diff tab shows `git status --short` and the
working tree against the merge base with the default branch (`origin/HEAD`,
then `origin/main`, `origin/master`, `main`, `master`), so a branch's whole
change shows, not just what's uncommitted. A chord (⌘⌥2) or the inbox's "Review
diff" asking for a tab the session can't use lands on the terminal.

## Remote sessions in the app (SMOODEV-4269)

The New Shell in Directory… and New Session sheets have an optional
SSH host field, with recent hosts and a directory on that machine. Entering a
host hides the local directory and pearl fields, and the sheet says what happens
to the session when the connection goes (`RemoteTarget.survivalNote`). A bad host
disables Start with the reason (`RemoteTarget.problem`, which mirrors the
engine's check). The fleet row shows the host with the same note as its tooltip.
Its menu says Reconnect instead of Kill & Resume, and a finished remote row offers
New Shell on that host. An agent whose connection dropped gets a Resume card in
the Inbox (`restorable`), and reads `resume?` rather than `approve`. Diff and PR
are disabled through the existing gate: a remote row has no branch and no head.
Engine design and the survival table:
[SmoothFlow.md § Remote sessions](SmoothFlow.md#remote-sessions).

## Keyboard

Every shortcut is user-configurable — the table below is the shipped default,
not a contract. Settings ▸ Keyboard (⌘,) and
`~/.smooth/smoothflow/keybindings.toml` are the same store; the whole model,
the file format and the two default changes th-27baa4 made are documented in
[SmoothFlow-Keybindings.md](../Engineering/SmoothFlow-Keybindings.md).

SmoothFlow starts like a terminal (SMOODEV-4111): **⌘N opens a plain shell
at once**, in a new tab, with no sheet, and **⌘⇧ + an arrow splits** the
focused pane that way with a **new shell**. Both open in the focused pane's
**current** directory, which the engine reads live from tmux
(`#{pane_current_path}`, via `flow.new`'s `cwd_of`), so a `cd` inside the
pane carries over and the session's launch worktree is only the fallback.
With nothing focused, ⌘N uses the last directory you opened (remembered in
UserDefaults, `lastShellDirectory`), then `$HOME`. The dialog with every option of
an agent session is Session ▸ New Agent Session… or the arrow half of the sidebar's **+**
split button (which also has New Shell in Directory…). App
chords beat Ghostty's own bindings (its ⌘⇧↑/↓ is `jump_to_prompt`): menu key
equivalents are matched before the surface's `keyDown`, and `keyDown` hands
any app chord that still reaches it back to the app
(`TerminalSurfaceView.appShortcut`).

| Keys                  | Action                                                         |
| --------------------- | -------------------------------------------------------------- |
| ⌘N                    | new shell, in a new tab, at the focused pane's directory       |
| ⌃⌘N                   | start something new                                            |
| ⌘0                    | overview of your projects                                      |
| ⌥⌘0                   | every pearl, in 3D                                             |
| ⌘I                    | inbox                                                          |
| ⌘↩ / ⌘⌥↩              | steer focused / steer all working                              |
| ⌘1…9                  | focus session N                                                |
| ⌘⌥Y / ⌘⌥N             | allow / deny the focused session's request                     |
| ⌘⌥R / ⌘⌥K             | kill & resume / kill                                           |
| ⌘⌥W                   | close out the focused session                                  |
| ⌘⌥1/2/3/4             | terminal / diff / PR / activity tab                            |
| ⌘T                    | new tab (a second view of the focused session)                 |
| ⌘W / ⌘⇧W              | close pane (tab, then window, collapse when empty) / close tab |
| ⌘⇧R                   | rename the tab (empty goes back to the automatic name)         |
| ⌘⇧[ / ⌘⇧]             | previous / next tab                                            |
| ⌘⇧→ / ⌘⇧← / ⌘⇧↑ / ⌘⇧↓ | split right / left / up / down, with a new shell at the cwd    |
| ⌘D / ⌘⇧D              | aliases of split right / split down                            |
| ⌘⌥←↑→↓                | move focus between panes                                       |
| ⌘⇧↩ / ⌘⌥=             | zoom pane / equalize panes                                     |
| ⌘⌃S / ⌘⌃P             | toggle sidebar / pearl rail                                    |

**Tab names** (SMOODEV-4127). Tab names work like cmux's:

- **Shell tabs** are named live by the engine: by the program running in
  them, else by their folder.
- **Agent tabs** keep their pearl id or title.
- **Names** start with what the work is. The pearl id and issue key are details: in
  the pane header, under the row in the sidebar, in the pearl rail and in the
  palette. Rename… is also in the context menu of a project or session. Renaming
  a project keeps the issue key its title starts with, because Jira sync finds
  the ticket by it.
- **Renaming.** ⌘⇧R (Tabs ▸ Rename Tab…) opens a small field over the tab, or
  over the pane header when the tab strip is hidden. Return renames, Esc
  cancels, and an empty name goes back to the automatic one.
- **Where the name lives.** It is stored on the session row (`flow.rename`,
  `title_pinned`), so the phones and `th flow ls` show it too. A name you gave
  is never replaced automatically.

The rules for picking a tab's title are §5 of the
[client spec](SmoothFlow-Client-Spec.md). The engine side is described in
[SmoothFlow.md § Shell names](SmoothFlow.md#shell-names).

**Fast ⌘N** (SMOODEV-4127). The app sends `flow.prewarm` for the directory
where the next ⌘N would open. It does this on connect, on focus change, and
when the focused terminal reports a new directory. The engine keeps a shell
waiting at a prompt there, so ⌘N shows a prompt in about 50–90 ms instead of
about 0.7 s. To read each stage of a real ⌘N in Console, run
`log stream --predicate 'subsystem == "ai.smoo.smoothflow" AND category == "latency"'`.
It shows the engine's answer, the surface being created and attached, and
the first output on screen.

## Agents in this Mac's apps (SMOODEV-4323)

`SmoothFlow Guard.app` (`Guard/`, in `Contents/Helpers`) reads and uses other apps
for `th computer` and the `computer_*` tools, asks you per app and shows a Stop
button. It is a separate app because agents inherit every permission SmoothFlow has
(the matrix above): measured with `scripts/responsible.c`, an app opened through
`NSWorkspace` is responsible for itself, a child is not. For the screen that is not enough:
macOS checks the **outermost** app a program lies in (`tccd` logs `Sub:{ai.smoo.smoothflow}`), so
SmoothFlow copies the Guard to `~/Library/Application Support/ai.smoo.smoothflow.guard/` and opens
that copy (`GuardLink.install`). Debug builds use the id `…guard.debug`, or macOS would tie a
person's permission to a test build. See
[Computer use](../Engineering/Computer-Use.md).

## Icon

`Resources/SmoothFlow.icns` (wired by `CFBundleIconFile`; the disc is 824 of
1024 px, Apple's icon grid) — the `th` mark riding three Smoo-gradient streams
(gold / orange / coral) inside the Smoo AI gradient band, on the Presence
ground. Masters: `Resources/macos-1024.svg` and `Resources/icon-source.svg`.
All three are rendered by `python3 scripts/gen-ring-icons.py --assets` (see
[Brand icons](../Engineering/Chrome-Extension.md#brand-icons)); don't edit them by hand.
`Resources/MenuBarTemplate.png` (+`@2x`) is the monochrome glyph the menu-bar
status item uses (`isTemplate = true`, so it follows the bar's appearance). The
status item is how you get the window back after closing it — the app keeps
running the fleet without one — and carries Open / Inbox / Check for Updates /
Settings / Quit.

## Release and OTA

**Version** lives in one place: `Info.plist` `CFBundleShortVersionString`, kept
equal to `CFBundleVersion` (Sparkle compares the latter, so it has to move on
every release). Bump with `scripts/bump-version.sh 0.2.1`; `build-release.sh`
refuses a mismatch. Big Smooth's desktop version is likewise manual and separate
from the root `package.json`/changeset version — `sync-versions.mjs` does not
touch either app.

**Build** — `scripts/build-release.sh`: xcodegen → Release `xcodebuild`
(Sparkle 2 resolved via SwiftPM, `project.yml` `packages:`) → bundle
`smooth-daemon` **and** `th` into `Contents/MacOS` (`SMOOTH_DAEMON_BIN` /
`SMOOTH_TH_BIN`, default `~/.cargo/bin`; `DaemonManager` puts that dir first on
the child's `PATH`) → codesign inside-out (the two binaries, then
Sparkle.framework's XPC services / Autoupdate / Updater.app / framework, then
the bundle with `entitlements.plist` + hardened runtime — never `--deep`) →
`dist/SmoothFlow-<version>-arm64.dmg` → `scripts/macos/notarize-and-staple.sh`.
The script greps the calendar entitlement, the usage strings, `SUPublicEDKey`
and the `.icns` back out of the signed app and fails if any is missing.

**OTA** — Sparkle 2 (`SPUStandardUpdaterController` in `AppDelegate`, checks
hourly + "Check for Updates…" in the app menu and the status item). `Info.plist`
carries `SUFeedURL = https://downloads.smoo.ai/smoothflow/appcast.xml` and
`SUPublicEDKey`. The app is not sandboxed, so no installer-launcher service or
XPC entitlements are needed; `disable-library-validation` is already on for
the bundled daemon.

**Sparkle key** — one EdDSA pair, generated with Sparkle's `generate_keys
--account SmoothFlow` (private half in the generating Mac's keychain, exported
with `-x`). The public key is `SUPublicEDKey`; the private key is the
`SMOOTHFLOW_SPARKLE_PRIVATE_KEY` GitHub Actions secret (set with `gh secret set
… --body "$(cat key)"` — command substitution strips the trailing newline,
which is what a byte-comparing consumer needs). Losing the private key means
shipping a new public key, which installed apps will refuse — so an installed
0.x can never update again and every user reinstalls. Keep the keychain copy.

**Cutting a release**

1. `apps/smoothflow/scripts/bump-version.sh <x.y.z>` + a changeset, merge to `main`.
2. `gh workflow run smoothflow-publish.yml --ref main` (or `-f tag=<ref>`).
   Manual dispatch, not on merge — same as `desktop-publish.yml`. The run:
   builds `smooth-daemon` + `th` (release, stale-binary guard th-76a353), runs
   `build-release.sh` with the Developer ID cert + notary key from the
   `desktop-publish.yml` secrets, verifies `spctl`, then runs the resolved
   package's own `generate_appcast` over `dist/` (signed with the secret) and
   `aws s3 sync`s to the Downloads bucket under `smoothflow/`:
   `SmoothFlow-<v>-arm64.dmg` (immutable), `appcast.xml` (no-cache) and the
   `latest-arm64.dmg` alias (no-cache).
3. Verify: `curl -s https://downloads.smoo.ai/smoothflow/appcast.xml | grep shortVersionString`.
   Installed apps offer it on the next hourly check. The run's last step also
   re-verifies the published artifact from the CDN (appcast entry, signature,
   both stapled tickets, no non-system dylibs).
4. **`apps/smoothflow/scripts/install-release.sh`** — always, every release.
   It unregisters every SmoothFlow bundle outside `/Applications` (each lane's
   debug build registers another one, and `open -a SmoothFlow` will happily
   launch one of those instead of the real app, so a release "verified" against
   the wrong bundle proves nothing), deletes stale `apps/smoothflow/build/` and
   `DerivedData/SmoothFlow-*` trees, then downloads the published DMG and
   installs it — **refusing** unless the app inside carries its own stapled
   ticket, verifies against `Developer ID Application: Smoo LLC (DTX9733844)`,
   reports `Notarized Developer ID`, and links system dylibs only. It re-runs
   those same checks against the installed copy afterwards. `--dry-run`
   reports without changing anything; pass a version to pin one.
   Never hand-install a release build — hand-installing is what skips the
   checks, and an unstapled build passes a casual look.

What the first two publishes (0.2.0 → 0.2.1, 2026-09-09, th-b4e4de) taught:

- **The appcast carries only the version just published.** `generate_appcast`
  runs over the run's own `dist/`, which holds one DMG, so each publish
  replaces the feed rather than appending to it. Sparkle only needs the newest
  item; older `SmoothFlow-<v>-arm64.dmg` objects stay in the bucket (the sync
  never deletes) but drop out of the feed.
- **The notarization ticket went on the DMG, not the app inside it** — and
  through 0.2.2 this note called that correct. It was not, and saying so here
  is part of why it shipped three times. `xcrun stapler validate` on the DMG
  passed; on `/Applications/SmoothFlow.app` it reported no ticket. A DMG's
  ticket and its app's ticket are separate tickets on separate artifacts, and
  **Sparkle installs the app**, so the DMG's ticket never reaches what the user
  ends up running. `spctl` still said `Notarized Developer ID` — but only by
  asking Apple over the network, so it looks fine at a desk on good wifi and
  stalls or fails offline, behind a captive portal, or when Apple's notary
  service is slow. Fixed in 0.2.3 (th-9c3f4e): `build-release.sh` notarizes and
  staples the **.app first**, builds the DMG from the already-stapled app, then
  staples the DMG as well, and the workflow `stapler validate`s both against the
  artifact **downloaded from the CDN**, not the in-workflow copy. `stapler`
  cannot staple a zip — only `.app`/`.dmg`/`.pkg` — so the app has to be
  stapled in place, before `hdiutil` copies it into the image.
- **The bundled daemon rewrites `~/.smooth/daemon.addr` on every launch** with
  its own random loopback port, clobbering the address Big Smooth advertised.
  The app never reads that file, but `th`-driven tooling on the same machine
  does; PR #546 stops the child from writing it. Until it lands, restore the
  file after running SmoothFlow.
- **Two daemons, two supervisors.** On a Mac running both apps there are two
  `smooth-daemon` children: Big Smooth's (the advertised one, typically `:8899`
  or `:8787`) and SmoothFlow's (a second instance, random port, not advertised).
  Each app supervises only the child it spawned. Big Smooth's side is
  described in [`desktop/README.md`](../../desktop/README.md) ("Daemon
  supervision", th-4b189c): exit → `~/Library/Logs/Big Smooth/daemon.log` +
  respawn with backoff, `/api/mode` probed every 30s, tray line + About box.
  The daemon's own tracing lands in `~/Library/Logs/Big Smooth/smooth-daemon.log`
  via `SMOOTH_LOG_FILE`; SmoothFlow's child can be given the same env var to
  get its own file. When "the daemon" looks dead, check which one — the port
  and the log folder tell them apart (see the two-daemons note in the Big Smooth
  desktop doc).
- **The OTA loop end to end:** Check for Updates… → "SmoothFlow 0.2.1 is now
  available—you have 0.2.0" → Install Update → the 48 MB DMG downloads and
  the EdDSA signature verifies → "Ready to Install / Install and Relaunch" →
  the app relaunches as 0.2.1 in a few seconds, `spctl` still accepts it, and
  `otool -L` on the bundled daemon still shows only system libraries. The
  whole thing took about a minute on marvin.
- `tell application "SmoothFlow" to quit` from AppleScript was ignored by a
  running 0.2.0; `kill <pid>` (or ⌘Q) is what actually stops it before an
  install-over.

The publish role (`OtaPublishRole`, smooai `infra/ci/github-oidc.ts`) grants
`smoothflow/*` next to `bigsmooth/*`; the CDN serves the whole bucket.
`.github/workflows/smoothflow-mac.yml` stays the ad-hoc compile + XCTest gate on
PRs touching `apps/smoothflow/**`.

## Testing

Three layers, all on PR via `smoothflow-mac.yml`: `SmoothFlowTests` (pure XCTests:
frame codec, store reducer, notifier, daemon address), `MockServerUITests`
(XCUITest against `mock/server.mjs`) and `RealEngineUITests` (XCUITest against
`flow_e2e_server` + `fake-claude` — the real router/supervisor, a scripted agent).
Launch contract, identifiers and how to run:
[SmoothFlow-Testing-macOS.md](../Engineering/SmoothFlow-Testing-macOS.md).

## Gaps (pearls filed from the main checkout)

- th-c7041a — closed: the engine launches agents under the app-owned
  `tmux -L smoothflow` server; `smooth-daemon operator --tmux-socket` is the
  contract and the app sets `SMOOTH_FLOW_TMUX_SOCKET`.
- th-2c8c1f — the child shared `operator-storage.db` with Big Smooth. Closed
  by `SMOOTH_OPERATOR_DB` (and `SMOOTH_FLOW_DB`) above.
- th-e126cc / th-883ce9 — closed on both sides: `flow.close {id, close_pearl,
remove_worktree, force}` (and `POST /api/flow/sessions/{id}/close`,
  `th flow close`) closes the pearl, removes the merged worktree + branch and
  drops the row — see [SmoothFlow.md](SmoothFlow.md#flow.close). The sidebar
  row's context menu, **Session ▸ Close Out…** and the finished card's
  **Close…** all send it (confirm sheet + force on refusal, below; th-fe75ca
  added the first two and the live-session path). "Merge"
  still opens the PR: merging is a review act, not something the shell does
  blind.
- th-6198bf — closed: AppleScript / `NSRunningApplication.terminate()` quit
  hung in `waitUntilExit()` on a child that did not exit on TERM. Quit is now
  bounded (supervisor TERM→KILL escalation + app-side backstop, see
  [Quit](#quit-th-6198bf)) and pinned by `QuitUITests`.

## Notifications

`AttentionNotifier` turns a session's attention into a notification, and `BoardNotification` does the same for what changes on the board: an agent that starts to wait, a new question from one that already waited, and a project that got finished. The first board after the start only sets the stage, because what it says is on screen already.

- An agent's question carries an answer field. The answer goes out as `POST /api/board/send`, like the one in the app; when that fails, a second notification says so and the text is kept in the app's answer field.
- A permission request of a project's agent can only be opened, because it has to be answered in the terminal.
- An agent without a terminal here may be a SmoothFlow session. While a session waits, its permission request isn't told a second time.
- A notification goes away by itself once the agent no longer waits.
- Settings ▸ Attention switches each kind off, for sessions and projects alike.
