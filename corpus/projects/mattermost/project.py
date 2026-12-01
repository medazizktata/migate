# Mattermost (github.com/mattermost/mattermost): team chat, Go, PostgreSQL. Its files are AGPL-3.0, so they are
# fetched at run time and never stored in this repository.
# Compatibility promise: Mattermost writes that its schema stays compatible with older servers back to the last
# Extended Support Release, so each consecutive pair of x.y.0 releases is declared compatible.
# What the replay applies: every .up.sql file of the release, in file-name order, as Mattermost's own migrator does.
import sys

replay = sys.modules["__main__"]

REPO = "mattermost/mattermost"
FIRST = (6, 4)  # v6.3 and older built the schema in Go; v6.4's files create it from scratch
FOLDERS = ["server/channels/db/migrations/postgres", "db/migrations/postgres"]  # the second before the monorepo (v8)


def files(commit):
    """The release's migrations as (name in the fixture, path in the repository, blob sha), and the paths skipped."""
    for f in FOLDERS:
        listing = replay.folder(REPO, f, commit)
        if listing:
            return [(n, p, s) for n, p, s in listing if n.endswith(".up.sql")], []
    raise SystemExit(f"{commit}: no migrations folder")
