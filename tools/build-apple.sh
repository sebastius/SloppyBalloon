#!/bin/sh
# Builds the core for the Apple apps, on a Mac with Xcode and rustup:
#   - a static library for the iPhone, the iPhone simulator and the Mac (Apple silicon: the
#     Mac's own and the iPhone app's on the Mac, Catalyst), together as
#     apple/BalloonCore/balloon_coreFFI.xcframework;
#   - the Swift bindings, as apple/BalloonCore/Sources/BalloonCore/balloon_core.swift.
# After that, apple/BalloonCore is a Swift package that an app adds as a local package.
#
#   tools/build-apple.sh           optimised, as for a release (slow: link-time optimisation)
#   tools/build-apple.sh --debug   quicker, for working on the app
#   tools/build-apple.sh --sim     quicker still: for the iPhone simulator only, optimised but
#                                  without debug information (it takes gigabytes)
#   tools/build-apple.sh --phone   the same, for an iPhone itself, the simulator and the Mac
#                                  (Catalyst)
set -eu

cd "$(dirname "$0")/.."
root=$PWD
pkg=$root/apple/BalloonCore
work=$root/apple/build

profile=release
cargo_flags=--release
targets="aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-ios-macabi aarch64-apple-darwin"
if [ "${1:-}" = "--debug" ] || [ "${1:-}" = "--sim" ] || [ "${1:-}" = "--phone" ]; then
    profile=debug
    cargo_flags=
fi
if [ "${1:-}" = "--sim" ] || [ "${1:-}" = "--phone" ]; then
    targets="aarch64-apple-ios-sim"
    # an iPhone, and its simulator alongside (one XCFramework for both)
    [ "$1" = "--phone" ] && targets="aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-ios-macabi"
    export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
    # the core itself optimised too (its dependencies always are): drawing the comic in an
    # unoptimised core makes switching channels slow
    export CARGO_PROFILE_DEV_OPT_LEVEL=2
fi

for tool in cargo rustup xcodebuild; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool is missing: install Xcode (App Store) and Rust (https://rustup.rs)" >&2
        exit 1
    fi
done

rustup target add $targets

# the oldest systems the app supports
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export MACOSX_DEPLOYMENT_TARGET=14.0

cd core
for target in $targets; do
    echo "== core for $target ($profile)"
    # shellcheck disable=SC2086
    cargo rustc --lib $cargo_flags --target "$target" --crate-type staticlib
done
lib() { echo "$root/core/target/$1/$profile/libballoon_core.a"; }

echo "== Swift bindings"
rm -rf "$work"
mkdir -p "$work/headers" "$pkg/Sources/BalloonCore"
# the bindings come from the metadata in the library itself
meta=aarch64-apple-darwin
case "$targets" in *darwin*) ;; *) meta=${targets%% *} ;; esac
if ! cargo run --quiet --bin uniffi-bindgen -- generate --library "$(lib $meta)" \
        --language swift --out-dir "$work/swift"; then
    # older tools cannot read a static library: use a dynamic one for this
    cargo build --lib
    cargo run --quiet --bin uniffi-bindgen -- generate --library target/debug/libballoon_core.dylib \
        --language swift --out-dir "$work/swift"
fi
cp "$work/swift/balloon_coreFFI.h" "$work/headers/"
cp "$work/swift/balloon_coreFFI.modulemap" "$work/headers/module.modulemap"
cp "$work/swift/balloon_core.swift" "$pkg/Sources/BalloonCore/"

echo "== XCFramework"
rm -rf "$pkg/balloon_coreFFI.xcframework"
set --
for target in $targets; do
    set -- "$@" -library "$(lib "$target")" -headers "$work/headers"
done
xcodebuild -create-xcframework "$@" -output "$pkg/balloon_coreFFI.xcframework"

echo "== done: $pkg"
