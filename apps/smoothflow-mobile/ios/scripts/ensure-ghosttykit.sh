#!/usr/bin/env bash
# Fetch the pinned prebuilt GhosttyKit.xcframework into ios/Vendor/ (gitignored)
# for the SmoothFlow iOS terminal (th-a33f6a).
#
# Same fetch as apps/smoothflow/scripts/ensure-ghosttykit.sh (which adapted
# cmux's, MIT): download-only, we never build ghostty from source, and we
# refuse anything whose sha256 is not the one pinned in ghosttykit.lock.
# Idempotent; a matching stamp file short-circuits. Only the two iOS slices are
# kept — the macOS one is ~130 MB this app never links.
#
# Runs from CI BEFORE xcodegen, and again as the target's pre-build phase so a
# local build or the release lane can never link a missing/stale archive.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IOS_DIR="$(dirname "$HERE")"
LOCK="$IOS_DIR/../../smoothflow/scripts/ghosttykit.lock" # the Mac app's: one pin for both
DEST="$IOS_DIR/Vendor/GhosttyKit.xcframework"
STAMP="$DEST/.ghostty_sha"
SLICES=(ios-arm64 ios-arm64-simulator)

# Plain awk reads: macOS runners' /bin/bash is 3.2, where `source <(...)` misbehaves.
lockval() { awk -F= -v k="$1" '$1 == k { print $2; exit }' "$LOCK"; }
ghostty_sha="$(lockval ghostty_sha)"
tar_sha256="$(lockval tar_sha256)"
flavor="$(lockval flavor)"
[[ -n "$ghostty_sha" && -n "$tar_sha256" && -n "$flavor" ]] || { echo "error: $LOCK is missing ghostty_sha/tar_sha256/flavor" >&2; exit 1; }

complete() {
  [[ -f "$STAMP" && "$(cat "$STAMP")" == "$ghostty_sha" ]] || return 1
  for s in "${SLICES[@]}"; do [[ -f "$DEST/$s/libghostty-internal.a" && -f "$DEST/$s/Headers/ghostty.h" ]] || return 1; done
}

if complete; then
  echo "==> GhosttyKit.xcframework already at $ghostty_sha"
  exit 0
fi

URL="https://github.com/manaflow-ai/ghostty/releases/download/xcframework-${ghostty_sha}-${flavor}/GhosttyKit.xcframework.tar.gz"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "==> Fetching GhosttyKit.xcframework for ${ghostty_sha:0:12}..."
curl -fsSL --retry 3 --retry-delay 2 -o "$TMP/gk.tar.gz" "$URL"
actual="$(shasum -a 256 "$TMP/gk.tar.gz" | awk '{print $1}')"
if [[ "$actual" != "$tar_sha256" ]]; then
  echo "error: GhosttyKit checksum mismatch (expected $tar_sha256, got $actual)" >&2
  exit 1
fi
# Extract only what this app links (the macOS slice would be ~130 MB of dead weight).
tar --no-same-owner -xzf "$TMP/gk.tar.gz" -C "$TMP" GhosttyKit.xcframework/Info.plist "${SLICES[@]/#/GhosttyKit.xcframework/}"
rm -f "$TMP/gk.tar.gz"
[[ -d "$TMP/GhosttyKit.xcframework" ]] || { echo "error: archive did not contain GhosttyKit.xcframework" >&2; exit 1; }
for s in "${SLICES[@]}"; do
  [[ -f "$TMP/GhosttyKit.xcframework/$s/libghostty-internal.a" ]] || { echo "error: archive has no $s slice" >&2; exit 1; }
  # Xcode 26 can fail to resolve symbols from a prebuilt static archive until
  # the ranlib index is refreshed after extraction (cmux hit this; so did the Mac app).
  "$(xcrun --find ranlib)" "$TMP/GhosttyKit.xcframework/$s/libghostty-internal.a"
done
mkdir -p "$IOS_DIR/Vendor"
rm -rf "$DEST"
mv "$TMP/GhosttyKit.xcframework" "$DEST"
echo "$ghostty_sha" > "$STAMP"
echo "==> Installed $DEST"
