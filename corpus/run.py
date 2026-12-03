# Run migate on every situation in situations.json and classify each result against what the other tools expect.
# Usage: python3 -I corpus/run.py <migate binary> <output dir> [id ...]
# Writes <out>/fixtures/<id> (a git repo: 0001_init.sql on main, 0002_change.sql on pr), <out>/<id>.{json,err,code},
# <out>/classified.tsv; prints the counts and every situation whose class differs from baseline.tsv.
import collections, hashlib, json, pathlib, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
BIN, OUT = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
S = json.load(open(HERE / "situations.json"))
if sys.argv[3:]:
    S = [s for s in S if s["id"] in sys.argv[3:]]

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
SQ_APPLY = r'''set -e
sqlite3 "$DB" "create table if not exists d1_migrations (id integer primary key, name text unique)"
for f in migrations/*.sql; do
  n=$(basename "$f")
  [ -n "$(sqlite3 "$DB" "select 1 from d1_migrations where name = '$n'")" ] && continue
  sqlite3 -bail -cmd "PRAGMA foreign_keys=ON" "$DB" < "$f"
  sqlite3 "$DB" "insert into d1_migrations (name) values ('$n')"
done
'''
GIT = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false",
       "-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main"]


def fixture(s):
    d = OUT / "fixtures" / s["id"]
    d.mkdir(parents=True)  # fails on a reused output dir: a stale fixture must not be run as a fresh one
    pg = s["engine"] == "pg"
    toml = 'migrator = "wrangler-d1"\nbase = "main"\n[sandbox]\n'
    toml += ('engine = "postgres"\nmigrate = "sh apply.sh"\nenv = { DATABASE_URL = "{url}" }\n' if pg else
             'migrate = "sh apply.sh"\nenv = { DB = "{db}" }\n')
    if s["seed"]:
        toml += 'seed = "sh seed.sh"\n'
        (d / "seed.sql").write_text(s["seed"])
        (d / "seed.sh").write_text('psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -f seed.sql\n' if pg else
                                   'sqlite3 -bail "$DB" < seed.sql\n')
    if s.get("test"):
        toml += 'test = "sh old_app.sh"\n'
        (d / "old_app.sh").write_text(s["test"] + "\n")
    if s.get("squawk_toml"):
        (d / ".squawk.toml").write_text(s["squawk_toml"])
    (d / "migate.toml").write_text(toml)
    (d / "apply.sh").write_text(PG_APPLY if pg else SQ_APPLY)
    (d / "migrations").mkdir()
    (d / "migrations/0001_init.sql").write_text(s["before"])
    git = lambda *a: subprocess.run([*GIT, "-C", str(d), *a], check=True, capture_output=True)
    git("init", "-q"); git("add", "-A"); git("commit", "-q", "-m", "base")
    git("checkout", "-q", "-b", "pr")
    (d / "migrations/0002_change.sql").write_text(s["change"] + "\n")
    git("add", "-A"); git("commit", "-q", "-m", "change")
    return d


def run(s, want):
    if hashlib.sha256(BIN.read_bytes()).hexdigest() != want:
        sys.exit(f"{BIN} changed during the run")  # another build replaced it: the results would mix two binaries
    p = subprocess.run([str(BIN), "check", "--format", "json"], cwd=fixture(s), capture_output=True, text=True)
    (OUT / f"{s['id']}.json").write_text(p.stdout)
    (OUT / f"{s['id']}.err").write_text(p.stderr)
    (OUT / f"{s['id']}.code").write_text(f"{p.returncode}\n")
    return json.loads(p.stdout) if p.stdout.strip() else None


NOISE = {"MG806"}  # engine-version note; MG810 counts unless it is the "no test configured" note
SQ_NOISE = {"prefer-robust-stmts", "prefer-bigint-over-int", "prefer-bigint-over-smallint", "prefer-text-field",
            "prefer-identity", "prefer-timestamptz", "ban-char-field", "require-table-schema"}
OUT_OF_SCOPE = {"arbitrary-sql": "not a schema change", "fk-missing-index": "query performance, not a release decision",
                "grant": "adding a privilege cannot break the running app",
                "statements-after-exclusive-lock": "how long a lock is held: left to Squawk"}
# MG411 fires on almost every ALTER (no fixture sets a lock timeout), so it counts only where the lock is the hazard.
LOCK_CASES = {"lock-no-timeout", "lock-with-timeout", "create-index", "reindex", "drop-index", "add-column-volatile-default",
              "add-generated-stored", "add-serial-column", "int-to-bigint", "type-change-indexed-citext",
              "add-check-validate-same-tx", "vacuum-full", "varchar-to-text-with-check-v2", "create-index-concurrently",
              "drop-index-concurrently", "add-fk-validate-separate"}


def classify(s, d):
    if d is None:
        return "migate gave no output"
    if d.get("outcome") == "could-not-check":
        return "migate errored"
    # Notes about the fixture's set-up, not the situation: no tests, no ledger, and no rows where data is not at stake.
    setup = lambda x: (x["rule"] == "MG810" and x["severity"] == "note") or (
        x["rule"] == "MG801" and x["severity"] == "note"
        and ("no ledger at" in x["message"] or ("no table holds a row" in x["message"] and "D" not in s["axis"])))
    f = [x for x in d["findings"] if x["rule"] not in NOISE and not setup(x)
         and (x["rule"] != "MG411" or s["id"] in LOCK_CASES)]
    native = [x for x in f if x["rule"] != "MG820"]
    sq = [x for x in f if x["rule"] == "MG820" and x["object"] not in SQ_NOISE]
    strong = lambda xs: [x for x in xs if x["severity"] in ("error", "warning")]
    if s["verdict"] == "safe":
        return "passes as the tools expect" if not strong(native) else "flagged (stricter than the tools)"
    if s["id"] in OUT_OF_SCOPE:
        return "out of migate's stated scope"
    if any(x["rule"] in s["expect"] and x["rule"] != "MG801" for x in strong(native)):
        return "flagged as the tools expect"
    if strong(sq):
        return "flagged as the tools expect, through Squawk (MG820)"
    if any(x["rule"] == "MG801" for x in native):
        return "named as not checked (MG801)"
    if [x for x in strong(native) if x["rule"] != "MG411" or s["axis"] in ("L", "F", "")]:
        return "flagged differently"
    if "L" in s["axis"] and not set(s["axis"]) & set("BDSC"):
        return "out of migate's stated scope (locks: left to Squawk)"
    return "missed (a note only)" if any(x["rule"] in s["expect"] for x in native) else "missed"


def group(i):
    return "diagnostic" if i.startswith(("diag-", "confirm-")) else "own" if i.startswith("x-") else "corpus"


want = hashlib.sha256(BIN.read_bytes()).hexdigest()
OUT.mkdir(parents=True, exist_ok=True)
rows = []
for s in S:
    d = run(s, want)
    rows.append((s["id"], classify(s, d), "; ".join(f"{x['rule']}/{x['severity'][0]} {x['object']}"
                                                    for x in (d or {}).get("findings", []))))
    print(f"{s['id']}: {rows[-1][1]}", flush=True)
with open(OUT / "classified.tsv", "w") as o:
    o.write("id\tclass\tfindings\n")
    o.writelines("\t".join(r) + "\n" for r in rows)
print(f"\nbinary sha256 {want}")
for g in ("corpus", "own", "diagnostic"):
    print(g)
    for k, v in sorted(collections.Counter(c for i, c, _ in rows if group(i) == g).items()):
        print(f"{v:4} {k}")
lines = [l.rstrip("\n").split("\t") for l in list(open(HERE / "baseline.tsv"))[1:]] if (HERE / "baseline.tsv").exists() else []
base = {l[0]: l[1] for l in lines}
moved = [(i, base[i], c) for i, c, _ in rows if i in base and base[i] != c]
print(f"\n{len(moved)} differ from baseline.tsv" + "".join(f"\n  {i}: {a} -> {b}" for i, a, b in moved))
# The class can stay while a level moves (an error demoted to a warning exits 0): compare each finding's rule/level.
marks = lambda f: sorted(x.split(" ", 1)[0] for x in f.split("; ") if x)
was = {l[0]: (l[2] if len(l) > 2 else "") for l in lines}
shifted = [(i, marks(was[i]), marks(f)) for i, _, f in rows if i in was and marks(was[i]) != marks(f)]
print(f"{len(shifted)} differ in rules or levels" + "".join(f"\n  {i}: {' '.join(a)} -> {' '.join(b)}" for i, a, b in shifted))
