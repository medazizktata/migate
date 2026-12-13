# Real projects: release histories replayed

The situations in `../situations.json` are other tools' test cases: they show whether migate catches each kind of
hazard. This folder asks the other question, how often migate alarms on real changes that shipped fine. Each project
here publishes its migrations. Mattermost, Synapse and Temporal also promise in writing that consecutive releases are
compatible, so every error or warning migate raises on one of their releases is a false-positive candidate until the
change is read.

One folder per project:

| File | Holds |
|---|---|
| `project.py` | where the project's migrations are, which release tags count, how its files are named and applied in a fixture, and its compatibility promise |
| `pins.tsv` | each release tag and the commit it was read at, so a rerun reads the same files even if a tag moves |
| `alarms.tsv` | migate's verdict on each alarm of the last classified run (once classified) |

## What this repository holds, and what it never does

A project's files are fetched at run time into a cache outside the repository, as linters that test themselves against
real code do (Ruff's ecosystem check, mypy_primer): only the list of projects, pinned to commits, lives here. The
projects here are AGPL-3.0, which Apache-2.0 code cannot include, or add conditions of their own, and a
proprietary project's files could not be included at all. So this folder holds:

- facts about each project: its URL, licence, folder layout, release tags and their commits;
- migate's own output and verdicts, in our own words. A verdict may name a table, a column or a file, and say what the
  code does, but never copies the project's code or SQL.

Never commit a project's migration files, fixtures built from them, or excerpts of its code. A project that does not
publish its migrations, or whose terms forbid automated download, does not belong here.

## Running a replay

```
GH=gh python3 -I corpus/projects/replay.py fetch <project> /some/cache       # updates <project>/pins.tsv
python3 -I corpus/projects/replay.py run <project> /some/dir/migate /some/cache /some/new/dir
```

One fixture per pair of consecutive `x.y.0` releases: the older release's migrations on `main`, the newer one's on
`pr`, applied by plain `psql` on a throwaway PostgreSQL. `<out>/pairs.tsv` has one row per pair: files added and
edited, files the replay cannot apply (`unseen`, a project's code-based migrations), and the alarms. Copy the binary
first, so no other build can replace it mid-run; the run stops if it changes. `--plant <sql>` adds one more file to
every pair's newer release, to calibrate a run both ways.

## Adding a project

1. It must publish its migrations as SQL, and to count false alarms, say in writing that consecutive releases are
   compatible (or which are).
2. Write `<name>/project.py`: `REPO`, `FIRST` (the first release, as a tuple), and `files(commit)` returning
   `(name in the fixture, path in the repository, blob sha)` for each migration, plus the paths it skips. Names must
   sort in the order the project applies the files, start with a number unique to the file, and keep that number in
   every release: a file renamed between two releases is a migration migate sees removed and another added. Optional:
   `finish(releases)` (names computed over every release), `APPLY` (the fixture's migrate script) and
   `prepare(bytes)` (placeholders the project's own tool fills).
3. Fetch, run, and calibrate with `--plant`: a planted break must raise its rule, a planted harmless change must not,
   and `/usr/bin/true` as the binary must be reported as giving no output.
4. Classify every error and warning in `<name>/alarms.tsv`, as below, and add the project's results here.

## Classifying alarms

`alarms.tsv` has one row per error or warning (MG411 and MG806 left out: no fixture sets a lock timeout, and lock
hazards are Squawk's), with a class and the basis of the verdict: **V** the code or the SQL was read, **R** the
project's own migration comment says so, **U** assumed.

| Class | Meaning |
|---|---|
| true | the older release breaks on the newer schema |
| fp-schema | the schema alone shows the older release is unaffected, so migate could tell: a bug to fix |
| fp-code | breaking by the schema, judged harmless because the older code never did the affected thing; only the base version's tests or code could show it |
| ask | a warning asking for a check migate cannot make |
| cost | an operational cost rather than a break (an index dropped with nothing left to serve its queries, writes held while an index builds) |
| note | no longer an alarm: a later migate reports it as a note; the row keeps its verdict |

## Mattermost

Team chat, Go, PostgreSQL; v6.4.0 to v12.1.0. Mattermost writes that its schema stays compatible with older servers
back to the last ESR. On 53 pairs, 10 changed no migration, 25 were quiet and 18 raised 38 alarms:

| Class | Alarms | Detail |
|---|---|---|
| true | 3 | v9.8 still queried a table v9.9 dropped; v12.0 dropped a view the last ESR reads, and v12.1 put it back; v11.7 refuses a duplicate policy name v11.6 still saves |
| fp-schema | 0 | the first run raised 8, all since fixed: these were found on this data, so this 0 is not a measure on unseen code |
| fp-code | 11 | |
| ask | 9 | 2 out-of-order files (backports to a release branch) whose neighbours migate cannot read whole, 7 enum values added |
| cost | 15 | 3 indexes dropped, on a table that is small, empty or of unknown size; 12 plain `CREATE INDEX` on tables every server had (MG414), `posts` twice; Mattermost builds its later indexes `CONCURRENTLY` |
| note | 7 | out-of-order files touching nothing the files run after them touch (MG004 as a note since migate reads that) |

Only **true** is a confirmed verdict about the older release breaking. Of the 38 alarms, 23 rest on the code or SQL
(V), 7 on the project's own comments (R) and 8 are assumptions (U): 7 of the 9 **ask** alarms (what the old code does
with an enum value it never met) and the size of one table. So the run confirms 3 breaks; it does not show the other
35 harmless.

The run has no seed rows, no old-app `test` and no Squawk, so it measures the schema diff and the sandbox's storage
check only, not migate's primary mixed-version test. Calibrated with `--plant`: a planted `DROP COLUMN` of a base
column raises MG201, a planted `ADD COLUMN IF NOT EXISTS` of the same column stays quiet, and `/usr/bin/true` as the
binary is reported as giving no output.

## Synapse

The Matrix homeserver, Python, PostgreSQL; v1.100.0 to v1.166.0. Synapse keeps its `SCHEMA_COMPAT_VERSION` at or
below the previous release's schema version, so it declares every consecutive pair compatible. No migate fix was tuned
on it, so it measures migate on code it had not seen. The replay applies the version-72 schema snapshot and the SQL
deltas after it, as Synapse does on a new database. It cannot apply the Python deltas (2 added in this window, in
v1.146 and v1.164) or the background updates Synapse runs later, mostly index builds: an alarm about an object those
create would be the replay's, and none was.

On 66 pairs, 29 changed no migration, 35 were quiet and 2 raised 2 alarms, both **ask**:

| Class | Alarms | Detail |
|---|---|---|
| true | 0 | |
| fp-schema | 0 | |
| fp-code | 0 | |
| ask | 2 | 1 file added to a schema version earlier releases applied, referencing a table a file run after it changes (MG004); 1 queued background job deleted, which Synapse removed as not rollback-safe (MG105) |
| cost | 0 | Synapse builds its indexes in background updates, not in its SQL files |
| note | 13 | out-of-order files touching nothing the files run after them touch: the first classified run raised them as MG004 warnings |

Each of the 14 out-of-order files touches no table or sequence the files applied after it touch (read from the SQL),
so the order never mattered. migate now reads that for itself: 13 are notes, and the fourteenth stays a warning because
it references a table a later file alters, which only a reading of both shows to be harmless. Calibrated with `--plant` on
the last pair: a planted `DROP COLUMN` of `users.creation_ts` raises MG201, a planted `ADD COLUMN IF NOT EXISTS` of it
stays quiet, and `/usr/bin/true` as the binary is reported as giving no output. A first run numbered files by their
rank within one release; a file Synapse later added before others in its version shifted their numbers, and migate
reported the renamed files as failed migrations (9 MG803). Numbers now come from every release at once, and `run`
counts any file a fixture renames, so the same mistake shows.

## Temporal

The workflow engine's server, Go, PostgreSQL among its stores; v1.20.0 to v1.32.0. Temporal upgrades in place and
rolling, "update the database schemas, then roll out the new server binary", so the older release runs on the newer
schema until the rollout ends, and every consecutive pair is declared compatible. No migate fix was tuned on it. The
replay applies the persistence schema and the visibility schema (Temporal keeps them in two databases; no name is in
both) folder by folder, each in its manifest's order, as `temporal-sql-tool update-schema` does. That tool never
reads a folder twice, so the replay keeps what an upgraded database holds: v1.32.0 folded visibility v1.10 to v1.13
into one new file that only a new database runs, and the replay keeps the four applied files instead. Files are
numbered by the release that first shipped them, so a release only appends, as on a server; numbered by schema, every
persistence file a release added sorted before applied visibility files, and the first run raised 8 MG004 for that.

On 12 pairs, 2 changed no migration, 2 were quiet and 8 raised 39 alarms (5 errors, 34 warnings):

| Class | Alarms | Detail |
|---|---|---|
| true | 0 | |
| fp-schema | 0 | |
| fp-code | 8 | v1.25 dropped the Nexus tables v1.24 reads, only behind Nexus, which v1.24 shipped off: a v1.24 server run with Nexus on breaks; two columns re-added NOT NULL with a default that v1.24 never names, and one that v1.27 always writes from a Go string (MG204 and MG209 each) |
| ask | 0 | |
| cost | 31 | 24 STORED generated columns added to `executions_visibility`, each a table rewrite under an exclusive lock (MG208); 7 plain `CREATE INDEX` on it (MG414) |

All 39 rest on the code or SQL (V). Temporal also edited files of versions it had already shipped, in four
pairs (`pairs.tsv`, `edited`): an upgraded database never runs the new text. The replay has no ledger, so migate
says that edits are not checked (an MG801 note) rather than raising MG001. Three columns, dropped and re-added in v1.25 and
v1.28, lose what each row held; the replay has no rows, so MG106 could not count it. Calibrated with `--plant` on the last
pair: a planted `DROP COLUMN` of `executions_visibility.workflow_type_name` raises MG201, a planted `ADD COLUMN IF NOT
EXISTS` of it stays quiet, and `/usr/bin/true` as the binary is reported as giving no output.

## Documenso and LobeChat

TypeScript apps on PostgreSQL, with Prisma and Drizzle. No written compatibility promise was found for either, so an
alarm is judged by reading the older release's code, and the verdicts are per release, not per alarm (no `alarms.tsv`).
They were replayed to set migate beside Squawk (`replay.py lint`): `docs/research/linter-comparison.md`.
