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

## Real release histories (`history.py`)

The situations above are other tools' test cases. `history.py` asks the other question, how often migate alarms on
changes that shipped fine. It replays Mattermost's PostgreSQL migrations release by release (v6.4.0 to v12.1.0, every
`x.y.0` tag): one fixture per pair of consecutive releases, the older release's `.up.sql` files on `main`, the newer
one's on `pr`. Mattermost writes that its schema stays compatible with older servers back to the last ESR, so each
alarm is a false-positive candidate until the change is read.

```
GH=gh python3 -I corpus/history.py fetch /some/cache        # Mattermost's files: AGPL-3.0, keep them out of this repo
python3 -I corpus/history.py run /some/dir/migate /some/cache /some/new/dir
```

`history-mattermost.tsv` classifies every error and warning of the run (MG411 and MG806 left out, as above), with the
basis of each verdict: **V** I read the code or the SQL, **R** the project's own migration comment says so, **U**
assumed. On 53 pairs, 10 changed no migration, 29 were quiet and 14 raised 33 alarms:

| Class | Alarms | Meaning |
|---|---|---|
| true | 3 | the older release breaks: v9.8 still queried a table v9.9 dropped; v12.0 dropped a view the last ESR reads, and v12.1 put it back; v11.7 refuses a duplicate policy name v11.6 still saves |
| fp-schema | 0 | the schema alone shows the older release is unaffected, so migate could tell; the first run raised 8, all since fixed |
| fp-code | 11 | breaking by the schema, judged harmless because the older code never did the affected thing; only the base version's tests or code could show it |
| ask | 16 | warnings that ask for a check migate cannot make: 9 out-of-order files (backports to a release branch), 7 enum values added |
| cost | 3 | an index dropped with nothing left to serve its queries, on a table that is small, empty or of unknown size |

Only **true** is a confirmed verdict about the older release breaking. Of the 33 verdicts, 18 rest on the code or SQL
(V), 7 on the project's own comments (R) and 8 are assumptions (U): 7 of the 16 **ask** alarms (what the old
code does with an enum value it never met) and the size of one table. So the run confirms 3 breaks; it does not show
the other 30 harmless.

The run has no seed rows, no old-app `test` and no Squawk, so it measures the schema diff and the sandbox's storage
check only, not migate's primary mixed-version test. Calibrated with `--plant`: a planted `DROP COLUMN` of a base
column raises MG201, a planted `ADD COLUMN IF NOT EXISTS` of the same column stays quiet, and `/usr/bin/true` as the
binary is reported as giving no output.
