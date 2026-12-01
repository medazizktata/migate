# Corpus: situations from other migration tools' test suites

`situations.json` holds 149 schema changes. 135 come from the test suites of Squawk, strong_migrations,
pg-schema-diff, Bytebase, Atlas, django-migration-linter and eugene, 6 are migate's own (`x-*`), and 8 are diagnostics
(`diag-*`, `confirm-*`). Each one has a base schema, seed rows, one change, the tools' verdict (`safe` or `unsafe`), the
migate rules that count as flagging it (`expect`), and the cited tests (`sources`, file:line@commit). Where the SQL came
from, and the licences, are in `THIRD_PARTY_NOTICES.md`.

## Running it

```
cargo build -p migate
cp target/debug/migate /some/dir/migate          # a copy no other build can replace mid-run
python3 -I corpus/run.py /some/dir/migate /some/new/dir
```

It needs PostgreSQL (145 situations) and `sqlite3` (4) where migate finds them, and takes about ten minutes. Each
situation becomes a git repository in `<out>/fixtures/<id>` (wrangler-d1 migrator, `0001_init.sql` on `main`,
`0002_change.sql` on `pr`) and is checked with `migate check --format json`. Name ids after the output folder to run
only those.

With Squawk on `PATH`, its findings arrive as MG820 and some situations move to "through Squawk"; `baseline.tsv`
records a run with Squawk 2.74.0 installed.

## Reading the result

`run.py` writes `<out>/classified.tsv` and prints the counts per class and every situation whose class differs from
`baseline.tsv`. After a change to migate, rerun, read each moved situation, and copy the new `classified.tsv` over
`baseline.tsv` in the same commit as the change.

The classes, in the order `run.py` decides them:

- **passes as the tools expect** / **flagged (stricter than the tools)**: for a `safe` situation, whether migate raised
  an error or warning.
- **out of migate's stated scope**: listed in `OUT_OF_SCOPE`, with the reason.
- **flagged as the tools expect**: an error or warning from a rule in `expect`.
- **through Squawk (MG820)**: only Squawk's finding flagged it.
- **named as not checked (MG801)**: migate said it cannot judge this kind of object.
- **flagged differently**: another rule raised an error or warning.
- **out of scope (locks)**: a lock-only hazard, left to Squawk.
- **missed (a note only)** / **missed**.

MG411 (no lock timeout) fires on almost every `ALTER`, because no fixture sets one, so it counts only for the
situations in `LOCK_CASES`.

## Real projects

The situations above are other tools' test cases. `projects/` asks the other question, how often migate alarms on real
changes that shipped fine: it replays real projects' migrations release by release, one folder per project, their
files fetched at run time and never stored here. See `projects/README.md`.
