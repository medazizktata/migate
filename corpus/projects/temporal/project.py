# Temporal (github.com/temporalio/temporal): the workflow engine's server, Go, PostgreSQL among its stores. MIT; its
# files are fetched at run time and never stored in this repository, as for every project here.
# Compatibility promise: "A Temporal Server upgrade is an in-place rolling upgrade with two parts: update the database
# schemas, then roll out the new server binary" (docs.temporal.io/self-hosted-guide/upgrade-server). Until the last
# instance is replaced, the older binary runs on the newer schema, so each consecutive pair of x.y.0 releases is
# declared compatible.
# What the replay applies, as temporal-sql-tool's update-schema does: for the persistence schema then the visibility
# schema, every versioned/vX.Y folder in version order, each folder's files in its manifest.json order. Temporal keeps
# the two schemas in separate databases; the replay puts them in one, where no name of one is a name of the other.
# From v1.20.0, the first release with the PostgreSQL 12 schemas (schema/postgresql/v12).
import base64, json, re, sys

replay = sys.modules["__main__"]

REPO = "temporalio/temporal"
FIRST = (1, 20)
ROOT = "schema/postgresql/v12"
SCHEMAS = ["temporal", "visibility"]
APPLY = replay.PG_APPLY_ONE_SESSION
_manifests = {}


def _manifest(sha):
    if sha not in _manifests:
        blob = replay.gh(f"repos/{REPO}/git/blobs/{sha}")
        _manifests[sha] = json.loads(base64.b64decode(blob["content"]))
    return _manifests[sha]


def files(commit):
    """The release's migrations as (name in the fixture, path in the repository, blob sha), and the paths skipped.

    The provisional name is the schema's rank (1 digit), the folder's minor version (3 digits), the file's place in its
    manifest (3 digits), then the schema and Temporal's own name; `finish` numbers them.
    """
    out, skipped = [], []
    for i, schema in enumerate(SCHEMAS):
        base = f"{ROOT}/{schema}/versioned"
        blobs = dict(replay.tree(REPO, base, commit))
        for path, sha in blobs.items():
            m = re.fullmatch(r"v1\.(\d+)/manifest\.json", path)
            if not m:
                continue
            order = _manifest(sha)["SchemaUpdateCqlFiles"]
            for rank, name in enumerate(order, 1):
                at = f"v1.{m[1]}/{name}"
                assert at in blobs, f"{commit}: {base}/{at} is in its manifest but not in the tree"
                out.append((f"{i}{int(m[1]):03d}{rank:03d}_{schema}_{name}", f"{base}/{at}", blobs[at]))
        named = {p for _, p, _ in out}
        skipped += [f"{base}/{p}" for p in blobs if not p.endswith("manifest.json") and f"{base}/{p}" not in named]
    return out, skipped


def finish(releases):
    """What an upgraded database holds: temporal-sql-tool applies each version folder once and never reads it again.
    A file a release removes from a folder stays, as last shipped; a file a release adds to a folder an earlier release
    already had is left out, since only a new database runs it. v1.32.0 folded visibility v1.10 to v1.13 into one
    new file in v1.13; read as shipped, that is four applied files removed. A file edited in place is kept as edited,
    for migate to judge: an upgraded database never runs the new text.
    """
    held, out = {}, {}
    for tag in sorted(releases, key=replay.version):
        now = dict(releases[tag])
        folders = {n[:4] for n in held}
        for name, sha in now.items():
            if name in held or name[:4] not in folders:
                held[name] = sha
        dropped = sorted(n for n in now if n not in held)
        kept = sorted(n for n in held if n not in now)
        if dropped or kept:
            print(f"{tag}: left out as only a new database runs them {dropped}; kept as applied {kept}", flush=True)
        out[tag] = dict(held)
    # Numbered by the release that first shipped each file, then by Temporal's own name (schema, version, manifest
    # place): every release only appends, as on a server, though the two schemas' folders interleave in time.
    first = {}
    for tag in sorted(out, key=replay.version):
        for name in sorted(out[tag]):
            first.setdefault(name, len(first))
    return {tag: [(f"{first[n]:03d}{n}", sha) for n, sha in sorted(files.items())] for tag, files in out.items()}
