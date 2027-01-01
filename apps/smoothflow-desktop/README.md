# SmoothFlow Desktop (Linux + Windows)

The SmoothFlow agent fleet console for Linux and Windows, with GPU-rendered
terminals, built on [GPUI](https://www.gpui.rs/) through
[`gpui-kit`](https://crates.io/crates/gpui-kit). Epic th-3e6020.

It implements the [SmoothFlow Client Spec](../../docs/Architecture/SmoothFlow-Client-Spec.md),
the same spec the Mac app (`apps/smoothflow`) and the phones follow. Its rules
come from `crates/smooth-flow-client`, whose conformance vectors every client
replays.

## Status

- **An installed copy brings its own daemon** and `th`, as the Mac app does. It
  starts the daemon, keeps it running, and the daemon ends with the app. The
  sessions live on, and the next start finds them. Its log is
  `~/.smooth/smoothflow-daemon.log`. With `$SMOOTH_FLOW_ADDR` set it uses that
  daemon instead. A build from source has no daemon beside it and only looks for
  one that runs.
- Connects to the flow engine the way every client does: `$SMOOTH_FLOW_ADDR` →
  `~/.smooth/flow.addr` → `~/.smooth/daemon.addr`, with the local token.
  It reconnects with backoff.
- **The board**, read from the daemon (`GET /api/board` and what is under it)
  every few seconds while the window is visible:
    - The **sidebar** is one flat list of projects and agents, newest first. A
      folder is only a label. Helpers are nested under who started them, and
      terminals opened beside an agent under that agent. Sessions nobody on the
      board owns come below, grouped by project, with a **New** menu.
    - The **overview** is where the app opens: questions that wait for you, with
      a field to answer each, then projects in progress, agents to resume and
      what was finished.
    - An **agent's page** is its terminal with a panel beside it: Chat to
      read and answer it without the terminal, its messages, task and documents. A **project's page** shows
      everybody's terminals at once, with Messages, Tasks, Team, Docs and Changes.
      Team changes who works on it and on which model.
    - **Start** takes what you want in a sentence, a folder and a team or
      template, and opens the agent it started. **Resume** opens a closed agent
      again where it stopped.
    - **Search** finds projects, agents, sessions and folders. A **folder's
      page** has its documents and what happened there.
    - Agents are labelled in words, such as "Claude Code, Opus 5.6".
      Only web links from the board are ever opened.
- **Pearls** (Ctrl+Alt+0) shows every pearl of this computer in 3D, as the Mac
  app does: You in the middle, each project a sphere of its own pearls, and the
  links between them. Drag to look, scroll or use WASD to fly, H to go home, and
  type to find one. **Open** goes to the project or agent that has a pearl, or
  shows what it is about, where an agent can be started on it. The rules are in
  `src/pearls/`, without the toolkit: `space.rs` gives everything its place (the
  same as on the Mac), `controller.rs` moves the camera, `sprite.rs` draws each
  kind of body once on the CPU, and `scene.rs` says what a frame consists of.
  GPUI has no 3D, so a frame is pictures, the far ones first, with the lines cut
  where something nearer hides them. It draws only while something moves.
- **Light and dark** follow the system, or what Settings says.
- **Tabs and splits** (spec §5): a tab strip (shown with two or more tabs) and
  a pane tree per tab. Split right/down/left/up, directional focus, zoom,
  equalize, New Tab, New Shell Here, previous/next tab, and Close Pane /
  Close Tab with the pane → tab → last scope (the last pane empties; the
  window never closes). Closing asks first only when a live, running session
  would lose its last view, offering Close or End Session with Cancel as the
  default. Clicking a fleet row shows that session in the focused pane.
- **Terminals**: each pane is a live PTY stream (`flow.attach` /
  `flow.output`) parsed by **libghostty-vt**, the same Ghostty the Mac, iOS
  and Android apps run, and drawn by GPUI (Vulkan on Linux, DirectX on
  Windows, Metal on macOS). Styled runs (bold, italic, underline, inverse,
  invisible), the 256-colour and truecolor palette on the Catppuccin theme,
  wide chars (two cells), combining marks and the alternate screen all come
  from Ghostty. The terminal's answers to the program's queries (DA, DSR,
  in-band size reports) go back to the session as `flow.input`. Cell metrics
  are measured from the font. The cursor is a block in the focused pane and
  hollow elsewhere. Each pane resizes with the layout.
- **One session in several panes**: a session has one PTY, so one size. It is
  attached at the **smallest** size of the panes showing it, per axis (tmux's
  `window-size smallest`). Every pane shows the whole screen, and larger panes
  have spare space at the right and bottom. Using the focused pane's size would
  clip the other panes and make the program redraw on every focus move.
- **New Session** (spec §6): a kind picker from `flow.hello` /
  `flow.harnesses` (hidden omitted, Shell last, not-installed disabled with its
  reason, degraded marked "needs setup" and still startable, with the fix to
  copy). The Directory field searches the repo index (`GET /api/flow/repos`)
  or takes a typed `~/…` or `/…` path, and picking re-runs inference
  (`GET /api/flow/infer`). There is an inferred-context box and an optional
  prompt. Start sends `flow.new`, and the new session opens in the focused pane
  (or a new tab when that pane is busy).
- **Close Out** (spec §7): `closeOut` (Ctrl+Alt+W) on the focused session,
  or a **middle-click on a fleet row** for that row's session. It always asks
  first, saying whether the session will be killed and which pearl,
  worktree and branch go, with Cancel as the default. Confirming sends
  `flow.close`, unforced. An engine refusal (a dirty or unmerged
  worktree) is shown verbatim in a dialog of its own and the row stays; only
  then is **Force close** offered (Keep it is the default), which resends the
  request with `force`.
- **Scrollback** (spec §10, Ghostty's rules): the wheel or trackpad scrolls
  libghostty-vt's history, unless the program tracks the mouse (it gets wheel
  reports) or is on the alternate screen (arrow keys). Shift+PageUp/PageDown/
  Home/End page and jump. Typing snaps back to the live screen; new output
  doesn't. A scrolled-back pane says how far back it is. A live session is a
  `tmux attach` client on the alternate screen, so there the wheel is arrow
  keys, as on the Mac. Faint text draws at
  half alpha and strikethrough as a line.
- **Selecting and copying**: drag, double-click for a word, triple-click for a
  line, Shift+click to extend. Ctrl+Shift+C copies and Ctrl+Shift+V pastes
  (Command on a Mac); a right click has both, and Select All. While a program
  tracks the mouse, hold Shift to select. Several lines are pasted as one paste
  when the program asks for that (bracketed paste).
- **Files and pictures** dropped on a terminal, and pictures pasted into it, go
  in as a path, which is how coding agents take them. A picture is saved in the
  system's temporary folder first, as PNG unless agents read its own format.
  This works only when the daemon runs on this computer; otherwise the app says
  so. A daemon in WSL gets `/mnt/c/…` paths.
- **Links**: Ctrl+click (Command on a Mac) opens a web or mail address or a
  file. What a terminal shows is not trusted: other kinds of address are
  refused, and a program is shown in its folder, not started.
- **Find** (Ctrl+Shift+F) looks through the screen and the history the pane
  has, newest first. A session under tmux keeps its history in tmux, so there it
  covers what is on the screen.
- **Input methods** work in every field and in the terminals, where the text
  being composed is shown at the cursor.
- **Menus**: a menu bar in the window on Linux and Windows, the system's own on
  a Mac. Every menu entry is an action of the keymap.
- **Diffs**: what an agent changed in its last turn, on its branch or since the
  last commit, unified or side by side, with syntax colours and the changed
  words marked. A comment on a line goes to the agent with the others as one
  review. Hunks can be staged, unstaged and, after a question, reverted. A hunk
  too large to show whole can't be reverted. Files marked as viewed fold.
- **Settings** (Ctrl+, or the gear): light or dark, the terminals' text size,
  asking before a pane closes, the daemon's address, the harnesses' order and
  which are offered (shared with every client), and the list of shortcuts.
- **Updates**: built and tested, but **switched off until there is a key to
  sign them with** (see [Updates](#updates)).
- **Approvals** (spec §7): when the focused session's attention is an
  approvable `permission` or `question` (it has a `request_id`), a bar shows
  the command or question with Allow and Deny (`flow.approve`).
- **Keymap** (spec §9): the Linux/Windows table (Ctrl+Shift primary, Ctrl+Alt
  for fleet actions, Alt+1–9 to focus a session), overridable by name in
  `~/.smooth/smoothflow/keybindings.toml` (the same file and names as the Mac).
  Settings lists all of them, with problems and conflicts. The file is read at
  startup.

The rules (pane trees, tabs and close scope, titles, picker rows,
approvability, keymap) come from `crates/smooth-flow-client`. This app's own
pure logic (layout math, the sheet, pasting, links, find, frames and HTTP) is
unit-tested. Everything the window does (engine events, New Session,
attach/resize, keystrokes, close/kill) lives in the toolkit-free
`app_core::Core` in the crate's library. The GPUI `Workspace` wraps it and
the views only draw.

What the app keeps between runs (panel, sidebar, whose terminal is whose, the
"Don't ask again" choice) is in `~/.smooth/smoothflow/desktop.json`.

The terminal font is the Mac app's JetBrainsMono Nerd Font, built in from
`apps/smoothflow/Resources/Fonts` (OFL).

Not yet: pearls in the general Search (the Pearls page has its own), and the
steer bar, inbox, PR and activity tabs of the older Mac design.

## Build

```bash
cd apps/smoothflow-desktop
cargo run            # needs a running flow engine (SmoothFlow's daemon or `th up`)
cargo test           # unit tests + the e2e below (needs tmux; builds smooth-daemon)
```

It's its own Cargo workspace, so GPUI never enters the main `th` build. The
first build also builds libghostty-vt (below), which takes a few minutes. On
Linux it needs the X11/Wayland/Vulkan/fontconfig/D-Bus/PipeWire development
packages; `.github/workflows/smoothflow-desktop.yml` lists them. On Windows the
flow engine runs natively, or in WSL2 for agents that live there.

## libghostty-vt

The terminal engine is libghostty-vt, Ghostty's VT parser and screen as a C
library, linked statically. Ghostty publishes no binaries, so the repo's
`scripts/ghostty-vt/build-ghostty-vt.sh` builds it from source, pinned by
the `ghostty-vt.lock` next to it (shared with the daemon's headless terminal,
`crates/smooth-flow-vt`): the manaflow-ai/ghostty commit (the same one
`apps/smoothflow/scripts/ghosttykit.lock` and the Android app pin) and the Zig
release (sha256-checked, fetched from community mirrors before ziglang.org).
It runs `zig build -Demit-lib-vt -Doptimize=ReleaseFast` for the Rust target
and installs the archive and headers into `.ghostty-vt/out/<rust-target>/`
(gitignored, along with the Zig toolchain, the ghostty checkout and Zig's
caches under `.ghostty-vt/`).

| Rust target                | Zig target            | Archive                 | Notes                                                                    |
| -------------------------- | --------------------- | ----------------------- | ------------------------------------------------------------------------ |
| `aarch64-apple-darwin`     | `aarch64-macos`       | `libghostty-vt.a`       | SIMD (simdutf, highway) bundled in the archive                           |
| `x86_64-apple-darwin`      | `x86_64-macos`        | `libghostty-vt.a`       | as above                                                                 |
| `x86_64-unknown-linux-gnu` | `x86_64-linux-gnu`    | `libghostty-vt.a`       | as above                                                                 |
| `x86_64-pc-windows-msvc`   | `x86_64-windows-msvc` | `ghostty-vt-static.lib` | `-Dsimd=false` (Windows bundles no SIMD deps); links `ntdll`, `kernel32` |

`build.rs` runs the script for the target being compiled (a no-op once its
stamp matches the lock and the script), links the archive, and compiles
`csrc/smoothflow_vt.c`. That small C bridge, the same shape as the Android
app's JNI bridge, owns the libghostty-vt terminal and render state and hands
Rust plain words: one snapshot array per frame and a reply buffer. Rust never
sees a libghostty struct, so there is no layout to get wrong.
`src/ghostty.rs` is the only module with `unsafe`: it declares the bridge's
functions and wraps the handle in `Vt` (freed on drop, `Send`, not `Sync`).
`src/terminal.rs` builds `TerminalModel` on it, so `Core` and the view never
see the backend.

Set `GHOSTTY_VT_DIR=<dir>` (with `include/` and `lib/`) to link a library you
built yourself and skip the script. `GHOSTTY_VT_WORK` moves `.ghostty-vt`.
On Windows the script runs under Git Bash; `GHOSTTY_VT_BASH` names another
bash. CI caches `.ghostty-vt/out` keyed on the lock and the script.

## Packages

`packaging/package.sh <folder with smoothflow> <folder with smooth-daemon and th> <out>`
makes what people install. CI (`.github/workflows/smoothflow-desktop.yml`)
builds both, installs them, runs `tests/installed.rs` on the installed copy,
removes it again, and keeps the packages as artifacts. It publishes nothing.

- **Windows** (10 1809 or later, x64): `SmoothFlow-<version>-windows-x86_64.exe`,
  made with [Inno Setup](https://jrsoftware.org/isinfo.php) 6. It installs for
  one person, without administrator rights. It isn't signed with a certificate,
  so Windows warns about an unknown publisher.
- **Linux** (x86_64, glibc of Ubuntu 24.04 or later):
  `SmoothFlow-<version>-linux-x86_64.tar.gz`. Unpack it and run `./install.sh`;
  `./install.sh --uninstall` removes it. It needs no root, and it says which
  library is missing when a program can't start. A tarball and not an AppImage:
  that needs FUSE and a tool downloaded while building.

Both put every version in a folder of its own (`src/install.rs` says why):
`%LOCALAPPDATA%\Programs\SmoothFlow` and `~/.local/share/smoothflow`. Removing
SmoothFlow leaves `~/.smooth` alone. On Windows end your sessions first: a
program that runs can't be deleted.

## Updates

The app asks `https://downloads.smoo.ai/smoothflow/desktop/latest.json` every six
hours, fetches a newer version for its system, and offers a restart. That file is
signed (Ed25519) and names each package with its size and SHA-256. The app checks
the signature before it reads the file, the package after the download, and the
package again right before it installs it. It takes nothing older than itself,
nothing from another address, and nothing without TLS. The tests in
`src/updates.rs` try each of those.

**There is no key, so updates are off**: `PUBLIC_KEY` in `src/updates.rs` is
`None`, the app makes no requests, and the window doesn't mention updates. To
switch them on:

1. Make a key and keep it safe: `openssl rand -base64 32`. Who has it can install
   programs on everybody's computer. Who loses it can't update anybody.
2. Save it as the repo secret `SMOOTHFLOW_DESKTOP_UPDATE_KEY`.
3. Put what `cargo run --example sign_update public` prints, with the key in
   `$SMOOTHFLOW_DESKTOP_UPDATE_KEY`, in `PUBLIC_KEY`, and remove the test
   `updates_are_off_until_there_is_a_key`.

For each version: raise `version` in `Cargo.toml`, run the workflow by hand on
`main`, upload the two packages to `smoothflow/desktop/<version>/`, and then the
artifact `latest.json` to `smoothflow/desktop/`. Copies from before step 3 never
update themselves.

To see an update in the window, build with `--features drive`, install that
package, and start it with `$SMOOTHFLOW_UPDATE_FEED` (an address on `127.0.0.1`)
and `$SMOOTHFLOW_UPDATE_KEY` (the public half of a throwaway key).

## Looking at the app without a screen

With `--features drive` (development only: a release build with it doesn't
compile, and the workflow looks for it in the program it packs) the app reads
lines from the file `$SMOOTHFLOW_DRIVE` and plays them in its own window:
`click x y`, `rclick x y`, `drag x y x2 y2`, `scroll x y n`, `key secondary-k`,
`type words`, `compose text`, `hold cmd`, `drop x y /file`, `size w h`, and `shot /path.png`, which draws the window's own
frame into a file. It needs no screen recording permission and never touches
the mouse, the keyboard, the clipboard or another window. `src/drive.rs` lists all of them.

`tests/fixtures/fake-th` stands in for `th board` with made-up projects: start a
daemon of your own with a scratch `$HOME` and `SMOOTH_TH_BIN=<path to it>`.

## End-to-end test

`tests/e2e.rs` runs the app's core against a **real `smooth-daemon`**
(th-032792). It never opens a window. It boots an isolated daemon with a
scratch `$HOME`, an ephemeral port, its own `tmux -L` socket, no relay and no
`tailscale serve`, so it never touches a daemon you have running. It then
discovers the daemon from that HOME's `flow.addr` and `operator-token`,
connects, gets `flow.hello`, and opens New Session (whose repo and inference
reads go to the daemon). It picks **Shell** with the arrow keys, presses
Enter, waits for the session to open in the focused pane and attach at 80x24,
and waits for live output. Then it types `echo smoothflow-e2e-$((N+1))`
through the key encoder and checks that the `TerminalModel` shows the
computed line. Finally it kills the session through the Kill confirmation.

`closing_out_a_shell_drops_it_from_the_fleet` closes out a live shell the way
a middle-click on its row does (`Core::close_out` with the row's id), through
the confirmation, and checks that the engine kills it and the row leaves the
fleet with no refusal.

`the_board_answers_opens_resumes_and_starts` runs the daemon with `fake-th`: it
answers a question, opens a project with everybody's terminals and types into
one, resumes a closed agent, and starts a new one in a folder.

```bash
cd apps/smoothflow-desktop
# Use a daemon you already built…
SMOOTHFLOW_E2E_DAEMON=/path/to/target/debug/smooth-daemon cargo test --test e2e
# …or let the test build it from the main workspace (cargo build -p
# smooai-smooth-daemon into $CARGO_TARGET_DIR, or <repo>/target when unset).
cargo test --test e2e
```

It needs tmux. Without tmux the test skips, unless `SMOOTH_E2E_STRICT=1`
(which CI sets), which turns the skip into a failure. The test is Unix only:
Windows has no native tmux. CI runs it on Linux and macOS in
`.github/workflows/smoothflow-desktop.yml`, which builds the daemon first and
passes it in through `SMOOTHFLOW_E2E_DAEMON`.

`a_shell_session_gets_a_live_terminal_from_a_finder_launched_daemon` runs the
daemon with `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, the PATH Big Smooth.app and
Finder start it with. That PATH caused "I created sessions and never got a
terminal" (th-9f6814, fixed in #707).

`a_session_that_cannot_launch_shows_why` points the daemon at a tmux that
doesn't exist. It checks that the session reaches the app as `dead` with
attention `launch_failed` and a detail naming the problem, that nothing is
left in `starting`, and that the pane shows `shell is dead: launch failed: …`
(`Core::pane_hint`) instead of a blank terminal.
