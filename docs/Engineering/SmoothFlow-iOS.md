# SmoothFlow for iPhone

Source: `apps/smoothflow-mobile`. `ios/` is the app (SwiftUI, iOS 18 and later),
`mock/` the server it is tested against. The Android app is in `android/`:
[SmoothFlow for Android](SmoothFlow-Android.md).

## How it connects

You pair the phone with a Mac once. After that it dials the Mac by itself, at the
Mac's own Tailscale address. There is no account and no server in between.

- **Pairing.** Open Settings, Phones on the Mac. The phone lists that Mac; tap it, check
  that both show the same number, and press Allow on the Mac. Or scan the code the Mac
  shows. Either way the phone ends up with a `smoothflow://pair?…` link that carries the
  Mac's address, and makes a key with the Mac that only the two of them have.
  A link opened outside the app (the camera app, a web page) shows the Mac's name and
  address first and does nothing until you tap Connect. Forgetting a Mac also forgets
  that it let this phone see its screen.
- **Every frame is encrypted** with that key (`FlowCrypto.swift`, `flow_e2e.rs` on the
  Mac's side). The key is in the phone's Keychain and never leaves the device. The app
  sends nothing readable to a Mac's address, and the Mac turns readable frames away.
- The Mac's address and the phone's own name are saved with the key as well. If the
  app's settings are lost, `FlowClient.findPairedMac` goes back to that Mac. A Keychain
  that can't be read yet (before the first unlock) never counts as "not paired".
- `MacSocket` is the WebSocket (`/api/flow/phone?device=<phone>`). It dials again by
  itself after a drop. `FlowClient` opens the encrypted channel on each connect.
- `MacFinder` looks for Macs: Bonjour on the same network, and a UDP packet over the
  tailnet. It accepts only `.ts.net` names that resolve inside the tailnet.
- Search, at the bottom of Home, looks through projects, agents, sessions and every
  pearl at once (`SearchView`; the pearl rules are `PearlFinder`, shared with the
  Mac app).
- Projects is one list, the newest first, whichever folder something is in
  (`Board.work` in `Board.swift`, nearly the same file in the Mac app): projects (epics)
  with their team, agents that work on something of their own, and folders worked in
  lately that have neither. The folder is only a label. `th board all` gives each an
  `active_at`: the last time an agent spoke or a pearl changed. What was quiet for 14
  days and has nobody on it is left out; All folders below the list still has it.
  Folders count wherever they are on the machine, with or without pearls. An agent
  carries its folder (`root`) and its harness's `session`, so one that has a session row
  already is not listed twice. An older Mac sends none of these: then the cards tell.
- An agent that another agent started is listed with it (`Helpers.swift`, shared by both
  apps): on the project its starter is on, or as a line below its starter. A helper with
  a project of its own stays there. `th spawn` records the starter when an agent runs
  it, and `th board all` sends it as `started_by`. Agents from before that stand alone.
- Agents that closed in the last 14 days stand in the same list with **Resume**, which
  opens the same conversation again (`flow.board` with `resume`, `th board resume`). The
  six newest are listed and the rest are under "Closed earlier". `th board all` sends
  them as `closed`, at most 30, and only those whose folder and recorded session are
  still there. A running agent's row has a button straight to its terminal.
- Sessions that ended over a day ago are folded into "Ended earlier". Nothing is deleted.
- Start asks what you want to work on, and the button names where it will happen: a
  folder worked in lately, a new one, or a repository to clone. One agent of your usual
  kind starts, or the one or the team picked under Change. Terminal opens a shell instead.
  A Mac without `begin` (its overview has no `usual`) gets a plain session, in a folder
  it already has
- Projects and their agents come over the same socket: `flow.board` asks the Mac what
  its `/api/board` would answer (`BoardStore`).
- An agent's Task and Docs need nothing from the agent. `th board show <agent>`
  reads its log for the list of steps it last wrote (Antigravity, Codex, and Claude
  Code where it keeps one) and the Markdown files it wrote, and shows the files as
  they are now. Files in temp folders, changesets and an agent's memory are left out.
  Each look reads on from where the last one stopped, which is kept in
  `~/.smooth/agent-sessions/work/`. OpenCode is read from its database
  (`crates/smooth-cli/src/agent_work.rs`).
- Every agent says what it runs on ("Claude Code, Opus 5.6"). The model is the one its
  log names for the last answer (`model` in `th board all`, read in `mail_roster.rs`),
  so it follows a switch. Before the first answer only the harness shows.
- An agent's Terminal tab uses the frames of a session's terminal, with
  `agent:<name>` as the session. It shows what `th board terminal <name>` does: the
  agent's own screen, or **Watching** for one that runs in another window on the Mac.
  What is typed there goes to it as a message, and a tap on **Continue here** moves
  its session into a terminal of our own (`crates/smooth-cli/src/watch.rs`).
- Below a live terminal is a line to write in (`TerminalWriter`), an iOS text field with
  autocorrect, suggestions and dictation. Return or the button sends the text as one
  paste and then Return. The terminal itself takes single keys, which can't be corrected
  afterwards. While the line is shown, a tap on the terminal types there. The key bar,
  Ctrl with a letter, and backspace in an empty line still go to the terminal. **Aa** turns
  the line on and off. It starts on for agents and off for shells, and the phone
  remembers both.

### Photos and files for an agent

The plus beside every writing line adds photos (library, camera, copied) and files
(SMOODEV-4336). An agent can only open a path on the Mac, so `PhoneFiles` sends the file in
pieces of 384 KB with `flow.board`, ask `attach`, over the sealed socket, and puts the path the
Mac answers with into the message.

- `crates/smooth-daemon/src/flow_files.rs` keeps them in `~/.smooth/phone-files/<id>/`,
  readable only by the person, up to 100 MB each, and forgets them after 30 days. Names are
  cleaned so that a path needs no quotes in a shell.
- Photos become JPEG, at most 3000 pixels, since agents can't read HEIC. That also leaves out
  where they were taken. PNG, GIF and WebP up to 5 MB stay as they are.
- In a terminal without a writing line the path is typed where the cursor is.

### The Mac's screen

The display button at the top of Home shows the Mac's screen (`App/Screen/`, SMOODEV-4327,
[ADR-022](../Decisions/ADR-022-mac-screen-on-the-phone.md)).

- On the Mac, **See the screen** has to be on in SmoothFlow, Settings, Permissions. The
  first time, the Mac asks and both show the same six digits. After that it takes Face ID.
- With **Use Mac apps** on as well, the phone is a trackpad: drag to move the pointer, tap
  to click, hold and drag to drag and drop, two fingers for a right click or to scroll. The
  pointer stays in the middle until the edge of the screen (`CanvasView`, `MacScreen.move`).
- The bar has the keyboard, the mouse buttons, all of the screen at once, the displays and
  help. ⌘, ⌥, ⌃ and ⇧ count for the next key.
- Several displays show as one, arranged as on the Mac, or you pick one.
- Without Use Mac apps, or with a Mac before 0.2.28, it is for looking: drag moves the
  picture, which otherwise glides after the pointer, and a double tap shows all of it.
- The Mac has to be awake and unlocked.
- Leaving the app ends it, because iOS would cut the connection anyway. Coming back connects
  again. The Mac's question stays for five minutes meanwhile, so you can answer it through a
  VNC app on the same phone.

#### Agents that use the Mac

With `App/Screen/AgentViews.swift` you follow an agent that uses the Mac's apps
(SMOODEV-4324, [Computer use](Computer-Use.md)).

- Home has a row while an agent uses an app or waits to be let in (`MacAgents`, names only).
  A tap opens the Mac's screen, with Face ID as always, and goes to the agent's window.
- On the screen's page a strip says who uses what. **Watch** shows the agent's own window,
  also when others cover it, only to look at. **Take over** makes agents wait and goes to the
  window on its display, where your fingers count. **Hand back** lets them go on.
- A question shows as a card with the same words and choices as on the Mac.
- When you have taken over and this phone is gone for ten minutes, the Mac stops the agent.
- A Mac from before this doesn't say `tellsAgents`; then none of it shows.

`ScreenDecoder` puts each picture where it belongs on the display, which can be behind what
you look at by then; `ScreenWindow` (shared with the Mac) decides what that is.

### Notifications

The Mac tells the iPhone that something waits, also while SmoothFlow is closed there (SMOODEV-4340, `crates/smooth-daemon/src/flow_push.rs`). It talks to Apple itself, with no server of ours in between.

| Lock screen               | When                                                                                                                    | A tap opens          |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------- | -------------------- |
| "Approval needed"         | An agent wants to use an app of the Mac, or to sign in with a login of the vault (once this phone is connected to that) | the question         |
| "An agent has a question" | A session or an agent of the board has stopped on a question                                                            | the session, or Home |

- **Nothing else is said.** Apple and the lock screen see one of these two sentences and, for a session, its random id. Nothing can be answered from the notification: that takes the question itself, and its face check.
- **Only when you aren't at the Mac.** It counts as away after 20 seconds without mouse or keys. A question on the Mac's screen that nobody answers for a minute is sent anyway.
- **One sound per question**, and at most one a minute for stuck agents. What agents were stuck on before the daemon started isn't sent, nor that an agent has finished its turn.
- **The phone says where it can be reached** on every connection, over the sealed socket (`flow.board`, ask `push`). The Mac keeps that in `~/.smooth/push/phones.json`, sends only to phones that are paired right now, and drops an address Apple no longer knows.
- **It takes a key from Apple**: `~/.smooth/push/AuthKey_<id>.p8`, made in the developer account for `ai.smoo.smoothflow`, production only. It is never part of the app or this repository, because whoever has it can write to every SmoothFlow. A Mac without one sends nothing.
- A build from Xcode can't get any: Apple gives it another kind of address.

To check the key of a Mac without sending anything to a phone: `cargo test -p smooai-smooth-daemon apple_takes_our_key -- --ignored`.

### A folder's page

What a folder is and where things stand there, without anybody writing it down
(`th board folder [root]`, `crates/smooth-cli/src/folder_page.rs`):

- **About**: the first real sentence of its README.
- **Branch, changed files, link, pull request**: from git, and from `gh` when it is
  installed and signed in.
- **Where things stand**: the newest of an agent's summary there and a checkpoint
  somebody wrote on a pearl. Its age is that of the words, not of the agent.
- **Files**: Markdown, PDF, HTML, CSV and pictures that agents wrote there or that git
  sees as new. Files in temp folders, changesets and an agent's memory are left out.
- **Recent commits**, its projects, and its agents, closed ones too.

The phone gets a file through `flow.board` `file` (`th board file`), and only one the
page lists, up to 5 MB. The Mac keeps an answer for 10 seconds. An empty Tasks, Docs or
Task tab is not shown.

Big Smooth's dot stays hidden until something answers it (`RootView.onBigSmoothSend`).

## Running it

```bash
brew install xcodegen
cd apps/smoothflow-mobile
npm install && node mock/server.mjs           # ws://localhost:8787/ws
cd ios && scripts/ensure-ghosttykit.sh && xcodegen generate && open SmoothFlow.xcodeproj
```

Connect, Developer, **Use mock server** points the app at the mock. The Xcode project is
generated, so it is never checked in. The terminal is the Mac app's libghostty, from the
same pin (`apps/smoothflow/scripts/ghosttykit.lock`).

**Pearls** (`PearlsView`) is the Mac app's 3D view: `project.yml` builds
`apps/smoothflow/Sources/PearlSpace` into this app too, so a change there needs both
apps' tests. Android has it in Kotlin. It asks the Mac for `flow.board` `graph` once each time it opens. See
[the Mac app](../Architecture/SmoothFlow-macOS.md#the-pearls-in-3d-smoodev-4313).

## Tests

```bash
npm test                                      # the mock speaks the protocol
cd ios && TEST_RUNNER_SMOOTHFLOW_MOCK_URL=ws://127.0.0.1:8787/ws \
  xcodebuild test -scheme SmoothFlow -destination 'platform=iOS Simulator,name=iPhone 17 Pro' CODE_SIGNING_ALLOWED=NO
```

`SmoothFlowTests` replays `spec/vectors/*.json`, as the Mac app does, and the daemon's
`flow-e2e-v1.json` for the encryption. `SmoothFlowUITests` taps through the app against
the mock and skips itself without the address. `smoothflow-ios.yml` runs all of it on
every pull request that touches the app or that data. `scripts/capture-screenshots.sh`
takes the pictures in `screenshots/` again.

To pair with a real daemon in a test, set `TEST_RUNNER_SMOOTHFLOW_PAIR_LINK` (from
`th flow pair --json`) and `TEST_RUNNER_SMOOTHFLOW_DIRECT` (`http://127.0.0.1:<port>`).

## Releasing

Raise `version` in `apps/smoothflow-mobile/package.json` (and in its
`package-lock.json`) and add a part to its `CHANGELOG.md`, which becomes TestFlight's
"What to Test". When that lands on `main`, `smoothflow-ios-release.yml` builds, signs and
uploads. The phones with TestFlight then get the update by themselves. A TestFlight build
stops working after 90 days.

Once, before the first upload:

1. In App Store Connect: My Apps, **+**, New App, iOS, name SmoothFlow, bundle ID and SKU
   `ai.smoo.smoothflow`. Apple's API can't do this step.
2. Add the repository secrets. Until all six are there the workflow says which are
   missing and uploads nothing.

| Secret             | What it is                                          |
| ------------------ | --------------------------------------------------- |
| `ASC_KEY_ID`       | App Store Connect API key: its ID                   |
| `ASC_ISSUER_ID`    | the issuer of that key                              |
| `ASC_KEY_P8`       | the key itself, the whole `.p8` file                |
| `APPLE_TEAM_ID`    | the Apple developer team                            |
| `MATCH_PASSWORD`   | opens the certificates in the private repository    |
| `MATCH_DEPLOY_KEY` | an SSH key that may read that repository, read-only |

## Not there yet

- Notifications for Macs without an Apple key, see [Notifications](#notifications). That needs a small server of ours in between.
