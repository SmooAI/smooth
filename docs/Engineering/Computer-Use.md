# Computer use: agents in this Mac's apps

#engineering

`th computer` and the `computer_*` MCP tools let any agent read and use the Mac apps you allow (SMOODEV-4323). The work happens in the background: no window comes to the front, and your pointer and keyboard focus stay where they are.

## Why SmoothFlow does the work

macOS gives Accessibility and Screen Recording to an app, not to a command. If each agent did this itself, you would have to grant every terminal. So you grant SmoothFlow once, and `th` asks SmoothFlow.

```
th computer … / MCP computer_*  ──►  ~/.smooth/computer/app.sock  ──►  SmoothFlow.app
        any harness                  0600 in a 0700 folder,            rules, question, Stop,
                                     same user only, no TCP            then accessibility
```

| Piece     | Where                                                   | Notes                                                                          |
| --------- | ------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Commands  | `crates/smooth-cli/src/computer.rs`, `mcp_computer.rs`  | macOS builds only. An act returns a fresh snapshot.                            |
| Socket    | `apps/smoothflow/Sources/Computer/ComputerServer.swift` | One JSON object per line: `{method, agent, params}` → `{result}` or `{error}`. |
| Rules     | `ComputerPolicy.swift`                                  | Pure. Which app, which agent, until when.                                      |
| Questions | `ComputerUse.swift`, `ComputerPanel.swift`              | The panel at the top right: the question, or who is using what, with Stop.     |
| Engine    | `ComputerEngine.swift`, `ComputerOutline.swift`         | Reads windows as an outline; presses, fills, scrolls and chooses menus.        |

## Setting it up

SmoothFlow, Settings, Permissions: switch on **Use Mac apps**. **See the screen** is only needed for `computer_screenshot`. `th computer status` says what is on.

## How an agent uses it

1. `computer_snapshot` gives an outline with a ref for everything that can be used: `[a12] button "Save"`. An element keeps its ref from one snapshot to the next, and a ref is never given to something else.
2. `computer_click`, `computer_type`, `computer_key`, `computer_scroll` act and return a new snapshot. `computer_menu` chooses from the menu bar by title.
3. `computer_screenshot` is for what has no text, such as a map. A point in the picture is an `x` and `y` to click.

A click prefers the element's own press action. Only when it has none is a mouse event sent, to that app alone. A click on a field puts the cursor there; it never presses Return.

## What is allowed

| Apps                                                           | Rule                                                                                                  |
| -------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| Any app                                                        | You are asked: an hour for this agent, always for every agent, or no.                                 |
| Mail, Messages, Slack, System Settings, App Store and the like | Asked again every hour. "Always" is not offered.                                                      |
| Terminals, script and code editors, browsers, other agent apps | Reading only. Agents have a shell tool and `browse_*`, and must not answer another agent's questions. |
| SmoothFlow, Big Smooth, password managers, macOS's own prompts | Never. An agent must not answer for you.                                                              |

- **No** holds for an hour, so an agent can't ask until you give in.
- The agent waits 45 seconds. The question stays for ten minutes, so you can answer later and the agent's next try goes through.
- **Stop** refuses everything asked for before it and takes that agent's hour back. Apps allowed for good stay allowed; take one back in Settings, Permissions.
- Password fields show as `(hidden)`, and typing into them is refused.
- Pictures go to `~/.smooth/computer/<app>.png`, readable only by you, one per app.

The name in the question is what the agent's session calls itself. Another program running as you could give a false one, just as it could read your files: the rules keep agents honest, they don't contain malware.

## Limits

- An app that draws its own controls (some games and canvases) has little to read; use the picture.
- macOS only, and SmoothFlow has to be open.
- Allowing from the phone isn't there yet (SMOODEV-4324).

## Tests

`apps/smoothflow/Tests/ComputerTests.swift` covers the rules, the outline, keys, the socket and the questions, and runs the engine on a window of the test's own process, which needs no permission. Menus, pictures and using another process need the permissions, so they are checked by hand.
