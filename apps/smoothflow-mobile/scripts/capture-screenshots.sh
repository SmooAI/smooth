#!/usr/bin/env bash
# Take apps/smoothflow-mobile/screenshots/ios-{sessions,session}.png again, from
# UITests/SmoothFlowScreenshotTests against the mock server's seed, on a simulator
# (SIM_NAME, default "iPhone 17 Pro") with its status bar pinned to 9:41.
#
# Starts `node mock/server.mjs $MOCK_PORT` (default 8787) unless something already
# listens there, and stops only the server it started.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(dirname "$HERE")"
OUT="$APP_DIR/screenshots"
PORT="${MOCK_PORT:-8787}"
MOCK_PID=""
cleanup() { if [ -n "$MOCK_PID" ]; then kill "$MOCK_PID" 2>/dev/null || true; fi; }
trap cleanup EXIT

start_mock() {
    if nc -z 127.0.0.1 "$PORT" 2>/dev/null; then
        echo "mock: something already listens on :$PORT — using it"
        return
    fi
    node "$APP_DIR/mock/server.mjs" "$PORT" >"${TMPDIR:-/tmp}/smoothflow-mock-$PORT.log" 2>&1 &
    MOCK_PID=$!
    for _ in $(seq 1 50); do
        nc -z 127.0.0.1 "$PORT" 2>/dev/null && return
        sleep 0.2
    done
    echo "mock: never listened on :$PORT — see ${TMPDIR:-/tmp}/smoothflow-mock-$PORT.log" >&2
    exit 1
}

beautify() {
    if command -v xcbeautify >/dev/null; then xcbeautify; else cat; fi
}

capture_ios() {
    local sim="${SIM_NAME:-iPhone 17 Pro}"
    local udid
    udid=$(xcrun simctl list devices available -j | jq -r --arg n "$sim" '[.devices[][] | select(.name == $n)][0].udid // empty')
    [ -n "$udid" ] || { echo "ios: simulator '$sim' not installed (set SIM_NAME)" >&2; exit 1; }
    xcrun simctl boot "$udid" 2>/dev/null || true
    xcrun simctl bootstatus "$udid" -b >/dev/null
    xcrun simctl status_bar "$udid" override --time 9:41 --batteryState charged --batteryLevel 100 --wifiBars 3 --cellularBars 4

    local shots
    shots=$(mktemp -d)
    (
        cd "$APP_DIR/ios"
        scripts/ensure-ghosttykit.sh
        xcodegen generate >/dev/null
        TEST_RUNNER_SCREENSHOT_DIR="$shots" \
            TEST_RUNNER_SMOOTHFLOW_MOCK_URL="ws://127.0.0.1:$PORT/ws" \
            xcodebuild test \
            -scheme SmoothFlow \
            -destination "id=$udid" \
            -only-testing:SmoothFlowUITests/SmoothFlowScreenshotTests \
            CODE_SIGNING_ALLOWED=NO | beautify
    )
    xcrun simctl status_bar "$udid" clear
    copy_shots "$shots" ios
}

# Copies <platform>-*.png from $1 into screenshots/, failing if a screen is missing.
copy_shots() {
    local from="$1" platform="$2"
    for screen in sessions session; do
        local png="$from/$platform-$screen.png"
        [ -s "$png" ] || { echo "$platform: the test wrote no $platform-$screen.png" >&2; exit 1; }
        cp "$png" "$OUT/"
        echo "wrote screenshots/$platform-$screen.png"
    done
    rm -rf "$from"
}

start_mock
capture_ios
