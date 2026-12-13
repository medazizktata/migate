# migate: the product

**A free, offline release gate for database migrations. Before you deploy, it runs the version of your app that is still
live against the database your new migrations produce, and stops the release if the old app would break.** It works with
the migration tool, database and hosting you already use.

Status (2026-12-05): partly built; 0.2.0 published 2026-12-05 (`CHANGELOG.md`). Built and tested on SQLite and PostgreSQL:
the migration record and order checks, the throwaway-database run, the old app's tests against the new schema, the
schema comparison (with changes it cannot model named as not checked), the live-use check for dropped columns,
lost-row and lost-value counts, and, at release, the comparison with production's migration history. The
throwaway-database run is also built on MySQL 8.4, with limits ("Where it stands"). Each capability
below is marked **built** or **planned**, and a built one states its **limit** where an independent audit of
2026-12-02 found one; "Where it stands" and "Known limits" at the end have the detail.

## The problem

**Most deploys briefly run two versions of your app against one database.** Kubernetes and Fly.io roll out gradually by
default; on Heroku the old release keeps serving while the release phase migrates; Vercel keeps old deployments serving
for 12 to 24 hours; Cloudflare Workers can roll out gradually. Migrations usually run first, so for a while the *old* code talks to the *new* schema.

If the new schema breaks the old code, production fails, even though every test passed. It happens at companies with
large, careful engineering teams:

- **Snowflake, December 2025:** "a backwards-incompatible database schema update"; old release packages "errantly
  referenced the updated fields". 13 hours, 10 of 23 regions.
- **GitHub, August 2025, twice:** a column "no longer in direct use" was dropped, but "our ORM continued to reference the
  dropped column". GitHub then temporarily blocked all column drops.
- **GitLab #5171, severity 1:** a migration left running Rails processes generating "SQL queries invalid with the new
  schema". GitLab's public tracker labels 101 of its production incidents as caused by a database migration.
- **Buildkite, 2026:** a column rename where an AI-assisted workflow added the safety override itself.

Around that core problem sit smaller, everyday ones: an applied migration edited after production ran it, a migration
merged from an old branch that runs out of order (or, with some tools, never runs at all), and production's migration
history drifting from what the repository says.

Sources and the full census of 41 incidents: `research/validation.md`.

## Why existing tools do not solve it

| What exists | What it does | What it misses |
|---|---|---|
| Migration linters (Squawk, MigrationPilot, strong_migrations, django-migration-linter) | Read the migration's SQL or code and flag risky statements | Each covers one database or one framework; reading text cannot see that the *old app* still uses a column, or that an *added* column breaks its queries |
| Your migration tool (Prisma, Drizzle, Payload, Rails, Django, Flyway) | Runs migrations; some keep checksums | Guards only its own history, often only with a warning; none checks the running app |
| Atlas | Schema management with lint and drift checks | Works on top of five migration tools' directories (Flyway, Liquibase, golang-migrate, goose, dbmate); its analysis of triggers, views and most databases needs a paid login |
| DbProof (2026, beta) | Runs your migrations on a copy of production's schema in CI | PostgreSQL and GitHub only, hosted, needs an account, and only warns about a dropped column |

Linting is crowded: hundreds of new "migration linter" repositories appeared in 2026. What nobody offers for free, for
any database and any migration tool, is the release decision itself: **will this migration break the version still
serving traffic, and does it match what production actually ran?**

## Who it is for

- **Product teams that deploy continuously** with a web framework and a migration tool: the people who own the outage
  when a migration breaks the running app, and who do not have a database platform team.
- **Platform and DevOps engineers** who want one gate for every team's stack instead of one linter per framework.
- **Teams that let AI agents write migrations.** Agents generate migrations and safety overrides quickly; the gate checks
  the effect, not the agent's confidence.

## What it does for you

**On every pull request, in CI (no production access):**
1. **Old app, new schema.** migate builds a throwaway database, runs your own migrate command to the pull request's
   version, then runs the still-live version's tests (or loads its models and runs its queries) against it. If the old
   app breaks, the gate fails, and the pull request comment says which test and which change. *Built for SQLite and
   PostgreSQL, with the tests (not yet the models-and-queries fallback); the tests are first run on the old version's
   own database and on one with its tables dropped, so a run that never touched the database is reported as "not
   checked"; the rows that run writes stay for the migrations and the lost-data checks, and the seeded database,
   copied first, is put back and migrated again so the run that judges the change starts from the seed alone. The "still-live version" is the commit `migate ledger record` last wrote to `<ledger>.deployed` on
   the base branch; without that record it is the base branch's tip, with a warning when that branch holds migrations
   production has not run. Limits: one live version per run; the old app is a fresh process started after the
   migration. Planned: the pull request comment (today the end of the test output is shown), several live versions
   in one run, and the pre-boot mode Rails needs.*
2. **A fast schema check.** It compares the schema before and after and names risky changes: dropped or renamed columns,
   NOT NULL without a default, narrowed types, new constraints or triggers. For a dropped column it checks whether any
   live version still uses it, using each framework's own rules (in Rails, a column is in use unless it is listed in
   `ignored_columns`). *Built: the comparison and its rules, and the live-use check (MG212), which searches the live
   version's code with patterns each migration tool's data file declares. Limits: for the tools whose apps write SQL by
   hand (dbmate, Supabase, Wrangler D1) a use counts only when the column's name is within three lines of its table's
   name; code stored in the database (a function's body) is not searched.*
3. **The migration record.** It keeps a hash of every migration production has run. Editing or deleting one fails the
   gate; so does quietly rewriting the record, or recording a change's own edited copy of a migration the base branch
   holds (MG003). An edit that seems to touch only comments fails too (MG007, worded apart from a real edit, MG001),
   since reading comments can go wrong. *Built, once `migate ledger record` has recorded what production ran: with no
   ledger file nothing is frozen, and an MG801 note says so; a change that moves `ledger` in `migate.toml` is checked
   against the base's file, with a note. Limits: the comment reader misreads some syntax, which changes only the
   finding's wording; an edit recorded on the base branch itself (checked against itself) is not caught.*
4. **Order.** A migration merged from an old branch is flagged, as an error where your tool would silently skip it.
   *Built.*

**At release (with a read-only production credential):**
5. **Does production match the repository?** It reads your tool's own history table and stops on any difference.
   *Built: `migate history` runs a command you give it that prints production's applied migrations, and compares
   them with the repository and the ledger (MG010-MG012).*
6. **Will it fail on real data?** For each risky change it asks production one bounded, read-only question: how many rows
   would violate the new NOT NULL, are there duplicates for the new UNIQUE, is the index you are dropping still used.
   Only counts leave production. *Planned.*
7. **Optional rehearsal** on a copy of production, for teams that can make one: catches data loss and measures how long
   the migration really takes. *Built for PostgreSQL: `migate rehearse` runs the pending migrations on a copy your
   commands make (`[rehearsal]`), times them, compares the copy's history, and refuses an unmasked copy without a
   recorded reason ([`guides/rehearsal.md`](guides/rehearsal.md)). The base version's tests do not run on the copy.*

**When a breaking change is intended,** you mark it as the "contract" step of an expand/contract change, naming the
object and giving a reason. The override is listed in the pull request comment for a human to see, and it does not
cover a column the live-use check (MG212) finds in the live version's code. *Built, for the throwaway-database run: a comment in a new migration,
`-- migate: contract drop-column users.legacy -- unused since v42`, turns that one finding into a note; no reason, or no
matching finding, fails (MG901); a failing old-version test can never be accepted. Planned: the pull request comment
that lists accepted contracts.*

An illustrative pull request comment (the format is not built yet):

```
migate: 1 error, 1 warning                                   engine: postgres 17 · migrator: rails

✗ MG212  orders.legacy_code is dropped, but the live version still uses it
          (not in ignored_columns at main@4f2a1c). Ship ignored_columns first, deploy, then drop.
✗ MG810  live version's tests fail against the migrated database:
          test_orders_with_archive — PG::UndefinedColumn: column "legacy_code" does not exist
! MG004  20251231000000_late_branch sorts before the last migration production ran; Rails will run it out of order.
Contracts accepted: none
```

## How it fits into your workflow

1. **Day one, no database needed:** add migate to CI. It records what production ran and checks edits and order. This
   works for every database from the first release.
2. **Then the pull-request gate:** point it at your test command. It runs your old app against the new schema in a
   throwaway database (SQLite in a file, Postgres in a few seconds).
3. **Then the release step:** give the release job a read-only credential for the history comparison and the production
   counts.
4. **Optionally, rehearsal** on a copy of production.

Each step is useful on its own; none requires the next.

## Large databases

**The main check does not touch production data.** The old app's tests run against a throwaway database built from your
migrations, empty or filled by your tests' own fixtures. A 5 TB production database and a 5 MB one give the same
throwaway schema; only a very large schema or a long migration history makes that step slower. The rollback check
(`readback`) runs the same way; the reverse direction (the new app on the old schema, when code ships before its
migration) is planned.

Size matters in three places, and migate handles each without copying production:

| Question | Why size matters | What migate does |
|---|---|---|
| Will the migration fail on existing rows (NOT NULL on a column with NULLs, UNIQUE with duplicates)? | Counting violations means scanning big tables | Bounded, time-limited, read-only queries at release; statistics before scans (Postgres keeps a NULL fraction per column), sampling, or a read replica. A timeout reports "not checked", never "fine". |
| Will it lock the table or run for hours? | Locks and rewrites grow with table size | Migrations must set a lock timeout (MG411, PostgreSQL); lock findings from Squawk are imported. Planned: the catalog's row estimate (no scan) turning a risky change on a big table from a warning into an error. Running big changes online is the job of tools like gh-ost, pt-online-schema-change or pgroll. |
| Will it lose or corrupt data (backfills, table rebuilds)? | A full copy for a rehearsal is impractical at terabytes | The rehearsal stays optional and uses a copy-on-write clone (a Neon branch, an Aurora clone, a filesystem snapshot) or a sampled subset. Without one, data-changing statements are to be flagged for human review (planned). Built today: row counts before and after the migrations on the throwaway database, holding what a `seed` command and the old tests wrote, catch rows a migration deletes and values it blanks without deleting a row (a cascade-deleting table rebuild, an
`ON DELETE SET NULL` cascade and an `UPDATE ... = NULL` included). |

**One trap migate refuses to fall into:** a backfill (`UPDATE ... SET ...`) is instant on an empty throwaway database and
can take hours in production. "It ran fast in the sandbox" is never read as safe; data-changing statements are to be
weighed against production's row estimates (planned). Projects with many databases (one per tenant) get the read-only checks per database,
within a time budget.

Not yet measured: all tests so far used small schemas and little data. A spike on tables with tens of millions of rows is
planned before large-database support is claimed.

## Principles

- **It guards your migration tool; it does not replace it.** You keep Prisma, Drizzle, Payload, Rails, Django, Supabase,
  dbmate or Wrangler D1; migate runs your own command. Other tools (Flyway, Alembic, goose) are not supported yet.
- **Any database, any host.** Support is a plug-in per database and per host, not a promise for one platform. SQLite
  (including Cloudflare D1) and PostgreSQL come first; MySQL 8.4 follows (built, with limits); MariaDB and SQL Server
  after.
- **Free, offline, no account.** One binary, Apache-2.0. Your schema and data never leave your machines. No paid tier is
  planned.
- **Honest output.** When it cannot check something (a test run that never touched the database, an object kind a reader
  cannot see), it says "not checked", never "fine". *Holds today for a run that failed or could not be judged (exit 3).
  Not yet for a check that was never configured or had nothing to look at: no `[sandbox]`, no ledger, no row in any
  table (an MG801 note) and a sandbox on another engine version than production's all exit 0.*
- **Every rule earns its place.** Each rule has a case it must fail and one it must pass, and is shown failing by
  deliberate sabotage before it ships. *Holds per rule. Not yet per condition or per migration tool: the Rails path of
  MG212, for one, has no end-to-end test.*

## What it is not

- **Not a migration tool:** it never writes migrations or changes how yours run.
- **Not a lock linter:** most migration incidents are locks and timeouts on large tables. migate checks that migrations
  set a lock timeout (PostgreSQL; not yet on MySQL, where an MG801 note says so) and imports findings from Squawk rather than
  re-implementing them; using production row estimates is planned. It does not promise zero-lock migrations.
- **Not a zero-downtime executor:** tools like pgroll perform expand/contract for you; migate checks that you did it.
- **Not a backup or rollback tool:** printing the restore point and the exact restore command at release is planned;
  it never restores for you.
- **Not for schemaless stores:** MongoDB gets the migration record and history checks only.

## What makes it a better wheel

| | Linters | Atlas | DbProof | migate |
|---|---|---|---|---|
| Runs the *old app* against the new schema | no | no | no | **yes** |
| Catches an *added* column breaking the old app's queries (GitLab #5171) | no | no | no | **yes on PostgreSQL**, through prepared statements (MG814); an ORM's column cache needs the pre-boot mode |
| Works with your existing migration tool | yes | 5 formats (Flyway, Liquibase, golang-migrate, goose, dbmate) | 4 tools | **yes (data files per tool)** |
| Databases | one each | several (most paid) | PostgreSQL | **any, by plug-in** |
| Account or login | no | for most checks | yes | **no** |
| Overrides need a reason | no | no | no | **yes** |
| Compares with production's own history | no | paid | yes | **yes, read-only** |

## Supported first

- **Databases:** SQLite (including Cloudflare D1), then PostgreSQL, both in the first release; MySQL 8.4 built since,
  with limits; MariaDB and SQL Server after.
- **Migration tools:** Payload, Prisma, Drizzle, Wrangler D1, Rails, Django. Each is a short data file, so adding one is
  usually a file, not code.
- **CI:** any CI that can run a binary; a GitHub Action, SARIF for GitHub code scanning, and one pull request comment
  that is updated, not repeated.
- **Install:** one binary through Homebrew, npm (`@medazizktata/migate`) and a GitHub Action; a pip package
  (`migate-cli`) is planned.

## How we will know it works

- **It catches the real patterns:** the GitHub and CircleCI patterns are reproduced as fixtures and must fail; safe
  changes must pass. (Shown in a spike on Django, Rails and a real Payload app.) The GitLab #5171 pattern, as it hit
  processes already running, is seen on PostgreSQL through the statements the old tests prepared (MG814); an ORM's
  in-memory column list waits for the pre-boot mode.
- **Few false alarms:** a safe contract step (a column the old code no longer uses) must pass; every false alarm found
  becomes a fixture.
- **It stays fast enough:** up to three runs of the old version's tests per live version (on its own database first,
  after the migration, and on the database with its tables dropped, so a run that never used the database is caught).
  A failure before or after the migration adds one run, to tell a flaky test from a break.
  Measured at 3.5 to 6 minutes on a real Payload app whose integration suite takes about 97 s, seconds on small apps;
  the schema check is under a second. Cutting the two calibration runs is open work.
- **People keep it on:** adoption, and how often teams disable a rule, once it is public.

## Risks we know about

- **Getting noticed.** The space is crowded with new tools; trust and adoption are the hard part, not capability.
- **Teams need tests that touch the database.** The old-app test is only as good as the tests it runs; without them,
  migate falls back to the schema check and says so (an MG810 note); model probes are planned.
- **Rails needs a special run** (the old app booted before the migration), which no test runner does out of the box.
- **One maintainer, many integrations.** Keeping migration tools as data files and the core small is the defence.
- **Only partly tested so far:** MySQL (8.4, with stand-in migrate commands; no real migration tool run on it yet),
  SQL Server, production D1, real CI runners and large databases.

## Where it stands (2026-12-02)

| Part | State |
|---|---|
| Research: the gap, validation against 41 incidents, a blind review of the decisions | done (`research/`) |
| Spikes: real migration tools in a throwaway database; the old-app test on Django, Rails and Payload | done (`research/spike-7.md`, `research/spike-31.md`) |
| Migration record and order rules, eight migration-tool definitions | built and tested in the core |
| `migate check` and `migate ledger record`: the migration record and order checks on a real repository, no database needed | built and tested (shown on a clone of a real Payload app) |
| The SQLite schema reader (and a throwaway SQLite database), producing the shared schema model | built and tested; several database files and deferrable foreign keys included |
| The schema diff and its breaking-change rules (drops, NOT NULL, narrowing, defaults, constraints, views, triggers, enums); `migate rules` lists every rule | built and tested in the core |
| The live-use check for dropped columns (MG212): the base version's code searched with each migration tool's patterns | built and tested (the Rails rule has unit tests only, no end-to-end test) |
| `migate check` with `[sandbox]`: migrate a throwaway SQLite, PostgreSQL or MySQL database at base and HEAD, diff, run the base version's tests | built and tested (fresh mode; Rails needs the pre-boot mode, not built) |
| Test runs proven to use the database (MG813); rows lost by the migrations (MG105), or emptied outright in their text (MG107) | built and tested (MG105 needs rows, from `seed` or the base tests; MG107 reads SQL migration files only) |
| A blind test drive on real Django, Rails, Drizzle, Prisma and D1 projects | done (`end-to-end-testing/2026-11-19-test-drive-1.md`); its findings are being fixed |
| The PostgreSQL engine: a throwaway local server per run and a catalog reader, behind an engine plug-in interface | built and tested on PostgreSQL 15 to 19, the majors the PostgreSQL project supports, a window that follows its own
end-of-life dates (partitions and extension objects skipped; an extension that owns a view stops a run that has a `test`, exit 3) |
| The MySQL engine: a throwaway server per run from an image (`mysql:8.4` by default) through `docker`, read through the container's own client, and an `information_schema` reader | built and tested on the official `mysql:8.4` image with stand-in migrate commands (`docs/guides/sandbox.md`, "MySQL"); limited: lock waits, rewrites, the binary log, prepared statements and transaction rules are not checked (an MG801 note says so on every run), no `target_version` syntax check, no `rehearse`, no MariaDB |
| `migate history`: production's migration history against the repository and the ledger (MG010-MG012) | built and tested (`end-to-end-testing/2026-11-21-history-on-real-tools.md`) |
| `migate rehearse`: the pending migrations on a copy of production made by your commands, timed (PostgreSQL) | built and tested (end-to-end on a local server standing in for production) |
| The pre-boot runner, the read-only production counts, PR comment | planned (backlog) |
| Releases | 0.1.0 (2026-11-25), 0.2.0 (2026-12-05; `../CHANGELOG.md`): binaries for macOS and Linux, a Homebrew tap (`brew install medazizktata/migate/migate`) and a GitHub Action (`uses: medazizktata/migate@v0.2.0`, unlisted on the Marketplace) and an npm package (`@medazizktata/migate`); no pip package yet |

Name: migate. Licence: Apache-2.0. Language: Rust.

## Known limits (2026-12-03)

What an independent audit of commit `0633db7` found the built parts do not do, less what has been fixed since. Each is
a limit to plan around, not a promise; the tracker holds the full list and the fixes.

- **Exit 0 is not "checked and safe" by default.** Warnings exit 0, and so does a check that had nothing to look at
  (no `[sandbox]`, no ledger, no row in any table), each now named by an MG801 note. `--strict` (or `strict = true`)
  makes the second exit 2, and of the warnings those about locks, table rewrites and dropped indexes (MG206, MG208,
  MG402, MG411 to MG414). Other warnings still exit 0, findings imported from Squawk (MG820) included.
- **Lost data needs rows.** The lost-row, lost-value and overwritten-value checks read what `seed` and the base tests
  wrote; a suite that deletes its own rows leaves none, which an MG801 note says. `migate rehearse` runs on
  production's own rows, without the overwritten-value check.
- **`target_version` is partial.** On SQLite it checks a fixed list of newer constructs, not every one. On PostgreSQL
  there is no syntax check: the run must happen on production's major, and `MIGATE_PG_BIN` overrides that choice. On
  MySQL there is none either: the run must use production's image (`image`).
- **Locks, rewrites and replica lag are warnings** (not checked at all on MySQL), and the lock watch does not see an explicit `LOCK TABLE` or, before
  PostgreSQL 17, a `REINDEX`.
- **Processes a project's command leaves running are not stopped** after a successful run (one that keeps the
  command's output open is, after five seconds). After `kill -9`, the next sandbox run in the same `TMPDIR` removes
  what the killed run left; one in another `TMPDIR` does not.
- **Django squashes:** removing the files a squashed migration `replaces` is reported as MG002.
- **Supabase on PostgreSQL 18 or later with a `test` cannot be judged** (exit 3) until extension-owned views are left
  out of the emptied-database step.

## Direction (the owner's, 2026-11-19)

- The goal is any database and any host, reached through the architecture: the ledger and production-history layers
  work for every engine from the first release; breaking-change detection is a plug-in per engine (a throwaway database
  plus a schema reader), and reaching production is a plug-in per host.
- D1 is one host of the SQLite engine, the way RDS is one host of PostgreSQL. SQLite is the first engine to build and
  dogfood; PostgreSQL ships in the same first release and leads the public launch.
- Independent and pluggable into any system; no vendor is a dependency of the core. The general solution comes first;
  a feature dedicated to one vendor only once it works for most databases.
- Rust; Apache-2.0; pure open source, no revenue.

## Next

- The next release (`docs/releasing.md`): the work on `main` since 0.1.0, once it is tried on real projects
  (`docs/end-to-end-testing/`).
