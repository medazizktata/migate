# LobeChat (github.com/lobehub/lobe-chat): AI chat, TypeScript, Drizzle, PostgreSQL. Its licence adds conditions to
# Apache-2.0, so its files are fetched at run time and never stored in this repository.
# Compatibility promise: none found. Its releases shipped, which does not say the old version kept working meanwhile,
# so an alarm here is judged by reading the older release's code, not presumed false.
# What the replay applies: every .sql file of the release, in number order. Drizzle runs only the files its journal
# lists, so a leftover file (0065_add_document_fields, from v1.147) raises MG803 and MG006 here and not there. Without
# the vector and pg_search extensions: a vector column is a real[] here, and the hnsw and bm25 indexes are left out.
import re
import sys

replay = sys.modules["__main__"]

REPO = "lobehub/lobe-chat"
APPLY = replay.PG_APPLY_ONE_SESSION
FIRST = (1, 10)
FOLDERS = ["packages/database/migrations", "src/database/migrations", "src/database/server/migrations"]  # newest first


def files(commit):
    """The release's migrations as (name in the fixture, path in the repository, blob sha), and the paths skipped."""
    for f in FOLDERS:
        listing = replay.folder(REPO, f, commit)
        if listing:
            return [(n, p, s) for n, p, s in listing if n.endswith(".sql")], []
    raise SystemExit(f"{commit}: no migrations folder")


def prepare(text):
    text = re.sub(rb"(?im)^\s*CREATE EXTENSION IF NOT EXISTS (vector|pg_search);", b"SELECT 1;", text)
    text = re.sub(rb"\bvector\(\d+\)", b"real[]", text)
    return re.sub(rb"(?im)^CREATE INDEX[^;]*?USING (hnsw|bm25)\b[^;]*;", b"SELECT 1;", text)
