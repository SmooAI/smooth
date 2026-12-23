#!/usr/bin/env bash
# install.sh must ask for exactly the assets release.yml publishes. It once
# asked for Rust target triples while the release shipped `th-macos-arm64`, so
# every curl install 404'd. Offline: `uname` and `curl` are stubs.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/payload"

printf '#!/bin/sh\necho fake-th\n' >"$tmp/payload/th"
tar czf "$tmp/th.tar.gz" -C "$tmp/payload" th

cat >"$tmp/bin/uname" <<'STUB'
#!/bin/sh
case "$1" in -s) echo "$FAKE_OS" ;; -m) echo "$FAKE_ARCH" ;; esac
STUB
cat >"$tmp/bin/curl" <<'STUB'
#!/bin/sh
out=""; url=""
while [ $# -gt 0 ]; do
    case "$1" in -o) out="$2"; shift ;; http*) url="$1" ;; esac
    shift
done
echo "$url" >"$FAKE_URL_LOG"
[ -z "${FAKE_CURL_FAIL:-}" ] || exit 22
cp "$FAKE_TARBALL" "$out"
STUB
chmod +x "$tmp/bin/uname" "$tmp/bin/curl"

fail() { echo "✗ $*" >&2; exit 1; }

run() { # run <os> <arch>
    rm -rf "$tmp/dest" "$tmp/url"
    FAKE_OS="$1" FAKE_ARCH="$2" FAKE_URL_LOG="$tmp/url" FAKE_TARBALL="$tmp/th.tar.gz" \
        INSTALL_DIR="$tmp/dest" PATH="$tmp/bin:$PATH" sh "$root/install.sh" >"$tmp/log" 2>&1
}

requested=""
for platform in "Darwin arm64" "Linux x86_64" "Linux aarch64"; do
    read -r os arch <<<"$platform"
    run "$os" "$arch" || fail "$platform: installer failed: $(cat "$tmp/log")"
    [ "$("$tmp/dest/th")" = "fake-th" ] || fail "$platform: th was not installed"
    [ -L "$tmp/dest/smoo" ] || fail "$platform: smoo symlink missing"
    requested+="$(basename "$(cat "$tmp/url")")"$'\n'
done

published="$(grep -oE 'asset_name: th-[a-z0-9_-]+\.tar\.gz' "$root/.github/workflows/release.yml" | sed 's/asset_name: //' | sort -u)"
[ "$(printf '%s' "$requested" | sort -u)" = "$published" ] ||
    fail "installer asks for: ${requested//$'\n'/ } but release.yml publishes: ${published//$'\n'/ }"

if run Darwin x86_64; then fail "Intel Mac must be refused: no asset exists"; fi
if run MINGW64_NT x86_64; then fail "Windows must be refused"; fi
if FAKE_CURL_FAIL=1 run Linux x86_64; then fail "a failed download must exit non-zero"; fi
[ ! -e "$tmp/dest/th" ] || fail "a failed download must not leave a th behind"

echo "✓ install.sh matches the published release assets"
