#!/bin/sh
# Install Sloppy Balloon for the current user (no root): ./install.sh
# Remove it again with:                           ./install.sh --uninstall
set -e
src="$(dirname "$(readlink -f "$0")")"
prefix="${PREFIX:-$HOME/.local}"
id=io.github.sebastius.Balloon

if [ "$1" = "--uninstall" ]; then
    rm -rf "$prefix/share/balloon" "$prefix/bin/balloon" \
        "$prefix/share/applications/$id.desktop" "$prefix/share/metainfo/$id.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$id.svg"
    echo "Sloppy Balloon removed. Settings stay in ~/.config/balloon."
    exit 0
fi

python3 -c "import sys; sys.path.insert(0, '$src'); from balloon.__main__ import check; e = check(); e and sys.exit(e)" \
    || { echo "Install the missing packages first (see README.md)."; exit 1; }

mkdir -p "$prefix/share/balloon" "$prefix/bin" "$prefix/share/applications" \
    "$prefix/share/metainfo" "$prefix/share/icons/hicolor/scalable/apps"
rm -rf "$prefix/share/balloon/balloon"
cp -r "$src/balloon" "$prefix/share/balloon/"
find "$prefix/share/balloon" -name __pycache__ -prune -exec rm -rf {} +
install -m 755 "$src/bin/balloon" "$prefix/bin/balloon"
install -m 644 "$src/balloon/data/$id.desktop" "$prefix/share/applications/"
sed -i "s|^Exec=balloon|Exec=$prefix/bin/balloon|" "$prefix/share/applications/$id.desktop"
install -m 644 "$src/balloon/data/$id.metainfo.xml" "$prefix/share/metainfo/"
install -m 644 "$src/balloon/data/icons/hicolor/scalable/apps/$id.svg" "$prefix/share/icons/hicolor/scalable/apps/"
gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
echo "Sloppy Balloon is installed: find it in Activities, or run $prefix/bin/balloon"
