# Security

What Smooth protects you from, what it doesn't, and how to report a problem.

**The short version: Smooth does not isolate agents from your computer.** Big Smooth and every coding agent you run through `th` act with your user account's access to files, network and signed-in tools. Smooth adds checks that catch common dangerous actions. They reduce accidents; they do not stop a determined attacker. Run Smooth where you would run any coding agent you trust. If you need isolation, run it inside a VM or container you control.

Implementation detail is in [Security-Model](docs/Architecture/Security-Model.md).

## What the checks cover

| What you run                                                     | Checked by Smooth?                                                                                              |
| ---------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| **Big Smooth** (`th up`), including its MCP servers and plugins  | Yes, by the checks below                                                                                        |
| **Claude Code, Codex, OpenCode, Cursor**, alone or in SmoothFlow | No. They use their own permission settings. The `smooth-agent` plugin adds workflow hooks, not a security layer |

## How Big Smooth's checks work

Every tool call goes through these, in order:

1. **Permission gate.** A fixed list always blocks: `sudo`, disk-formatting and shutdown commands, `launchctl`, `crontab`, and access to system folders, `~/.ssh`, `~/.aws` and Smooth's own credentials and settings. No setting turns this list off.
2. **Narc.** Pattern matching blocks dangerous shell commands and signs of secret theft, sends suspected prompt injection to a model for a second opinion, and removes recognized secrets from tool results before the model sees them.
3. **Kernel sandbox for shell commands.** Off by default, and macOS only. Turn it on with `th settings set sandbox.enabled true`. On Linux and Windows the setting logs a warning and commands run unsandboxed.

**By default, Big Smooth does not ask before most actions.** Anything the checks don't block runs right away, including changing files, running commands and sending an iMessage. A few actions always ask first: deleting a calendar event, changing the model provider, and starting, steering or stopping coding agents in SmoothFlow.

To be asked before changes:

```bash
th settings set auto_mode ask
```

## What Smooth does not protect against

- **Prompt injection.** A web page, file, email or text message can contain instructions aimed at the agent. The detectors match known patterns, and a new wording can get past them. The risk is highest when an agent reads untrusted text while it can also reach your private data and the network.
- **Data leaving your machine.** Network access is unrestricted by default. An allowlist (`egress.allowlist`) is enforced only on macOS with the sandbox on.
- **Untrusted repositories.** Big Smooth loads MCP servers and plugins from `.smooth/mcp.toml` and `.smooth/plugins/` in the workspace, with no trust prompt. They run as you. Read those files before starting `th up` in a repository you didn't write.
- **Compromised packages.** Agents install dependencies like you do. Smooth does not verify them.
- **Other software running as you.** It can read what you can read, including `~/.smooth/`.
- **Several people sharing one instance.** Smooth assumes one trusted owner per installation.
- **Runaway spending.** Set limits with your model provider.

## Where your data goes

- **On your machine:** tasks, agent mail, conversations and settings, under `~/.smooth/`.
- **To your model provider:** whatever the agent reads and writes while working, which can include source code and messages.
- **To Smoo AI:** only what you use while signed in, such as hosted models, synced memory, or the relay that lets your phone reach Big Smooth. Phone access to SmoothFlow is end-to-end encrypted; phone chat with Big Smooth is not. To turn the relay off: `th settings set relay.enabled false`.
- **API keys** are stored in `~/.smooth/providers.json`. Keep that file private.
- **The credential vault** (`th vault`) is encrypted with your passphrase, and no command prints a stored secret. It does not protect against hostile software already running as you.

## Who can reach Big Smooth

Big Smooth listens on `127.0.0.1`, so other machines can't connect directly. You can choose to share it with your [Tailscale](https://tailscale.com) network. **Before you do, know that the web page signs its visitor in automatically, so anyone on your tailnet who can open it can use the agent as you.**

Only turn it on if every device on the tailnet is yours, then restart with `th down` and `th up`:

```bash
th settings set tailscale.serve true
```

Versions up to 0.97 shared automatically when Tailscale was running. If you used one, run `tailscale serve status` after upgrading. An entry for Big Smooth can be left behind if the old version was killed rather than stopped.

## Reporting a vulnerability

Please don't open a public issue or pearl. Use GitHub's [private vulnerability reporting](https://github.com/SmooAI/smooth/security/advisories/new), or email security@smooai.com.

Include:

- steps or a proof of concept that shows the problem
- the output of `th --version`
- your operating system and version
- any relevant settings (`th settings list`), with secrets removed

We commit to responding within 5 business days, and to coordinated disclosure within 90 days unless the problem is being actively exploited.
