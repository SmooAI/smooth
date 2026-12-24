<p align="center">
  <img src=".github/banner.png" alt="smooth: coordinate teams of AI agents. One binary." width="100%" />
</p>

<p align="center">
  <a href="https://github.com/SmooAI/smooth/releases"><img src="https://img.shields.io/github/v/release/SmooAI/smooth?style=flat-square&color=FF6B6C&label=latest" alt="latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-F49F0A?style=flat-square" alt="MIT license"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2021-00A6A6?style=flat-square&logo=rust&logoColor=white" alt="Rust"></a>
</p>

**Smooth lets you run many coding agents on one machine without them tripping over each other.**

Claude Code, Codex, OpenCode and Cursor each work well alone. Run several at once and they pick up the same job, lose the thread when their context fills up, start six builds at the same moment, and report tests as passing when nobody checked. Smooth is one command-line tool, `th`, that gives all of them the same task list, mailbox, handoffs, build queue and test record.

It is MIT licensed, keeps its data on your machine, and needs no account.

```bash
brew install SmooAI/tools/th     # macOS (Apple Silicon) and Linux
th harness enable all            # connect the coding agents you already have
```

[How it works](#how-it-works) · [Install](#install) · [SmoothFlow](#see-every-agent-smoothflow) · [When to use something else](#when-to-use-something-else) · [Docs](docs/Home.md)

## How it works

| When you run several agents…               | Smooth gives them                                                                                                           | Command                                        |
| ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------- |
| Two pick up the same job                   | **Pearls**: one task list with dependencies, shared by every agent and every git worktree of a repo                         | `th pearls ready`                              |
| One needs something from another           | **Agent mail**: messages between sessions, even from different vendors                                                      | `th msg`                                       |
| A context window fills up                  | **Handoffs**: the state of the work is saved on its pearl, and a fresh session picks it up                                  | `/th-handoff`, `/th-clear`                     |
| Six test suites start at once              | **A build queue**: heavy commands wait for a free slot, and for the machine to have memory and CPU to spare                 | `th ci-queue run -- cargo test`                |
| Every worktree recompiles the same Rust    | **A build cache**: dependencies are compiled once and reused across worktrees                                               | `th cargo build`                               |
| A job needs more than one agent            | **Teams**: you approve a goal and its members once, and one agent leads Claude Code, Codex, OpenCode and Antigravity agents | `th team`                                      |
| A goal takes days, not one session         | **Projects**: agents plan and do the tasks, keep a shared plan and notes, and ask you only for decisions, on a live board   | `th board`                                     |
| You need another agent, or an old one back | **Sessions by name**: start one on any harness, close it, and open it again later with its memory                           | `th spawn tests --on codex`, `th resume tests` |
| Plans run out mid-task                     | **Limits**: how much of each plan is used and when it resets, for Claude Code, Codex and Antigravity                        | `th limits`                                    |
| An agent says "tests pass"                 | **Attested checks**: `th` runs your checks itself and records each result on GitHub against that exact commit               | `th attest --all`                              |

Once connected, agents can use all of this themselves, through skills and an MCP server. You can run the same commands:

```console
$ th pearls create --title "Fix the login redirect" --type bug --priority 1
✓ Created th-2b9e5a
$ th msg send bob "login fix is on branch fix-login, please add the test"
✓ sent msg-a860752f to bob
$ th msg inbox --agent bob
1 message(s) for bob:
● msg-a860752f alice → bob
    login fix is on branch fix-login, please add the test
```

`th attest` needs some setup: it runs the scripts your repo keeps at `scripts/ci/<check>.sh`, and it needs the [`gh`](https://cli.github.com) CLI signed in. See the [daily-driver guide](docs/Engineering/th-CLI-Daily-Driver.md).

### What each agent gets

|                                     | Claude Code | Codex | OpenCode | Antigravity | Cursor |
| ----------------------------------- | :---------: | :---: | :------: | :---------: | :----: |
| Task list and agent mail, as tools  |      ✓      |   ✓   |    ✓     |      ✓      |   ✓    |
| Handoff and other skills            |      ✓      |   ✓   |    ✓     |      ✓      |        |
| Compacts early, at a budget you set |      ✓      |   ✓   |          |             |        |
| Agent mail arrives by itself        |      ✓      |   ✓   |    ✓     |      ✓      |        |
| Can lead or join a team             |      ✓      |   ✓   |    ✓     |      ✓      |        |
| Click an agent to message it        |      ✓      |       |    ✓     |             |        |
| Context meter in the status line    |      ✓      |       |          |             |        |

In Claude Code and OpenCode, click **✉ Agents** by the prompt, or type `/msg`, to see what every running agent is doing and message one. For Codex and everything else, run `th msg` in another terminal.

Any other tool that can run a shell command can use `th` directly.

## Install

```bash
brew install SmooAI/tools/th     # macOS (Apple Silicon) and Linux
```

Without Homebrew:

```bash
curl -fsSL https://raw.githubusercontent.com/SmooAI/smooth/main/install.sh | sh
```

On Windows, use WSL. On an Intel Mac, [build from source](#development).

Then connect your agents. Run the same command again whenever you update `th`:

```bash
th harness enable all            # or: claude-code, codex, opencode, cursor, antigravity
th harness status
```

Restart any agent sessions that were already open. The [Quickstart](docs/Start-Here/Quickstart.md) covers the rest.

<details>
<summary><b>Or have your coding agent do it</b>: paste this prompt</summary>

```text
Install or update th (Smooth, by Smoo AI) to the latest release on this machine and wire it into Claude Code, OpenCode and Codex.

1. Run `brew update && (brew upgrade smooai/tools/th || brew install smooai/tools/th)`. Then run `th --version`. If an older th wins on PATH (check `which -a th`), fix PATH so the Homebrew copy wins.
2. Run `th harness enable claude-code`, `th harness enable opencode` and `th harness enable codex`. They are idempotent: each sets up the plugin, the MCP server, hooks and skills, and for Claude Code it also moves the statusline to the newest plugin.
3. Verify:
   - `th harness status` shows all three harnesses.
   - `th harness budget` prints: suggest /th-clear 150k · warn 270k · auto-compact 300k.
   - ~/.claude/settings.json has "autoCompactWindow": 300000, unless I set my own value.
   - ~/.codex/config.toml has model_auto_compact_token_limit = 300000.
   - If ~/.claude/settings.json has no statusLine entry, run `th doctor --setup-statusline`.
4. Report what changed and anything that failed, with the exact errors. Then tell me to restart running sessions (or run /reload-plugins in Claude Code).
```

`th install-prompt --copy` puts this on your clipboard.

</details>

## See every agent: SmoothFlow

SmoothFlow runs agent sessions in the background, so they survive closing the terminal, and shows which ones are waiting for you.

```bash
th up                            # start the local service first
th flow new --kind claude        # or codex, opencode, a shell, …
th flow ls
th flow fanout --help            # give one prompt to several agents, keep the best result
```

<p align="center"><img src="docs/Architecture/assets/smoothflow/engine-claude.png" alt="The SmoothFlow Mac app: sessions on the left, a Claude Code terminal in the middle, the session's task and handoff on the right" width="85%" /></p>

There is also a [Mac app](https://downloads.smoo.ai/smoothflow/latest-arm64.dmg) (Apple Silicon), shown above. [More about SmoothFlow](docs/Architecture/SmoothFlow.md).

The local service can also run an agent of its own, which acts with your account's access. It does nothing until you give it a model. Read [SECURITY.md](SECURITY.md) before you do.

## When to use something else

- **You run one agent at a time.** Its own task list and session history are probably enough.
- **You only use Claude Code.** Its [agent view](https://code.claude.com/docs/en/agent-view) and [agent teams](https://code.claude.com/docs/en/agent-teams) already cover sessions, messages and shared tasks. Smooth adds other vendors' agents, the build queue and attested checks.
- **You mainly want a better terminal for many agents.** [herdr](https://github.com/herdrdev/herdr) and [cmux](https://github.com/manaflow-ai/cmux) focus on that.
- **You need agents isolated from your computer.** Smooth does not sandbox your coding agents. Use containers, VMs or a hosted service.

## Extend it

- **`th pkg install <owner/repo>`** installs one package of skills, rules, MCP servers and hooks into your agents. [Harness packages](docs/Engineering/Harness-Packages.md).
- **`th harness add <source>`** teaches SmoothFlow about a new coding agent. [Harness manifests](docs/Engineering/Harness-Manifests.md).

`th --help` lists every command, and adding `ai` to one, as in `th pearls ai`, prints a guide written for agents. [Full command reference](docs/Engineering/Using-th-CLI.md).

## Development

You need Rust, Node and pnpm.

```bash
pnpm install:th                  # build the web UI and install th from this checkout
cargo test
cargo clippy                     # must be warning-free
cargo fmt && pnpm format
```

Issues and pull requests are welcome. Start with the [architecture overview](docs/Architecture/Architecture-Overview.md), the [crate map](docs/Architecture/Workspace-Crates.md) and [CLAUDE.md](CLAUDE.md), which holds the conventions for people and agents alike. The agent engine lives in [smooth-operator](https://github.com/SmooAI/smooth-operator). To report a vulnerability, see [SECURITY.md](SECURITY.md#reporting-a-vulnerability).

## License

MIT © [Smoo AI](https://github.com/SmooAI). See [LICENSE](LICENSE).
