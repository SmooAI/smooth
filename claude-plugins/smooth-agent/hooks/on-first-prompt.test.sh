#!/usr/bin/env bash
# Self-check for on-first-prompt.sh. Run: bash claude-plugins/smooth-agent/hooks/on-first-prompt.test.sh
set -uo pipefail
hook="$(cd "$(dirname "$0")" && pwd)/on-first-prompt.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export SMOOTH_AGENT_SESSIONS_DIR="$tmp/state"
unset SMOOTH_AGENT_HANDLE
mkdir -p "$tmp/state" "$tmp/plain" "$tmp/repo"
git -C "$tmp/repo" init -q
fail=0

# expect <what> <said> <word> <yes|no>
expect() {
    local got=no
    case "$2" in *"$3"*) got=yes ;; esac
    [ "$got" = "$4" ] && return
    echo "FAIL: $1 (looked for '$3', expected $4)"
    fail=1
}
run() { printf '{"session_id":"%s","cwd":"%s"}' "$1" "$tmp/$2" | bash "$hook"; }

echo cc-a >"$tmp/state/s1"
said="$(run s1 repo)"
expect 'a new session is asked for a name' "$said" 'th agent rename --from cc-a' yes
expect 'and for a pearl' "$said" 'th pearls update <id>' yes
expect 'only once' "$(run s1 repo)" 'th' no

echo cc-b >"$tmp/state/s2"
said="$(run s2 plain)"
expect 'outside a repo a name is still asked for' "$said" 'th agent rename' yes
expect 'but no pearl' "$said" 'pearl' no

said="$(SMOOTH_AGENT_HANDLE=fix-login run s3 repo)"
expect 'an agent with a name keeps it' "$said" 'rename' no
expect 'and is asked for a pearl' "$said" 'th pearls update <id>' yes
expect 'only once too' "$(SMOOTH_AGENT_HANDLE=fix-login run s3 repo)" 'pearl' no

echo fix-search >"$tmp/state/s6"
touch "$tmp/state/s6.named"
said="$(run s6 repo)"
expect 'an agent th spawned keeps its name' "$said" 'rename' no
expect 'and is asked for a pearl' "$said" 'th pearls update <id>' yes
expect 'and told about projects' "$said" 'th project add' yes

expect 'without th nothing is said' "$(run s4 repo)" 'th' no
expect 'an id that is a path is refused' "$(SMOOTH_AGENT_HANDLE=x run ../s5 repo)" 'th' no

[ "$fail" = 0 ] && echo 'on-first-prompt: all passed'
exit "$fail"
