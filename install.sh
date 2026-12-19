#!/bin/sh
# Install Sloppy Balloon for the current user (no root): ./install.sh
# Remove it again with:                                 ./install.sh --uninstall
# Needs Rust (https://rustup.rs) and the development files of GTK 4, libadwaita and libsecret
# (see README.md).
set -e
src="$(dirname "$(readlink -f "$0")")"
prefix="${PREFIX:-$HOME/.local}"
id=io.github.sebastius.SloppyBalloon
old=io.github.sebastius.Balloon   # the app's id before it was renamed
share="$prefix/share/sloppy-balloon"

# what earlier versions installed: the Python code (logs can share its folder, so only the code goes)
remove_old() {
    rm -rf "$prefix/share/balloon/balloon" "$prefix/bin/balloon" \
        "$prefix/share/applications/$old.desktop" "$prefix/share/metainfo/$old.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$old.svg" "$share/balloon"
    rmdir "$prefix/share/balloon" 2>/dev/null || true
}

if [ "$1" = "--uninstall" ]; then
    remove_old
    rm -rf "$share/art" "$share/icons" "$prefix/bin/sloppy-balloon" \
        "$prefix/share/applications/$id.desktop" "$prefix/share/metainfo/$id.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$id.svg"
    rmdir "$share" 2>/dev/null || true
    echo "Sloppy Balloon removed. Settings stay in ~/.config/sloppy-balloon."
    exit 0
fi

[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
command -v cargo >/dev/null || { echo "Install Rust first (https://rustup.rs): the app is written in it."; exit 1; }
for lib in gtk4 libadwaita-1 libsecret-1; do
    pkg-config --exists "$lib" 2>/dev/null || {
        echo "The development files of $lib are missing; install them first (see README.md)."; exit 1; }
done
cargo build --release --manifest-path "$src/app/Cargo.toml"

remove_old
mkdir -p "$share" "$prefix/bin" "$prefix/share/applications" \
    "$prefix/share/metainfo" "$prefix/share/icons/hicolor/scalable/apps"
rm -rf "$share/art" "$share/icons"
cp -r "$src/data/art" "$src/data/icons" "$share/"
install -m 755 "$src/app/target/release/sloppy-balloon" "$prefix/bin/sloppy-balloon"
install -m 644 "$src/data/$id.desktop" "$prefix/share/applications/"
sed -i "s|^Exec=sloppy-balloon|Exec=$prefix/bin/sloppy-balloon|" "$prefix/share/applications/$id.desktop"
install -m 644 "$src/data/$id.metainfo.xml" "$prefix/share/metainfo/"
install -m 644 "$src/data/icons/hicolor/scalable/apps/$id.svg" "$prefix/share/icons/hicolor/scalable/apps/"
gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
echo "Sloppy Balloon is installed: find it in Activities, or run $prefix/bin/sloppy-balloon"
