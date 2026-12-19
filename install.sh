#!/bin/sh
# Install Sloppy Balloon for the current user (no root): ./install.sh
# Remove it again with:                                 ./install.sh --uninstall
set -e
src="$(dirname "$(readlink -f "$0")")"
prefix="${PREFIX:-$HOME/.local}"
id=io.github.sebastius.SloppyBalloon
old=io.github.sebastius.Balloon   # the app's id before it was renamed

# the code lives in share/<dir>/balloon; logs can share that folder, so only the code goes
remove_old() {
    rm -rf "$prefix/share/balloon/balloon" "$prefix/bin/balloon" \
        "$prefix/share/applications/$old.desktop" "$prefix/share/metainfo/$old.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$old.svg"
    rmdir "$prefix/share/balloon" 2>/dev/null || true
}

if [ "$1" = "--uninstall" ]; then
    remove_old
    rm -rf "$prefix/share/sloppy-balloon/balloon" "$prefix/bin/sloppy-balloon" \
        "$prefix/share/applications/$id.desktop" "$prefix/share/metainfo/$id.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$id.svg"
    rmdir "$prefix/share/sloppy-balloon" 2>/dev/null || true
    echo "Sloppy Balloon removed. Settings stay in ~/.config/sloppy-balloon."
    exit 0
fi

python3 -c "import sys; sys.path.insert(0, '$src'); from balloon.__main__ import check; e = check(); e and sys.exit(e)" \
    || { echo "Install the missing packages first (see README.md)."; exit 1; }

# the shared core (Rust): built here, needs cargo (https://rustup.rs)
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
command -v cargo >/dev/null || { echo "Install Rust first (https://rustup.rs): the core is written in it."; exit 1; }
"$src/tools/build-core.sh"

remove_old
mkdir -p "$prefix/share/sloppy-balloon" "$prefix/bin" "$prefix/share/applications" \
    "$prefix/share/metainfo" "$prefix/share/icons/hicolor/scalable/apps"
rm -rf "$prefix/share/sloppy-balloon/balloon"
cp -r "$src/balloon" "$prefix/share/sloppy-balloon/"
find "$prefix/share/sloppy-balloon" -name __pycache__ -prune -exec rm -rf {} +
install -m 755 "$src/bin/sloppy-balloon" "$prefix/bin/sloppy-balloon"
install -m 644 "$src/balloon/data/$id.desktop" "$prefix/share/applications/"
sed -i "s|^Exec=sloppy-balloon|Exec=$prefix/bin/sloppy-balloon|" "$prefix/share/applications/$id.desktop"
install -m 644 "$src/balloon/data/$id.metainfo.xml" "$prefix/share/metainfo/"
install -m 644 "$src/balloon/data/icons/hicolor/scalable/apps/$id.svg" "$prefix/share/icons/hicolor/scalable/apps/"
gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
echo "Sloppy Balloon is installed: find it in Activities, or run $prefix/bin/sloppy-balloon"
