#!/usr/bin/env bash
# Put the release programs into the package people install: a tarball with an
# installer script on Linux, a setup program on Windows (Git Bash).
#
#   packaging/package.sh <folder with smoothflow> <folder with smooth-daemon and th> <out>
#
# Prints the package's path.
set -euo pipefail

app=$(cd "$1" && pwd)
engine=$(cd "$2" && pwd)
mkdir -p "$3"
out=$(cd "$3" && pwd)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
mac=$repo/apps/smoothflow/Resources

exe=''
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) exe=.exe ;; esac
version=$("$app/smoothflow$exe" --version | tr -d '\r' | cut -d' ' -f2)
[ -n "$version" ] || { echo "smoothflow --version said nothing" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
name=SmoothFlow-$version
files=$work/$name
mkdir -p "$files/licenses"
install -m 755 "$app/smoothflow$exe" "$engine/smooth-daemon$exe" "$engine/th$exe" "$files/"
install -m 644 "$repo/LICENSE" "$files/licenses/LICENSE"
install -m 644 "$mac/Fonts/JetBrainsMono-NerdFont-OFL.txt" "$files/licenses/"

if [ -n "$exe" ]; then
    iscc=$(command -v iscc || true)
    for dir in "/c/Program Files (x86)/Inno Setup 6" "/c/Program Files/Inno Setup 6" "${LOCALAPPDATA:-}/Programs/Inno Setup 6"; do
        [ -n "$iscc" ] || [ ! -f "$dir/ISCC.exe" ] || iscc=$dir/ISCC.exe
    done
    [ -n "$iscc" ] || { echo "Inno Setup 6 (ISCC.exe) is not installed" >&2; exit 1; }
    # Its switches start with a slash, which Git Bash takes for paths.
    MSYS2_ARG_CONV_EXCL='*' "$iscc" /Qp "/DVersion=$version" "/DFiles=$(cygpath -w "$files")" "/O$(cygpath -w "$out")" "$(cygpath -w "$here/windows.iss")" >&2
    echo "$out/$name-windows-x86_64.exe"
else
    install -m 755 "$here/install.sh" "$files/"
    install -m 644 "$here/ai.smoo.smoothflow.desktop" "$files/"
    install -m 644 "$here/icon.png" "$files/icon.png"
    install -m 644 "$mac/icon-source.svg" "$files/icon.svg"
    system=$(uname -s | tr '[:upper:]' '[:lower:]' | sed s/darwin/macos/)-$(uname -m | sed s/arm64/aarch64/)
    tar -C "$work" --exclude '._*' -czf "$out/$name-$system.tar.gz" "$name"
    echo "$out/$name-$system.tar.gz"
fi
