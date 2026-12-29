#!/bin/sh
# Install SmoothFlow for you alone, from the folder this script is in. No root.
#
#   ./install.sh               install, or go to this version
#   ./install.sh --uninstall   remove it; ~/.smooth with your sessions stays
#
# Every version has a folder of its own, `current` is the one that starts, and
# SmoothFlow's own updates use the same layout (src/install.rs).
set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
data=${XDG_DATA_HOME:-$HOME/.local/share}
root=$data/smoothflow
bin=$HOME/.local/bin
entry=$data/applications/ai.smoo.smoothflow.desktop
icons=$data/icons/hicolor

# The desktop looks again; not every system has these.
refresh() {
    update-desktop-database -q "$data/applications" 2>/dev/null || true
    gtk-update-icon-cache -q -t "$icons" 2>/dev/null || true
}

if [ "${1:-}" = --uninstall ]; then
    if [ "$(readlink "$bin/smoothflow" 2>/dev/null)" = "$root/current/smoothflow" ]; then rm -f "$bin/smoothflow"; fi
    rm -f "$entry" "$icons/256x256/apps/ai.smoo.smoothflow.png" "$icons/scalable/apps/ai.smoo.smoothflow.svg" "$root/current"
    rm -rf "$root/versions" "$root/downloads"
    rmdir "$root" 2>/dev/null || true
    refresh
    echo "SmoothFlow is removed. Your projects and sessions are still in ~/.smooth."
    exit 0
fi

# A program that can't start here says so before anything is changed.
for program in smoothflow smooth-daemon th; do
    if ! "$here/$program" --version >/dev/null 2>&1; then
        echo "SmoothFlow can't run on this system: $program doesn't start." >&2
        "$here/$program" --version 2>&1 | head -5 >&2 || true
        ldd "$here/$program" 2>/dev/null | grep 'not found' >&2 || true
        exit 1
    fi
done
version=$("$here/smoothflow" --version | cut -d' ' -f2)

new=$root/versions/$version
if [ "$here" != "$new" ]; then
    mkdir -p "$root/versions"
    rm -rf "$root/versions/.old-new-$version" "$root/versions/.old-$version"
    cp -R "$here" "$root/versions/.old-new-$version"
    # A running copy keeps the files it has open.
    if [ -e "$new" ]; then mv "$new" "$root/versions/.old-$version"; fi
    mv "$root/versions/.old-new-$version" "$new"
    rm -rf "$root/versions/.old-$version"
fi
ln -sfn "versions/$version" "$root/current"

mkdir -p "$bin" "$data/applications" "$icons/256x256/apps" "$icons/scalable/apps"
if [ -e "$bin/smoothflow" ] && [ ! -L "$bin/smoothflow" ]; then
    echo "$bin/smoothflow is another program and stays as it is." >&2
else
    ln -sfn "$root/current/smoothflow" "$bin/smoothflow"
fi
cp "$new/icon.png" "$icons/256x256/apps/ai.smoo.smoothflow.png"
cp "$new/icon.svg" "$icons/scalable/apps/ai.smoo.smoothflow.svg"
# Quoted as the desktop entry format wants it.
program=$(printf '"%s"' "$root/current/smoothflow" | sed 's/[&|\\]/\\&/g')
sed "s|@PROGRAM@|$program|" "$new/ai.smoo.smoothflow.desktop" >"$entry"
refresh

echo "SmoothFlow $version is installed. Start it from your applications, or with: smoothflow"
case ":$PATH:" in *":$bin:"*) ;; *) echo "($bin isn't on your PATH.)" ;; esac
