# Documenso (github.com/documenso/documenso): document signing, TypeScript, Prisma, PostgreSQL. Its files are AGPL-3.0,
# so they are fetched at run time and never stored in this repository.
# Compatibility promise: none found. Its releases shipped, which does not say the old version kept working meanwhile,
# so an alarm here is judged by reading the older release's code, not presumed false.
# What the replay applies: every migration.sql of the release, in folder-name order, as `prisma migrate deploy` does.
import sys

replay = sys.modules["__main__"]

REPO = "documenso/documenso"
APPLY = replay.PG_APPLY_ONE_SESSION
FIRST = (1, 2)
FOLDER = "packages/prisma/migrations"


def files(commit):
    """The release's migrations as (name in the fixture, path in the repository, blob sha), and the paths skipped."""
    return [(p.removesuffix("/migration.sql") + ".sql", f"{FOLDER}/{p}", s)
            for p, s in replay.tree(REPO, FOLDER, commit) if p.endswith("/migration.sql")], []
