#!/usr/bin/env python3
"""Write flatpak/cargo-sources.json from core/Cargo.lock and app/Cargo.lock: every crate the
core and the app need, so the Flatpak can build them offline. Run it again whenever a
Cargo.lock changes:

    python3 tools/flatpak-cargo-sources.py

Only crates from crates.io (checksums from Cargo.lock); the build points cargo at them with
CARGO_HOME/config (written here too)."""
import json
import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOCKS = [os.path.join(ROOT, d, "Cargo.lock") for d in ("core", "app")]
OUT = os.path.join(ROOT, "flatpak", "cargo-sources.json")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"

packages = {}
for path in LOCKS:
    with open(path, "rb") as f:
        for pkg in tomllib.load(f)["package"]:
            packages[(pkg["name"], pkg["version"])] = pkg

sources = []
for _, pkg in sorted(packages.items()):
    src = pkg.get("source")
    if src is None:   # the core and the app themselves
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
