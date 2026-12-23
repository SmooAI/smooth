#!/usr/bin/env sh
# Smooth installer — downloads the right binary for your platform.
# Usage: curl -fsSL https://raw.githubusercontent.com/SmooAI/smooth/main/install.sh | sh
set -e

REPO="SmooAI/smooth"
BIN_NAME="th"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"

# Detect platform. The names must match `asset_name` in
# .github/workflows/release.yml; scripts/install.test.sh checks that they do.
case "$(uname -s)" in
    Darwin) OS="macos" ;;
    Linux) OS="linux" ;;
    *)
        echo "Unsupported OS: $(uname -s). On Windows, run this inside WSL." >&2
        exit 1
        ;;
esac

case "$(uname -m)" in
    x86_64 | amd64) ARCH="x86_64" ;;
    arm64 | aarch64) ARCH="arm64" ;;
    *)
        echo "Unsupported architecture: $(uname -m)" >&2
        exit 1
        ;;
esac

if [ "$OS" = "macos" ] && [ "$ARCH" = "x86_64" ]; then
    echo "There is no prebuilt th for Intel Macs. Build from source: https://github.com/${REPO}#development" >&2
    exit 1
fi

ASSET="${BIN_NAME}-${OS}-${ARCH}.tar.gz"
# GitHub redirects this to the newest release, so there is no API call to be rate-limited.
URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"

echo "Installing the latest Smooth (${ASSET})..."
TMPDIR=$(mktemp -d)
trap 'rm -rf "$TMPDIR"' EXIT
if ! curl -fsSL "$URL" -o "${TMPDIR}/th.tar.gz"; then
    echo "Download failed: ${URL}" >&2
    exit 1
fi

# Extract
tar xzf "${TMPDIR}/th.tar.gz" -C "$TMPDIR"

# Install
mkdir -p "$INSTALL_DIR"
mv "${TMPDIR}/${BIN_NAME}" "${INSTALL_DIR}/${BIN_NAME}"
chmod +x "${INSTALL_DIR}/${BIN_NAME}"
# `smoo` is the same binary under its platform-CLI name (argv[0] dispatch,
# pearl th-fc32d9): `smoo <resource> <verb>` == `th smoo <resource> <verb>`.
ln -sfn "${INSTALL_DIR}/${BIN_NAME}" "${INSTALL_DIR}/smoo"

echo ""
echo "Smooth installed to ${INSTALL_DIR}/${BIN_NAME}"
echo ""

# Check PATH
if ! echo "$PATH" | grep -q "$INSTALL_DIR"; then
    echo "Add to your PATH:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    echo ""
fi

echo "Get started:"
echo "  th harness enable all   # wire th into Claude Code, Codex, OpenCode and Cursor"
echo "  th up                   # start Big Smooth, the local agent"
