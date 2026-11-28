#!/usr/bin/env bash
# The workspace packages a set of changed files can affect: each file's own package and every package that depends on
# it. Reads paths (one per line, relative to the repository root) on stdin and prints `all` (a file every package
# builds with: Cargo.toml, Cargo.lock, the toolchain, a lint config), the affected package names one per line, or
# nothing when no file is part of a build (docs, the tracker, hooks, scripts other than the checks). With --others,
# the workspace's other packages instead, for `cargo --workspace --exclude` (which, unlike `-p`, keeps a selection
# valid for every target filter).
# usage: git diff --cached --name-only | scripts/affected.sh [--others]
set -euo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1
# shellcheck source=scripts/pinned-toolchain.sh
source scripts/pinned-toolchain.sh
others=${1:-}
files=$(cat)
[ -n "$files" ] || exit 0
"$cargo" metadata --format-version 1 --no-deps --offline 2>/dev/null |
  python3 -I -c '
import json, os, re, sys
meta, files = json.load(sys.stdin), sys.argv[1].splitlines()
root = meta["workspace_root"]
dirs = {os.path.relpath(os.path.dirname(p["manifest_path"]), root): p["name"] for p in meta["packages"]}
members = set(dirs.values())
everything = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml", "deny.toml", ".cargo/")
# Files a package compiles in or reads from outside its own folder: include_str!/include_bytes! (relative to the
# source file) and concat!(env!("CARGO_MANIFEST_DIR"), "...") (relative to the package).
include = re.compile(r"include_(?:str|bytes)!\(\s*\"([^\"]+)\"")
manifest = re.compile(r"env!\(\"CARGO_MANIFEST_DIR\"\)\s*,\s*\"([^\"]+)\"")
outside = {}
for d, name in dirs.items():
    for here, _, names in os.walk(d):
        for n in (n for n in names if n.endswith(".rs")):
            text = open(os.path.join(here, n)).read()
            paths = [os.path.join(here, p) for p in include.findall(text)]
            paths += [os.path.join(d, p.lstrip("/")) for p in manifest.findall(text)]
            for p in (os.path.normpath(p) for p in paths):
                if not p.startswith(d + "/"):
                    outside.setdefault(p, set()).add(name)
# CI skips these paths (.github/workflows/ci.yml, paths-ignore): no build may read from them.
for p, names in outside.items():
    if p.startswith(("docs/", "backlog/")) or p.endswith(".md"):
        who = ", ".join(sorted(names))
        sys.exit(f"affected.sh: {who} reads {p}, which CI skips; move it into the package")
touched = set()
for f in files:
    if f.startswith(everything):
        print("" if sys.argv[2] == "--others" else "all")
        sys.exit()
    owner = max((d for d in dirs if f.startswith(d + "/")), key=len, default=None)
    if owner:
        touched.add(dirs[owner])
    touched |= outside.get(f, set())
users = {p["name"]: {d["name"] for d in p["dependencies"] if d["name"] in members} for p in meta["packages"]}
grew = True
while grew:
    more = {p for p, deps in users.items() if deps & touched} - touched
    grew = bool(more)
    touched |= more
print("\n".join(sorted(members - touched if sys.argv[2] == "--others" else touched)))
' "$files" "$others"
