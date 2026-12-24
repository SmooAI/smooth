# Quickstart

#start-here

> [!info] Two steps: install, then connect your agents
> No account and no model needed. If you'd rather have your coding agent do it, paste the [[Start-Here/Install-Prompt|install prompt]] into it instead.

## 1. Install

```bash
brew install SmooAI/tools/th      # macOS (Apple Silicon) and Linux
th --version
```

No Homebrew? `curl -fsSL https://raw.githubusercontent.com/SmooAI/smooth/main/install.sh | sh`. On Windows, use WSL for now.

If `th --version` prints an older version than you expect, another copy is earlier on your `PATH`. `which -a th` lists all of them.

## 2. Enable your coding harnesses

```bash
th harness enable all             # or: claude-code | codex | opencode | cursor | antigravity
th harness status
```

`enable` is idempotent and doubles as the update command. Each harness gets:

- **The `th` MCP server**: pearls, agent mail and SmoothFlow as tools.
- **The smooth-agent plugin or skills**: `/th-handoff`, `/th-clear`, pearls-flow, agent-comms.
- **The context budget.** Sessions auto-compact at 300k tokens instead of running to the model's limit, the agent suggests `/th-clear` at milestones past 150k, and the Claude Code statusline shows a context meter.

```console
$ th harness budget
suggest /th-clear 150k · warn 270k · auto-compact 300k · claude-code · …
```

`th harness budget --report` shows where your own Claude Code input tokens went over the last 30 days, and an upper bound on what the budget would have saved.

Restart running sessions afterwards (or `/reload-plugins` in Claude Code).

## Optional: Big Smooth, the local agent

`th up` can also run an agent of its own. Nothing above needs it. It acts with your account's access and by default does not ask before most actions, so read [SECURITY.md](https://github.com/SmooAI/smooth/blob/main/SECURITY.md) first.

### Choose your model

Big Smooth and `th code` need a model.

Hosted models (the Family plan) are unavailable while the Smoo AI services are offline, so use your own key or a local model.

Use any OpenAI- or Anthropic-compatible endpoint you already pay for.

```bash
th model login anthropic          # or openai, openrouter, google, kimi, ollama, …
th model login                    # no argument: pick from the list

# Any other OpenAI- or Anthropic-compatible server, by URL:
th providers add mylab --url https://llm.example.com/v1 --api-key sk-… --format openai --model my-model
th providers add myproxy --url https://proxy.example.com --api-key … --format anthropic --model my-model
```

Anthropic-format providers work in `th code`, but not yet in Big Smooth's chat.

`th model status` shows what is configured. The first provider you add with `th providers add` gets every routing slot; `th routing` moves slots later.

### Start it

```bash
th up        # start Big Smooth on this machine
```

Then open the chat at <http://localhost:4400> (`th web` prints the address), or stay in the terminal with `th code`.

In both chats, Enter sends and Shift+Enter or Alt/Option+Enter starts a new line. In `th code`, Ctrl+J also starts a new line, which helps in terminals that send Shift+Enter as a plain Enter (tmux, or any terminal without the kitty keyboard protocol).

Ask it something that needs a tool, such as "what's on my calendar tomorrow?", "remind me to call Mom at 6" or "what's the weather this weekend?". On macOS, the Calendar, Reminders and Messages tools each need a one-time permission grant:

```bash
th doctor --setup-calendar
th doctor --setup-reminders
th doctor --setup-imessage
```

To keep Big Smooth running across reboots: `th service install`.

## Next

- [[Start-Here/What-Is-Smooth]]: the tour.
- [[Start-Here/Roadmap]]: what's coming next.
- [[Engineering/Using-th-CLI]]: the full command reference.

## Related

- [[Home]]
- [[Start-Here/Install-Prompt]]
- [[Operations/Running-Locally]]
