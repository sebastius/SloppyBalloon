#!/bin/sh
# The licences of the core's Rust dependencies, for the apps' Licences screen:
# data/licences/dependencies.txt. Run it again when the dependencies change.
# Needs cargo-about (cargo install cargo-about, or brew install cargo-about).
set -e
cd "$(dirname "$0")/.."
command -v cargo-about >/dev/null || { echo "cargo-about is missing: cargo install cargo-about" >&2; exit 1; }
mkdir -p data/licences
cargo about generate --config tools/about.toml --manifest-path core/Cargo.toml \
    --fail -o data/licences/dependencies.txt tools/about.hbs
echo "data/licences/dependencies.txt: $(grep -c '^Used by:' data/licences/dependencies.txt) licences"
