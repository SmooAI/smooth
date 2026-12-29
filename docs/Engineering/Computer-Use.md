# Computer use: agents in this Mac's apps

#engineering

`th computer` and the `computer_*` MCP tools let any agent read and use the Mac apps you allow (SMOODEV-4323). The work happens in the background: no window comes to the front, and your pointer and keyboard focus stay where they are.

## Why a separate app does the work

macOS gives Accessibility and Screen Recording to an app, not to a command. If each agent did this itself, you would have to grant every terminal.

Granting SmoothFlow would be worse: everything an app starts uses the app's permissions, and SmoothFlow starts the agents. Any of them could then click and type anywhere with a few lines of script, and no question would appear. So **SmoothFlow Guard**, a small app inside SmoothFlow, holds both permissions:

- macOS opens it (`NSWorkspace`), SmoothFlow doesn't start it as a child, so each has its own permissions.
- It starts no agents and is signed with no entitlements, so other programs can't put code into it. `build-release.sh` fails otherwise.
- "Until SmoothFlow quits" is kept in its memory only. A list in a file is one an agent could add to.
- It quits with the SmoothFlow it lies in, and won't run on its own.

**Never grant SmoothFlow itself Accessibility or Screen Recording**, and never call those APIs from `Sources/`.

```
th computer … / MCP computer_*  ──►  ~/.smooth/computer/app.sock  ──►  SmoothFlow Guard
        any harness                  0600 in a 0700 folder,            rules, question, Stop,
                                     same user only, no TCP            then accessibility
```

| Piece     | Where                                                  | Notes                                                                                    |
| --------- | ------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| Commands  | `crates/smooth-cli/src/computer.rs`, `mcp_computer.rs` | macOS builds only. An act returns a fresh snapshot.                                      |
| Socket    | `apps/smoothflow/Guard/ComputerServer.swift`           | One JSON object per line: `{method, agent, params}` → `{result}` or `{error}`.           |
| Rules     | `ComputerPolicy.swift`                                 | Pure. Which app, which agent, until when.                                                |
| Questions | `ComputerUse.swift`, `ComputerPanel.swift`             | The panel at the top right: the question, or who is using what, with Take over and Stop. |
| Starting  | `Sources/Computer/GuardLink.swift`                     | In SmoothFlow: opens the Guard, shows its permissions in Settings.                       |
| Engine    | `ComputerEngine.swift`, `ComputerOutline.swift`        | Reads windows as an outline; presses, fills, scrolls and chooses menus.                  |

## Setting it up

SmoothFlow, Settings, Permissions: switch on **Use Mac apps**. macOS lists it as **SmoothFlow Guard**. **See the screen** is only needed for `computer_screenshot` and to see this screen on your iPhone ([[../Decisions/ADR-022-mac-screen-on-the-phone]]). `th computer status` says what is on.

## How an agent uses it

1. `computer_snapshot` gives an outline with a ref for everything that can be used: `[a12] button "Save"`. An element keeps its ref from one snapshot to the next, and a ref is never given to something else.
2. `computer_click`, `computer_type`, `computer_key`, `computer_scroll` act and return a new snapshot. `computer_menu` chooses from the menu bar by title.
3. `computer_screenshot` is for what has no text, such as a map. A point in the picture is an `x` and `y` to click.

A click prefers the element's own press action. Only when it has none is a mouse event sent, to that app alone. A click on a field puts the cursor there; it never presses Return.

## What is allowed

| Apps                                                           | Rule                                                                                                  |
| -------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| Any app                                                        | You are asked: an hour for this agent, until SmoothFlow quits for every agent, or no.                 |
| Mail, Messages, Slack, System Settings, App Store and the like | Asked again every hour. "Until SmoothFlow quits" is not offered.                                      |
| Terminals, script and code editors, browsers, other agent apps | Reading only. Agents have a shell tool and `browse_*`, and must not answer another agent's questions. |
| SmoothFlow, Big Smooth, password managers, macOS's own prompts | Never. An agent must not answer for you.                                                              |

- **No** holds for an hour, so an agent can't ask until you give in.
- The agent waits 45 seconds. The question stays for ten minutes, so you can answer later and the agent's next try goes through.
- **Stop** refuses everything asked for before it and takes that agent's hour back. Apps allowed until SmoothFlow quits stay allowed; take one back in Settings, Permissions.
- **Take over** makes every agent wait while you use the Mac. A call waits up to 45 seconds, then fails saying that you took over. After **Hand back**, reading goes on; clicking and typing is refused until the agent has taken a new snapshot, since the app has changed under it. Stop ends it, too.
- Locking the Mac while you have taken over counts as Stop, and so does your phone being gone for ten minutes after you took over from it. Then even the apps allowed until SmoothFlow quits are asked for again: no agent goes on by itself.
- Password fields show as `(hidden)`, and typing into them is refused.
- Pictures go to `~/.smooth/computer/<app>.png`, readable only by you, one per app.

The name in the question is what the agent's session calls itself. Another program running as you could give a false one, just as it could read your files: the rules keep agents honest, they don't contain malware. An agent running in a terminal app that you gave Accessibility yourself has that app's permission, and needs no question.

## This screen on the iPhone

The Guard also shows the Mac's screen to a phone you allowed (SMOODEV-4327) and lets it use the Mac (SMOODEV-4335). Agents have no part in it.

| Piece                 | Where                                          | Notes                                                                         |
| --------------------- | ---------------------------------------------- | ----------------------------------------------------------------------------- |
| Who may look          | `Guard/Screen/ScreenShare.swift`               | The question with the digits, Stop, one phone at a time.                      |
| Allowed phones        | `Guard/Screen/ScreenPhones.swift`              | In the Keychain, with the Guard's own key.                                    |
| Capture and encoding  | `Guard/Screen/ScreenCapture.swift`             | ScreenCaptureKit, cut to what the phone looks at, HEVC.                       |
| Mouse and keyboard    | `Guard/Screen/ScreenInput.swift`               | What the phone sends, as events of this Mac. Needs Use Mac apps.              |
| Between Mac and phone | `Guard/Shared/ScreenLink.swift`, `ScreenTalk…` | The handshake, the sealed messages, the view that follows. Used by both apps. |
| In the daemon         | `crates/smooth-daemon/src/flow_screen.rs`      | Tickets, and carrying sealed bytes to `~/.smooth/computer/screen.sock`.       |

### Watching an agent

The phone also shows what agents do here and lets you answer, stop them or take over (SMOODEV-4324). All of that goes over the sealed line of the screen, so an agent, which can reach the daemon and `app.sock`, can't answer for you.

- `Guard/Screen/AgentWindow.swift` finds the front window of the app an agent uses. The phone sees that window by itself, also when others cover it, and only to look at: a click there would land on whatever lies on top.
- Take over from the phone brings the window to the front. The phone then shows the display it is on, where it can click and type.
- `app.sock` has one new method, `now`: which agent uses which app, which one asks, and whether you have taken over. Names, nothing to answer with. It also says that a sign-in waits for the phone and how long nobody has touched the Mac, for [[SmoothFlow-iOS#Notifications]]. The phone's Home gets it from the daemon as `flow.board` with `ask: "agents"`.

What the two say to each other is in [[../Decisions/ADR-022-mac-screen-on-the-phone]].

## Limits

- An app that draws its own controls (some games and canvases) has little to read; use the picture.
- macOS only, and SmoothFlow has to be open.
- Answering from the phone needs See the screen, as the answer goes over the screen's line.

## Tests

`apps/smoothflow/GuardTests` covers the rules, the outline, keys, the socket and the questions, and runs the engine on a window of the test's own process, which needs no permission. Menus, pictures, an agent's window on the phone and using another process need the permissions, so they are checked by hand.
