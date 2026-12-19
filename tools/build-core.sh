#!/bin/sh
# Build the shared core (core/, Rust) and its Python bindings for the GTK app:
#   tools/build-core.sh            release build into balloon/_core/
#   tools/build-core.sh --debug    quicker build, for working on the core
# Needs cargo (https://rustup.rs). The Flatpak build calls this too (offline, vendored crates).
set -e
src="$(dirname "$(readlink -f "$0")")/.."
profile=release
[ "$1" = "--debug" ] && profile=debug
out="${CORE_OUT:-$src/balloon/_core}"
cd "$src/core"
if [ "$profile" = release ]; then cargo build --release $CARGO_FLAGS; else cargo build $CARGO_FLAGS; fi
lib="target/$profile/libballoon_core.so"
rm -rf "$out"
mkdir -p "$out"
if [ "$profile" = release ]; then
    cargo run --release $CARGO_FLAGS --bin uniffi-bindgen -- generate --library "$lib" --language python --out-dir "$out" >/dev/null
else
    cargo run $CARGO_FLAGS --bin uniffi-bindgen -- generate --library "$lib" --language python --out-dir "$out" >/dev/null
fi
install -m 755 "$lib" "$out/"
echo '"""Made by tools/build-core.sh: the core (Rust) and its bindings. Not in git."""' > "$out/__init__.py"
echo "core built ($profile) into $out"
