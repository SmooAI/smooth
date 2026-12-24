# Project teams and templates

Every project has a team: the agent that leads it, and helpers the leader may
give work to. For each you choose the harness, the model and the effort.

## Choose a team

In the [web app](../Architecture/SmoothFlow-Web.md): under **Who works on it** when
you make a project, later in its **Team** tab. In a terminal:

```bash
th project templates                          # the templates, and why each one
th project team th-123 --template design      # use one
th project team th-123 --lead claude:claude-opus-5-6@high --helper build=codex:gpt-6.3-astra
th project team th-123 --save-as "My team"    # keep it as a template of your own
th project team th-123 --dir apps/web --trust # where they start, see below
th project start th-123                       # the chosen leader starts
```

An agent is written `harness`, `harness:model` or `harness:model@effort`. `th` checks
it against the models that the harness on this computer offers.

**Models are exact versions.** `claude:opus` is a short way to type the newest one
here, and is saved as that version, for example `claude-opus-5-6`. A project keeps
its model when a newer one comes out. The built-in templates always offer the newest.

- **Choosing a helper is your approval** for the leader to give it work, so only
  you can do it, not an agent ([ADR-017](../Decisions/ADR-017-teams-one-approval.md)).
- A helper starts when it gets its first task (`th project ask`), and costs nothing
  until then. It keeps its session, so it remembers earlier tasks.
- At most five helpers. More bring little and cost a lot, see below.
- New helpers count at once. A new leader takes over when the current one has stopped.
- OpenCode has no effort setting; Codex and Antigravity have fewer steps than Claude.

## Where they work, and trust

Every agent of a project starts in its folder: the repo, or a folder or worktree of
it that you choose. In the web app a new project can go in any folder, also one that
`th` has not seen before.

Claude Code, Codex and Antigravity ask whether you trust a folder before they work
in it. An agent in the background would wait there until you open it. With **Let
these agents trust this folder** (`--trust`) you answer that once for the project:

| Harness     | How `th` passes it on                                                          |
| ----------- | ------------------------------------------------------------------------------ |
| Codex       | an option for that run; its settings stay as they are                          |
| Antigravity | an option for that run; its settings stay as they are                          |
| Claude Code | has no option, so `th` picks "Yes" on its question; Claude Code remembers that |
| OpenCode    | does not ask                                                                   |

It is off until you choose it, only you can, and it ends when you choose another
folder. `th` answers Claude Code only when the question names exactly that folder.
Your home folder, or one above it, can't be trusted this way. Trusting a folder means
that files in it, such as hooks and settings, can run code on this computer. It does
not change what an agent asks permission for afterwards.

## Why these templates

Checked on **2026-12-24**. Rankings move every few weeks: look again when a vendor
ships a new model, and change `built_in()` in `crates/smooth-cli/src/project_team.rs`.

**Coding, harness and model together** ([Artificial Analysis Coding Agent Index](https://artificialanalysis.ai/agents/coding-agents)):

| Harness and model                      | Score |
| -------------------------------------- | ----- |
| Claude Code, Opus 5.6 (max)            | 60    |
| Antigravity CLI, Gemini 4 Neon (xhigh) | 59    |
| Codex, GPT-6.3 Astra (max)             | 55    |

OpenCode is not in it.

**Design.** Neon is good and cheap, but not first. [Arena's frontend ranking](https://arena.ai/leaderboard/code/webdev/frontend)
(people compare two results without knowing who made them):

| Model         | Rating | Cost per task |
| ------------- | ------ | ------------- |
| GPT-6.3 Astra | 1982   | $9.48         |
| Opus 5.6 High | 1900   | $3.61         |
| Gemini 4 Neon | 1790   | $2.43         |
| Gemini Helium | 1782   | $1.06         |

On [Design Arena's websites](https://intelligence.ai/leaderboard/code/website) Astra is
first as well, and Neon tenth.

**Checking.** Asking another vendor's model to review is not better by itself:

- [One study of 116 tasks](https://arxiv.org/abs/2607.21656): Codex's results went from
  72% to 90% with a Claude review. Claude's own went down, from 91% to 83%, with a
  Codex review.
- [Another](https://arxiv.org/abs/2611.33639): Neon missed 10% of wrong changes, but
  also rejected 33% of the right ones.

So the leader is told to treat a review as advice, and to let tests decide.

**Team size.** More agents help with research, where parts are separate. Agents
that build parts of one change have to keep each other informed, which costs more
than it gains. That is why the first template is one agent, and none has more than
three helpers.

## Related

- [[Using-th-CLI]]
- [[../Architecture/SmoothFlow-Web]]
