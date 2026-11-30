# Replay a project's real release history through migate and count alarms on changes that shipped.
# One fixture per pair of consecutive releases: main holds the migration files of the older release, pr those of the
# newer one. Mattermost promises in writing that its schema stays compatible with the previous release, so every
# error or warning here is a false-positive candidate until a reading of the change says otherwise.
# Usage:
#   GH=gh python3 -I corpus/history.py fetch <cache dir>
#   python3 -I corpus/history.py run <migate binary> <cache dir> <output dir> [--plant <sql>] [pair ...]
# fetch downloads Mattermost's PostgreSQL .up.sql files at each x.y.0 tag into the cache (AGPL-3.0: keep them out of
# this repository); run writes <out>/fixtures/<pair>, <out>/<pair>.{json,err,code} and <out>/pairs.tsv.
# --plant adds one more file with <sql> to every pair's newer release, to calibrate the run both ways.
import hashlib, json, os, pathlib, re, shlex, subprocess, sys, urllib.request

REPO = "mattermost/mattermost"
FOLDERS = ["server/channels/db/migrations/postgres", "db/migrations/postgres"]  # the second before the monorepo (v8)
FIRST = (6, 4)  # v6.3 and older built the schema in Go; v6.4's files create it from scratch
PG_APPLY = r'''set -e
q() { psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" "$@"; }
q -c "create table if not exists d1_migrations (id serial primary key, name text unique)"
for f in migrations/*.sql; do
  n=$(basename "$f")
  [ -n "$(psql -X -A -t -d "$DATABASE_URL" -c "select 1 from d1_migrations where name = '$n'")" ] && continue
  q -f "$f"
  q -c "insert into d1_migrations (name) values ('$n')"
done
'''
GIT = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false",
       "-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main"]
NOISE = {"MG806", "MG411"}  # engine-version note; no lock timeout is set anywhere, and lock hazards are Squawk's


def version(tag):
    return tuple(int(x) for x in tag[1:].split("."))


def gh(path):
    p = subprocess.run([*shlex.split(os.environ.get("GH", "gh")), "api", path], capture_output=True, text=True)
    return json.loads(p.stdout) if p.returncode == 0 else None


def fetch(cache):
    (cache / "blobs").mkdir(parents=True, exist_ok=True)
    tags = []
    for page in range(1, 40):
        got = gh(f"repos/{REPO}/tags?per_page=100&page={page}")
        if not got:
            break
        tags += [t["name"] for t in got if re.fullmatch(r"v\d+\.\d+\.0", t["name"])]
    releases = {}
    for tag in sorted((t for t in tags if version(t)[:2] >= FIRST), key=version):
        for folder in FOLDERS:
            listing = gh(f"repos/{REPO}/contents/{folder}?ref={tag}")
            if listing:
                break
        files = sorted((e["name"], e["sha"]) for e in listing if e["name"].endswith(".up.sql"))
        for name, sha in files:
            blob = cache / "blobs" / sha
            if not blob.exists():
                with urllib.request.urlopen(f"https://raw.githubusercontent.com/{REPO}/{tag}/{folder}/{name}") as r:
                    blob.write_bytes(r.read())
        releases[tag] = files
        print(f"{tag}: {len(files)} files", flush=True)
    (cache / "releases.json").write_text(json.dumps(releases, indent=1) + "\n")


def fixture(out, cache, pair, old, new, plant):
    d = out / "fixtures" / pair
    d.mkdir(parents=True)  # fails on a reused output dir: a stale fixture must not be run as a fresh one
    (d / "migate.toml").write_text('migrator = "wrangler-d1"\nbase = "main"\n[sandbox]\nengine = "postgres"\n'
                                   'migrate = "sh apply.sh"\nenv = { DATABASE_URL = "{url}" }\n')
    (d / "apply.sh").write_text(PG_APPLY)
    m = d / "migrations"
    git = lambda *a: subprocess.run([*GIT, "-C", str(d), *a], check=True, capture_output=True)
    m.mkdir()
    for name, sha in old:
        (m / name).write_bytes((cache / "blobs" / sha).read_bytes())
    git("init", "-q"); git("add", "-A"); git("commit", "-q", "-m", "base")
    git("checkout", "-q", "-b", "pr")
    for name in {n for n, _ in old} - {n for n, _ in new}:
        (m / name).unlink()
    for name, sha in new:
        (m / name).write_bytes((cache / "blobs" / sha).read_bytes())
    if plant:
        (m / "999999_plant.up.sql").write_text(plant + "\n")
    git("add", "-A"); git("commit", "-q", "--allow-empty", "-m", "change")
    return d


def run(binary, cache, out, plant, only):
    releases = json.loads((cache / "releases.json").read_text())
    tags = list(releases)
    want = hashlib.sha256(binary.read_bytes()).hexdigest()
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    for old, new in zip(tags, tags[1:]):
        pair = f"{old}..{new}"
        if only and pair not in only:
            continue
        a, b = dict(releases[old]), dict(releases[new])
        added = sorted(set(b) - set(a))
        edited = sorted(n for n in set(a) & set(b) if a[n] != b[n])
        if not added and not edited and not plant:
            rows.append((pair, "0", "0", "no schema change", ""))
            continue
        if hashlib.sha256(binary.read_bytes()).hexdigest() != want:
            sys.exit(f"{binary} changed during the run")  # the results would mix two binaries
        d = fixture(out, cache, pair, releases[old], releases[new], plant)
        p = subprocess.run([str(binary), "check", "--format", "json"], cwd=d, capture_output=True, text=True)
        for ext, text in (("json", p.stdout), ("err", p.stderr), ("code", f"{p.returncode}\n")):
            (out / f"{pair}.{ext}").write_text(text)
        res = json.loads(p.stdout) if p.stdout.strip() else {}
        f = [x for x in res.get("findings", []) if x["rule"] not in NOISE
             and not (x["rule"] == "MG810" and x["severity"] == "note")]
        alarms = [x for x in f if x["severity"] in ("error", "warning") and x["rule"] != "MG820"]
        outcome = ("migate gave no output" if not res else "migate errored" if res.get("outcome") == "could-not-check"
                   else f"{len(alarms)} alarm(s)" if alarms else "quiet")
        rows.append((pair, str(len(added)), str(len(edited)), outcome,
                     "; ".join(f"{x['rule']}/{x['severity'][0]} {x['object']}" for x in f)))
        print(f"{pair}: {outcome}", flush=True)
    with open(out / "pairs.tsv", "w") as o:
        o.write("pair\tadded\tedited\toutcome\tfindings\n")
        o.writelines("\t".join(r) + "\n" for r in rows)
    print(f"\nbinary sha256 {want}")


if sys.argv[1] == "fetch":
    fetch(pathlib.Path(sys.argv[2]).resolve())
else:
    args = sys.argv[5:]
    plant = None
    if args[:1] == ["--plant"]:
        plant, args = args[1], args[2:]
    run(pathlib.Path(sys.argv[2]).resolve(), pathlib.Path(sys.argv[3]).resolve(), pathlib.Path(sys.argv[4]).resolve(),
        plant, set(args))
