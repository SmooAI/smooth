#!/usr/bin/env bash
# smooth-agent UserPromptSubmit hook.
#
# Fires ONCE per session, with the first prompt, when the task is known. Says two
# things, each only where it applies:
#   - in a repo: put the work on a pearl, so that it shows in SmoothFlow. Codex and
#     Antigravity hear the same from `th` (TRACK in mail_delivery.rs).
#   - registered at startup under a placeholder by register-agent.sh: take a name
#     that says what the task is. An agent started with a name keeps it.
# stdout from a UserPromptSubmit hook is injected as context.
#
# The JSON payload on stdin has session_id and cwd. State is in
# ~/.smooth/agent-sessions: `<session_id>` holds the handle, `<session_id>.nudged`
# says that this has fired, and `<session_id>.named` that th started the agent with
# its name.
set -euo pipefail

command -v jq >/dev/null 2>&1 || exit 0

INPUT="$(cat 2>/dev/null || true)"
[ -n "$INPUT" ] || exit 0

session_id="$(printf '%s' "$INPUT" | jq -r '.session_id // empty' 2>/dev/null || true)"
case "$session_id" in '' | *[!A-Za-z0-9_-]*) exit 0 ;; esac
cwd="$(printf '%s' "$INPUT" | jq -r '.cwd // empty' 2>/dev/null || true)"

state_file="${SMOOTH_AGENT_SESSIONS_DIR:-$HOME/.smooth/agent-sessions}/$session_id"
nudged_file="$state_file.nudged"

[ -f "$nudged_file" ] && exit 0

handle="$(cat "$state_file" 2>/dev/null || true)"
# Neither registered nor started by th: th is not here.
[ -n "$handle" ] || [ -n "${SMOOTH_AGENT_HANDLE:-}" ] || exit 0

# Mark before saying it, so a second run can't repeat it. Without the mark it
# would come with every prompt.
mkdir -p "$(dirname "$nudged_file")" 2>/dev/null || true
touch "$nudged_file" 2>/dev/null || exit 0

if [ -z "${SMOOTH_AGENT_HANDLE:-}" ] && [ ! -f "$state_file.named" ]; then
    echo "th-mail: you are registered on the bus under the placeholder handle '$handle'. Now that you know the task, pick a concise task-meaningful handle (lowercase-kebab, e.g. 'fix-auth-refresh') and run 'th agent rename --from $handle --to <new-handle>' — this carries your mail over and you won't be asked again."
fi
if git -C "${cwd:-.}" rev-parse --git-dir >/dev/null 2>&1; then
    echo "Your user follows the work in SmoothFlow, by pearl. Unless it is only a question or a one-line fix, find its pearl (th pearls list --status=open) or make one (th pearls create --title=\"…\" --description=\"…\"), then claim it: th pearls update <id> --status=in_progress. Is it part of a bigger goal in th project list? Then put it there: th project add <project> <pearl>. Close it when the work is done: th pearls close <id>. Plans and findings worth reading later belong in a Markdown file: your user sees the ones you write."
fi
exit 0
