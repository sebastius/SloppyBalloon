#!/usr/bin/env python3
"""Write flatpak/cargo-sources.json from core/Cargo.lock: every crate the core needs, so the
Flatpak can build it offline. Run it again whenever Cargo.lock changes:

    python3 tools/flatpak-cargo-sources.py

Only crates from crates.io (checksums from Cargo.lock); the build points cargo at them with
CARGO_HOME/config (written here too)."""
import json
import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOCK = os.path.join(ROOT, "core", "Cargo.lock")
OUT = os.path.join(ROOT, "flatpak", "cargo-sources.json")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"

with open(LOCK, "rb") as f:
    lock = tomllib.load(f)

sources = []
for pkg in sorted(lock["package"], key=lambda p: (p["name"], p["version"])):
    src = pkg.get("source")
    if src is None:   # the core itself
        continue
    if src != REGISTRY or "checksum" not in pkg:
        sys.exit(f"{pkg['name']} {pkg['version']}: only crates.io crates are handled ({src})")
    name, ver, chk = pkg["name"], pkg["version"], pkg["checksum"]
    dest = f"cargo/vendor/{name}-{ver}"
    sources.append({"type": "archive", "archive-type": "tar-gzip",
                    "url": f"https://static.crates.io/crates/{name}/{name}-{ver}.crate",
                    "sha256": chk, "dest": dest})
    sources.append({"type": "inline", "contents": json.dumps({"package": chk, "files": {}}),
                    "dest": dest, "dest-filename": ".cargo-checksum.json"})
sources.append({"type": "inline", "dest": "cargo", "dest-filename": "config",
                "contents": '[source.vendored-sources]\ndirectory = "cargo/vendor"\n\n'
                            '[source.crates-io]\nreplace-with = "vendored-sources"\n'})
with open(OUT, "w") as f:
    json.dump(sources, f, indent=1)
    f.write("\n")
print(f"{OUT}: {(len(sources) - 1) // 2} crates")
