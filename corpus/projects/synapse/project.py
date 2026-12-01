# Synapse (github.com/element-hq/synapse): the Matrix homeserver, Python, PostgreSQL in production. Its files are
# AGPL-3.0 from v1.99 (Apache-2.0 before), so they are fetched at run time and never stored in this repository.
# Compatibility promise: Synapse records SCHEMA_COMPAT_VERSION, the oldest code version that runs on its database, and
# keeps it at or below the previous release's schema version, so each consecutive pair of x.y.0 releases is declared
# compatible (docs/upgrade.md, "Rolling back to older versions").
# What the replay applies, as Synapse's prepare_database.py does on a new PostgreSQL database: the full schema
# snapshot of version 72 (common, main, state), then every delta from version 73 on, each version's files merged
# across the three databases and sorted by file name, `.sql` and `.sql.postgres` alike, each file in one transaction.
# What it cannot apply: the Python deltas (`.py`, run by Synapse's code) and the background updates they and some SQL
# files schedule (mostly index builds Synapse runs later). Objects those create are missing from the replay, so an
# alarm about one is the replay's, not Synapse's or migate's; pairs.tsv counts the Python deltas each pair adds.
import re, sys

replay = sys.modules["__main__"]

REPO = "element-hq/synapse"
FIRST = (1, 100)  # two to three years of monthly releases; the version-72 snapshot is the same throughout
SCHEMA = "synapse/storage/schema"
FULL = 72
DATABASES = ["common", "main", "state"]
APPLY = replay.PG_APPLY.replace("set -e\n", "set -e\nexport LC_ALL=C\n").replace('  q -f "$f"', '  q -1 -f "$f"')


def files(commit):
    """The release's migrations as (provisional name, path in the repository, blob sha), and the paths skipped.

    The provisional name is the schema version and Synapse's own file name; `finish` numbers them.
    """
    full, deltas, skipped = [], [], []
    for path, sha in replay.tree(REPO, SCHEMA, commit):
        m = re.fullmatch(r"(common|main|state)/(full_schemas|delta)/(\d+)/([^/]+)", path)
        if not m:
            continue
        db, kind, v, name = m[1], m[2], int(m[3]), m[4]
        if kind == "full_schemas" and v == FULL and name.endswith(".sql.postgres"):
            full.append((f"{FULL:03d}/{DATABASES.index(db)}_{db}_full_schema.sql", f"{SCHEMA}/{path}", sha))
        elif kind == "delta" and v > FULL:
            if name.endswith((".sql", ".sql.postgres")):
                deltas.append((f"{v:03d}/{name}", f"{SCHEMA}/{path}", sha))
            elif name.endswith(".py"):
                skipped.append(f"{SCHEMA}/{path}")
    assert len(full) == len(DATABASES), f"{commit}: expected the version-{FULL} snapshot of each database"
    names = [n for n, _, _ in deltas]
    assert len(set(names)) == len(names), f"{commit}: a version has one file name twice"  # Synapse refuses it
    return full + deltas, skipped


def finish(releases):
    """Each file named by its schema version (3 digits) and its rank (3 digits) among every file name that version
    holds in any release, then Synapse's own name: Synapse's order, and the same number in every release. A file a
    later release adds before ones already applied gets a lower number, so migate sees it run out of order, as it
    does: Synapse applies it after them on an upgraded server.
    """
    every = {}
    for files in releases.values():
        for n, _ in files:
            v, name = n.split("/")
            every.setdefault(v, set()).add(name)
    rank = {(v, name): i + 1 for v, names in every.items() for i, name in enumerate(sorted(names))}
    final = lambda v, name: f"{v}{rank[v, name]:03d}_{name.replace('.sql.postgres', '_postgres').removesuffix('.sql')}.sql"
    return {tag: [(final(*n.split("/")), sha) for n, sha in files] for tag, files in releases.items()}


def prepare(text):
    """Synapse's one placeholder, filled as its PostgreSQL engine fills it."""
    return text.replace(b"$%AUTO_INCREMENT_PRIMARY_KEY%$", b"BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY")
