# Replay a real project's release history through migate and count alarms on changes that shipped.
# One fixture per pair of consecutive releases: main holds the migration files of the older release, pr those of the
# newer one. Each project here promises in writing that consecutive releases are compatible, so every error or warning
# is a false-positive candidate until a reading of the change says otherwise.
# Usage:
#   GH=gh python3 -I corpus/projects/replay.py fetch <project> <cache dir>
#   python3 -I corpus/projects/replay.py run <project> <migate binary> <cache dir> <output dir> [--plant <sql>] [pair ...]
#   python3 -I corpus/projects/replay.py lint <project> <squawk binary> <cache dir> <output dir>
# <project> is a folder beside this script holding project.py. fetch pins each release tag to its commit in the
# project's pins.tsv (a pinned tag is never re-resolved) and downloads the migration files at those commits into the
# cache: never into this repository, whatever their licence. run writes <out>/fixtures/<pair>, <out>/<pair>.{json,err,
# code} and <out>/pairs.tsv. lint runs Squawk alone, with its default rules, on the files each pair adds and writes
# <out>/lint.tsv, to set beside pairs.tsv: what a linter says of the same releases. --plant adds one more file with <sql> to every pair's newer release, to calibrate a run.
import hashlib, importlib.util, json, os, pathlib, re, shlex, subprocess, sys, time, urllib.error, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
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
# The same in one session, for long histories; Prisma and Drizzle also apply every pending file over one connection.
PG_APPLY_ONE_SESSION = r'''set -e
export PGOPTIONS="-c client_min_messages=warning"
psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -c "create table if not exists d1_migrations (id serial primary key, name text unique)"
done=" $(psql -X -A -t -d "$DATABASE_URL" -c "select name from d1_migrations" | tr '\n' ' ') "
for f in migrations/*.sql; do
  n=$(basename "$f")
  case "$done" in *" $n "*) continue ;; esac
  printf '%s\n' "\\i $f" "reset all;" "insert into d1_migrations (name) values ('$n');"
done > apply.psql
psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -f apply.psql
'''
GIT = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false",
       "-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main"]
NOISE = {"MG806", "MG411"}  # engine-version note; no lock timeout is set anywhere, and lock hazards are Squawk's


def project(name):
    spec = importlib.util.spec_from_file_location(name, HERE / name / "project.py")
    p = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(p)
    return p


def version(tag):
    return tuple(int(x) for x in tag[1:].split("."))


def gh(path):
    p = subprocess.run([*shlex.split(os.environ.get("GH", "gh")), "api", path], capture_output=True, text=True)
    return json.loads(p.stdout) if p.returncode == 0 else None


def folder(repo, path, commit):
    """The files directly in `path` at `commit`: (name, path, blob sha), or None when there is no such folder."""
    listing = gh(f"repos/{repo}/contents/{path}?ref={commit}")
    return [(e["name"], e["path"], e["sha"]) for e in listing if e["type"] == "file"] if listing else None


def tree(repo, path, commit):
    """Every file under `path` at `commit`: (path relative to it, blob sha)."""
    parent, name = path.rsplit("/", 1)
    sha = next(e["sha"] for e in gh(f"repos/{repo}/contents/{parent}?ref={commit}") if e["name"] == name)
    t = gh(f"repos/{repo}/git/trees/{sha}?recursive=1")
    assert not t["truncated"], f"{path} at {commit}: listing truncated"
    return [(e["path"], e["sha"]) for e in t["tree"] if e["type"] == "blob"]


def download(url):
    for wait in (0, 5, 30):  # the raw file host answers 503 now and then
        time.sleep(wait)
        try:
            with urllib.request.urlopen(url) as r:
                return r.read()
        except urllib.error.HTTPError as e:
            if e.code < 500:
                raise
    raise SystemExit(f"{url}: the server kept failing")


def fetch(name, cache):
    p = project(name)
    (cache / "blobs").mkdir(parents=True, exist_ok=True)
    pins_file = HERE / name / "pins.tsv"
    pins = dict(l.split("\t") for l in pins_file.read_text().split("\n")[1:] if l) if pins_file.exists() else {}
    for page in range(1, 60):
        got = gh(f"repos/{p.REPO}/tags?per_page=100&page={page}")
        if not got:
            break
        for t in got:
            if re.fullmatch(r"v\d+\.\d+\.0", t["name"]) and version(t["name"])[:2] >= p.FIRST:
                if pins.setdefault(t["name"], t["commit"]["sha"]) != t["commit"]["sha"]:
                    print(f"{t['name']} now points elsewhere; kept at its pin {pins[t['name']]}", flush=True)
    tags = sorted(pins, key=version)
    pins_file.write_text("tag\tcommit\n" + "".join(f"{t}\t{pins[t]}\n" for t in tags))
    releases, skipped = {}, {}
    for tag in tags:
        files, skipped[tag] = p.files(pins[tag])
        for fixture_name, path, sha in files:
            blob = cache / "blobs" / sha
            if not blob.exists():
                blob.write_bytes(download(f"https://raw.githubusercontent.com/{p.REPO}/{pins[tag]}/{path}"))
        releases[tag] = [(n, sha) for n, _, sha in files]
        print(f"{tag}: {len(files)} files, {len(skipped[tag])} skipped", flush=True)
    if hasattr(p, "finish"):  # names that depend on every release, such as numbers stable across them
        releases = p.finish(releases)
    for tag, files in releases.items():
        names = [n for n, _ in files]
        assert len(set(names)) == len(names), f"{tag}: two files under one name"
        releases[tag] = sorted(files)
    (cache / "releases.json").write_text(json.dumps(releases, indent=1) + "\n")
    (cache / "skipped.json").write_text(json.dumps(skipped, indent=1) + "\n")


def fixture(p, out, cache, pair, old, new, plant):
    d = out / "fixtures" / pair
    d.mkdir(parents=True)  # fails on a reused output dir: a stale fixture must not be run as a fresh one
    (d / "migate.toml").write_text('migrator = "wrangler-d1"\nbase = "main"\n[sandbox]\nengine = "postgres"\n'
                                   'migrate = "sh apply.sh"\nenv = { DATABASE_URL = "{url}" }\n')
    (d / "apply.sh").write_text(getattr(p, "APPLY", PG_APPLY))
    prepare = getattr(p, "prepare", lambda text: text)
    m = d / "migrations"
    git = lambda *a: subprocess.run([*GIT, "-C", str(d), *a], check=True, capture_output=True)
    m.mkdir()
    write = lambda name, sha: (m / name).write_bytes(prepare((cache / "blobs" / sha).read_bytes()))
    for name, sha in old:
        write(name, sha)
    git("init", "-q"); git("add", "-A"); git("commit", "-q", "-m", "base")
    git("checkout", "-q", "-b", "pr")
    for name in {n for n, _ in old} - {n for n, _ in new}:
        (m / name).unlink()
    for name, sha in new:
        write(name, sha)
    if plant:
        (m / "9999999999999_plant.up.sql").write_text(plant + "\n")
    git("add", "-A"); git("commit", "-q", "--allow-empty", "-m", "change")
    return d


def run(name, binary, cache, out, plant, only):
    p = project(name)
    releases = json.loads((cache / "releases.json").read_text())
    skipped = json.loads((cache / "skipped.json").read_text()) if (cache / "skipped.json").exists() else {}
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
        # Files the replay cannot apply (a project's code-based migrations): what this pair adds of them goes unseen.
        unseen = str(len(set(skipped.get(new, [])) - set(skipped.get(old, []))))
        if not added and not edited and not plant:
            rows.append((pair, "0", "0", unseen, "no schema change", ""))
            continue
        if hashlib.sha256(binary.read_bytes()).hexdigest() != want:
            sys.exit(f"{binary} changed during the run")  # the results would mix two binaries
        d = fixture(p, out, cache, pair, releases[old], releases[new], plant)
        r = subprocess.run([str(binary), "check", "--format", "json"], cwd=d, capture_output=True, text=True)
        for ext, text in (("json", r.stdout), ("err", r.stderr), ("code", f"{r.returncode}\n")):
            (out / f"{pair}.{ext}").write_text(text)
        res = json.loads(r.stdout) if r.stdout.strip() else {}
        f = [x for x in res.get("findings", []) if x["rule"] not in NOISE
             and not (x["rule"] == "MG810" and x["severity"] == "note")]
        alarms = [x for x in f if x["severity"] in ("error", "warning") and x["rule"] != "MG820"]
        outcome = ("migate gave no output" if not res else "migate errored" if res.get("outcome") == "could-not-check"
                   else f"{len(alarms)} alarm(s)" if alarms else "quiet")
        # A file that kept its content under a new name: the fixture's naming moved it, which migate rightly flags.
        renamed = [n for n in added if b[n] in a.values()]
        if renamed:
            outcome += f"; {len(renamed)} renamed by the fixture"
        rows.append((pair, str(len(added)), str(len(edited)), unseen, outcome,
                     "; ".join(f"{x['rule']}/{x['severity'][0]} {x['object']}" for x in f)))
        print(f"{pair}: {outcome}", flush=True)
    with open(out / "pairs.tsv", "w") as o:
        o.write("pair\tadded\tedited\tunseen\toutcome\tfindings\n")
        o.writelines("\t".join(r) + "\n" for r in rows)
    print(f"\nbinary sha256 {want}")


def lint(name, squawk, cache, out):
    prepare = getattr(project(name), "prepare", lambda text: text)
    releases = json.loads((cache / "releases.json").read_text())
    out.mkdir(parents=True, exist_ok=True)
    rows, linted = [], 0
    for old, new in zip(releases, list(releases)[1:]):
        before = dict(releases[old])
        for f, sha in releases[new]:
            if f in before:
                continue
            linted += 1
            sql = prepare((cache / "blobs" / sha).read_bytes())
            r = subprocess.run([str(squawk), "--reporter", "json", "--stdin-filepath", f], input=sql,
                               capture_output=True, cwd=out)  # out: no .squawk.toml of this repository
            if r.returncode not in (0, 1) or not r.stdout.strip():
                sys.exit(f"squawk gave no result on {f}: {r.stderr.decode()}")
            rows += [(f"{old}..{new}", f, str(x["line"] + 1), x["rule_name"]) for x in json.loads(r.stdout)]
    with open(out / "lint.tsv", "w") as o:
        o.write("pair\tfile\tline\trule\n")
        o.writelines("\t".join(r) + "\n" for r in rows)
    print(f"{linted} files linted, {len(rows)} findings")


if sys.argv[1] == "fetch":
    fetch(sys.argv[2], pathlib.Path(sys.argv[3]).resolve())
elif sys.argv[1] == "lint":
    lint(sys.argv[2], *(pathlib.Path(a).resolve() for a in sys.argv[3:6]))
else:
    args = sys.argv[6:]
    plant = None
    if args[:1] == ["--plant"]:
        plant, args = args[1], args[2:]
    run(sys.argv[2], pathlib.Path(sys.argv[3]).resolve(), pathlib.Path(sys.argv[4]).resolve(),
        pathlib.Path(sys.argv[5]).resolve(), plant, set(args))
