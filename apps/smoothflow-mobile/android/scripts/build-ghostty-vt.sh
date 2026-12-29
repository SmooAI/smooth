#!/usr/bin/env bash
# Build libsmoothflow_vt.so — libghostty-vt plus the JNI bridge
# (app/src/main/cpp/ghostty_vt_jni.c) — for each Android ABI the app ships
# (th-ce191b). Output: android/.ghostty-vt/jniLibs/<abi>/libsmoothflow_vt.so
# (gitignored), which app/build.gradle.kts packages as a jniLibs source dir.
# Without it the app still builds and the Terminal tab falls back to snapshots.
#
# Why from source: Ghostty publishes no Android binaries. libghostty-vt is
# zero-dependency Zig and Ghostty's own CI builds it for aarch64/x86_64 Android
# with NDK r29, so this is `zig build -Demit-lib-vt` plus one clang link.
#
# Everything is pinned in ../ghostty-vt.lock: the ghostty commit (the same one
# iOS/macOS link), the Zig release (sha256-verified download), the NDK, and the
# API level. Idempotent: a stamp of the lock + bridge + this script
# short-circuits. Needs git, curl, and the Android SDK (ANDROID_HOME) or
# ANDROID_NDK_HOME; installs the pinned NDK with sdkmanager when missing.
#
#   scripts/build-ghostty-vt.sh            # arm64-v8a + x86_64
#   ABIS="x86_64" scripts/build-ghostty-vt.sh
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ANDROID_DIR="$(dirname "$HERE")"
LOCK="$ANDROID_DIR/ghostty-vt.lock"
BRIDGE="$ANDROID_DIR/app/src/main/cpp/ghostty_vt_jni.c"
WORK="${GHOSTTY_VT_WORK:-$ANDROID_DIR/.ghostty-vt}"
OUT="$WORK/jniLibs"
ABIS="${ABIS:-arm64-v8a x86_64}"

lockval() { awk -F= -v k="$1" '$1 == k { print $2; exit }' "$LOCK"; }
ghostty_repo="$(lockval ghostty_repo)"
ghostty_sha="$(lockval ghostty_sha)"
zig_version="$(lockval zig_version)"
ndk_version="$(lockval ndk_version)"
api="$(lockval android_api)"
[[ -n "$ghostty_repo" && -n "$ghostty_sha" && -n "$zig_version" && -n "$ndk_version" && -n "$api" ]] || { echo "error: $LOCK is incomplete" >&2; exit 1; }

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi | awk '{print $1}'; }
stamp_want="$(cat "$LOCK" "$BRIDGE" "$HERE/build-ghostty-vt.sh" | sha256 /dev/stdin) $ABIS"

complete() {
  [[ -f "$OUT/.stamp" && "$(cat "$OUT/.stamp")" == "$stamp_want" ]] || return 1
  for abi in $ABIS; do [[ -f "$OUT/$abi/libsmoothflow_vt.so" ]] || return 1; done
}
if complete; then
  echo "==> libsmoothflow_vt.so already built for: $ABIS (ghostty ${ghostty_sha:0:12})"
  exit 0
fi
mkdir -p "$WORK"

# --- host ---
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) zig_host=x86_64-linux ndk_host=linux-x86_64 ;;
  Linux-aarch64) zig_host=aarch64-linux ndk_host=linux-x86_64 ;;
  Darwin-arm64) zig_host=aarch64-macos ndk_host=darwin-x86_64 ;;
  Darwin-x86_64) zig_host=x86_64-macos ndk_host=darwin-x86_64 ;;
  *) echo "error: unsupported build host $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

# --- zig (pinned, sha256-verified) ---
ZIG_DIR="$WORK/zig-$zig_host-$zig_version"
ZIG="$ZIG_DIR/zig"
if [[ ! -x "$ZIG" ]]; then
  want="$(lockval "zig_sha256_$zig_host")"
  [[ -n "$want" ]] || { echo "error: no zig sha256 for $zig_host in $LOCK" >&2; exit 1; }
  echo "==> Fetching Zig $zig_version ($zig_host)"
  tmp="$(mktemp -d)"
  # ziglang.org asks automated downloads to prefer community mirrors (and it can
  # crawl: 11 minutes on a CI runner). Any mirror is fine — the sha256 is pinned.
  got=""
  for base in ${ZIG_MIRRORS:-https://pkg.machengine.org/zig https://zigmirror.hryx.net/zig https://ziglang.org/download}; do
    if curl -fsSL --retry 2 --retry-delay 2 --max-time 300 -o "$tmp/zig.tar.xz" "$base/$zig_version/zig-$zig_host-$zig_version.tar.xz"; then
      got="$(sha256 "$tmp/zig.tar.xz")"
      [[ "$got" == "$want" ]] && break
      echo "warning: zig from $base failed its checksum ($got); trying the next mirror" >&2
    fi
  done
  [[ "$got" == "$want" ]] || { echo "error: no mirror served Zig $zig_version with sha256 $want" >&2; exit 1; }
  tar -xJf "$tmp/zig.tar.xz" -C "$WORK"
  rm -rf "$tmp"
fi
[[ "$("$ZIG" version)" == "$zig_version" ]] || { echo "error: $ZIG is not Zig $zig_version" >&2; exit 1; }
# ghostty's build.zig shells out to `zig env`: the pinned zig must be first on PATH.
export PATH="$ZIG_DIR:$PATH"

# --- NDK ---
NDK="${ANDROID_NDK_HOME:-}"
if [[ -z "$NDK" || ! -d "$NDK" || "$(basename "$NDK")" != "$ndk_version" ]]; then
  sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  [[ -n "$sdk" ]] || { echo "error: set ANDROID_HOME (or ANDROID_NDK_HOME to NDK $ndk_version)" >&2; exit 1; }
  NDK="$sdk/ndk/$ndk_version"
  if [[ ! -d "$NDK" ]]; then
    sdkmanager="$(command -v sdkmanager || true)"
    [[ -n "$sdkmanager" ]] || sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
    echo "==> Installing NDK $ndk_version"
    # `yes` dies of SIGPIPE once sdkmanager exits; under pipefail that 141 would
    # fail a successful install, so only sdkmanager's status counts.
    { yes || true; } | "$sdkmanager" --sdk_root="$sdk" "ndk;$ndk_version" >/dev/null
  fi
fi
TC="$NDK/toolchains/llvm/prebuilt/$ndk_host/bin"
[[ -x "$TC/clang" ]] || { echo "error: no NDK clang at $TC" >&2; exit 1; }

# --- ghostty source at the pinned commit ---
SRC="$WORK/ghostty"
if [[ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)" != "$ghostty_sha" ]]; then
  echo "==> Fetching ghostty ${ghostty_sha:0:12}"
  rm -rf "$SRC"
  git init -q "$SRC"
  git -C "$SRC" remote add origin "$ghostty_repo"
  git -C "$SRC" fetch -q --depth 1 origin "$ghostty_sha"
  git -C "$SRC" -c advice.detachedHead=false checkout -q FETCH_HEAD
fi

# --- per ABI: zig build lib-vt, then link the bridge ---
for abi in $ABIS; do
  case "$abi" in
    arm64-v8a) zig_target=aarch64-linux-android clang_triple=aarch64-linux-android ;;
    x86_64) zig_target=x86_64-linux-android clang_triple=x86_64-linux-android ;;
    *) echo "error: unsupported ABI $abi" >&2; exit 1 ;;
  esac
  prefix="$WORK/out/$abi"
  echo "==> libghostty-vt for $abi (API $api)"
  (cd "$SRC" && ANDROID_NDK_HOME="$NDK" "$ZIG" build -Demit-lib-vt "-Dtarget=$zig_target.$api" -Doptimize=ReleaseFast --prefix "$prefix")
  mkdir -p "$OUT/$abi"
  "$TC/${clang_triple}${api}-clang" -shared -fPIC -O2 -Wall -Wextra -Werror \
    -I"$prefix/include" "$BRIDGE" "$prefix/lib/libghostty-vt.a" \
    -o "$OUT/$abi/libsmoothflow_vt.so" \
    -Wl,-z,max-page-size=16384 -Wl,--gc-sections -Wl,--exclude-libs,ALL -Wl,--no-undefined -lm
  "$TC/llvm-strip" --strip-unneeded "$OUT/$abi/libsmoothflow_vt.so"
  ls -l "$OUT/$abi/libsmoothflow_vt.so"
done
echo "$stamp_want" >"$OUT/.stamp"
