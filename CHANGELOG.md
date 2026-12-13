# Changelog

## Unreleased

- **Drizzle Kit 1.0 (`migrator = "drizzle-v1"`):** its `<out>/<YYYYMMDDHHMMSS>_<name>/migration.sql` folders are
  read, and its history by folder name (`drizzle.__drizzle_migrations` on PostgreSQL). A 1.0 project had no journal,
  so `migrator = "drizzle"` found nothing and exited 3; it now says `files here match: drizzle-v1`, and `migate init`
  picks it. A late migration is not MG004 there: Drizzle 1.0 runs it. Tried with drizzle-kit 1.0.0-rc.6 on
  PostgreSQL 19 and SQLite.
- **A contract marker whose reason is only the printed placeholder is MG901 (exit 0 to 2).** The trigger marker
  migate prints (`-- <why the old app never writes a row it refuses>`) and the settings marker (`-- <reason>`), pasted
  unedited, accepted the finding; so did a project's own `CONTRACT: <why>`. A reason that is only `<...>` now
  accepts nothing.
- **A PostgreSQL trigger changed through its function is MG504 (exit 0 to 2).** `CREATE OR REPLACE FUNCTION` with a new
  body changes what every trigger executing it does, while the trigger's own definition stays the same, so it passed.
  A function called from inside that function is not followed.
- **A ledger entry a change adds must match the base branch's copy of that migration (MG003, exit 0 to 2).** A branch
  that edited a migration the base already held, which the base's ledger had not recorded yet, and recorded its own
  copy, passed: production runs the base's. An edit to such a migration without recording it still passes, as before.
- **`migate rehearse` reads MG107 too (exit 0 to 2).** An `UPDATE` without `WHERE` that sets a column production has to
  one literal passed a rehearsal: counting rows and values on the copy cannot see it. `migate check` flagged it. A
  rehearsal now reads the migrations production has not run for that and for a `DELETE` without `WHERE` or a
  `TRUNCATE`, as a check does.
- **`migate ledger record` runs at once keep every entry.** Each run read the ledger, added its migration and wrote
  the file back through one shared temporary name: one run failed, or several printed `recorded` and exited 0 while
  only the last one's entry was kept, so a migration production ran was no longer frozen. A run now holds a lock
  from its read to its write.

## v0.3.0 (2026-12-13)

- **A change that switches off its own check is now an error (MG801, exit 0 to 2).** Removing the `[sandbox]` section,
  or `test` in it, from `migate.toml` (or the `--config` file), and setting `base` there to the change itself
  (`HEAD`), passed with nothing said. A removal that is meant is accepted by a line the same change adds to that file:
  `# migate: contract not-checked sandbox -- <reason>`.
- **Passwords and tokens printed as a parameter are hidden too** (`?password=...`, `password=...`, `PGPASSWORD=...`,
  `authToken=...`) in every report and message. Only a URL's `user:password@` was.
- **A migration the migrate command leaves out is no longer a pass (MG804, exit 3).** migate compares the tool's
  history with the migration files after each migrate run, in `check` and `rehearse`. A command that exited 0 without
  running the change, at the base or at HEAD, gave exit 0 with nothing said. A `history_query` must return each
  migration's version or name. For a Django app the history never names (not installed), an added migration is an MG801
  warning.
- **A flaky test of the old version no longer fails the change (MG810, exit 2 to 0).** When the old version's tests fail
  on the migrated database, migate puts that database back as it was and runs them once more. Failing twice is the
  error it was; passing the second time is a warning that shows the first failure, also with `--strict`. Where the
  database cannot be copied there is no second run. A real break now takes one test run longer to report.
- **A foreign key whose only change is its `ON DELETE` action is now a warning (MG303, exit 2 to 0), also with
  `--strict`.** The old version's writes all still pass; the warning says what its deletes now do to the rows that
  reference the deleted one. It stays an error when the new action can refuse a delete that went through before:
  `CASCADE` to `RESTRICT`, or to `SET NULL` on a `NOT NULL` column, for example.
- **No false MG814 on a statement with over 100 parameters** (an insert of many rows): migate gave it 100, and reported
  PostgreSQL's "wrong number of parameters" as a break.
- **A large migration no longer takes minutes on PostgreSQL.** Recording which locks each statement took slowed down
  with every table one transaction touched: 800 new tables in one migration took 208 s, now 5 s, with the same report.
- **`--strict` (or `strict = true`) now also fails (exit 2) on the warnings about locks, table rewrites and dropped
  indexes:** MG206, MG208, MG402, MG411, MG412, MG413 and MG414. They exited 0. A gate that uses `--strict` can turn
  red on a change it passed before: set a lock timeout, build the index concurrently, or accept the finding with a
  contract marker and its reason. Without `--strict` nothing changes.
- **Projects that pin pnpm or yarn under `devEngines`** can run the bundled Drizzle, Prisma, Payload and Wrangler
  commands, and the install `migate init` writes: npm refused the `npx` in them (`EBADDEVENGINES`), so a first check
  exited 3. A `setup` line an earlier `migate init` wrote needs `--force` added after `npx --yes`.

## v0.2.0 (2026-12-05)

- **`required_version` in `migate.toml`** (`">=0.2"`, `">=0.2, <0.4"`): any other migate exits 3 and says which version
  the project needs, so a CI runner on an older migate cannot pass a change by older rules. A requirement migate
  cannot read is exit 3 too. `migate init` writes `>=` the version that ran it.
- **Prisma migrations in renamed folders are read** (`prisma/migrations/01_init/`, not only the timestamped names
  `migrate dev` writes), in Prisma's own order, by name: a project that renamed them was not checkable (exit 3).
  A migration whose name sorts before one production ran is now MG004 even when its number is higher (`10_b` runs
  before `9_a` on a fresh database).
- **`migate init`** writes a first `migate.toml`: the migration tool, the base branch, and a `[sandbox]` with the
  engine, install and test commands it can find. It asks at a terminal and asks nothing in CI, for a coding agent
  (JSON output) or with `--yes`; every question has a flag. Exit 3 when it cannot tell the tool, or a `migate.toml`
  exists without `--force`.
- **MG007 is now an error for every migration tool** (it was a note, exit 0, where the tool checksums nothing): an
  applied migration whose edit seems to touch only comments or layout fails like MG001. migate's comment reader
  misread real edits as comments in two independent tests, so it now chooses only the wording. Revert such an edit.
- **MySQL engine (8.4):** `engine = "mysql"` under `[sandbox]` runs the check on a throwaway MySQL server in a
  container (`mysql:8.4`, or the `image` you name) through `docker`, with no MySQL installed: the schema diff and its
  rules, the base version's tests, lost rows and values, and privileges (MG211). `{url}` connects as root and
  `{mysql}` is the server's own client. An MG801 note says on every MySQL run what is not checked there: lock waits
  (MG411, MG414), rewrites (MG412), the binary log (MG413), prepared statements (MG814) and transaction ends (MG807,
  MG808). dbmate's command drops `?sslmode=disable` on MySQL, and Django's history query uses `CONCAT` there.
- **`migate rehearse`** (PostgreSQL, at release): the pending migrations on a copy of production your own commands
  make (`[rehearsal]`), timed; MG803 on production's rows, rows and values lost, the copy's history against the
  repository. An unmasked copy needs a recorded `unmasked_reason`. The copy is removed after the run, on an
  interrupt, or by the next run after a kill; a `destroy` that fails is exit 3, and the commands run in the project's
  root.
- **The lost-data checks count the rows the base version's tests write**, not only the seed's; the head tests still
  start from the seed alone. With no row in any table, an MG801 note says lost data was not checked (it used to pass
  silently).
- **PostgreSQL:** roles a migration creates no longer break the database's reset between test runs.
- **The live version is the deployed one.** `migate ledger record` also writes the commit it runs at to
  `<ledger>.deployed`; `migate check` runs that version's tests, not the base branch's tip. Without the record, a base
  branch holding migrations production has not run is a warning (MG801).
- **No false MG002 or MG003 on a branch opened before a release:** the ledger is compared where the branch started,
  and entries recorded on the base branch since still freeze their files.
- **New rule MG814 (PostgreSQL): statements a running app keeps prepared.** The statements the base version's tests
  run are prepared before the migrations and planned again after them: one that names something removed is an
  error, one whose result changed shape (`SELECT *` after an added column, GitLab #5171) a warning. Needs
  `pg_stat_statements`; without it an MG801 note says so.
- **`--strict`** (or `strict = true` in migate.toml): anything not checked exits 2: no `[sandbox]`, no ledger, the
  tests not run, no rows, another engine version than production's. The default exit codes are unchanged.
- **Not-checked results are said:** a project with no ledger gets an MG801 note; an interrupted or timed-out run
  still prints its JSON or SARIF failure document.
- **Moving the ledger in a change no longer unfreezes migrations:** the base ledger is read where the base's own
  `migate.toml` keeps it.
- **A real edit to an applied migration no longer passes as comment-only (MG007)** behind PostgreSQL `E''` strings,
  SQLite `[...]` or backtick identifiers, a non-breaking space, a JavaScript regex literal, a Ruby heredoc, or a
  change of Python indentation. Python's line structure now counts as code, so a comment-only edit to a Python
  migration recorded by an earlier migate reads as MG001 once.
- **MG212 possible uses:** for Wrangler D1, Supabase and dbmate, a dropped column the old code names in a file that
  names its table, but farther from it than three lines, is now a warning (a use that cannot be ruled out) instead
  of nothing.
- **MG107 reads more forms:** a table emptied after a BOM, as `[users]`, after a comment PostgreSQL nests and SQLite
  does not, after a view's `AS begin`, under `EXPLAIN ANALYZE`, inside a `DO` block, or as `users` beside a new
  `"Users"`, is now found.
- **SQLite:** a comment holding `)` or `,` in a table's stored definition no longer hides a CHECK added (MG301) or
  a collation change (MG206) after it.
- **SQLite `target_version`:** digit separators (`1_000`, SQLite 3.46) are an MG701 construct, and the MG806 note
  says the check covers a fixed list of constructs.
- **MySQL: a migration that revokes, grants or drops an account no longer ends in "could not check"** (MG813):
  accounts belong to the server, so the seeded copy migate restores for the tests kept the change and the migration
  failed when replayed. The project's accounts are now rebuilt with it.
- **A number column turned into text no longer also reports a collation change** (MG206): a type with no collation
  gaining one is part of the type change already reported.
- **MySQL: adding a `CHECK ... NOT ENFORCED` is no longer MG301** (it was an error, exit 2): MySQL checks no write
  against it. Enforcing it later (`ALTER CHECK ... ENFORCED`) is MG301, as adding an enforced check is.
- **A password a command prints no longer reaches `migate check`'s output:** a URL in the migrate, seed or test
  command's output (MG803, MG810, the reason a run could not check, the retry lines) is shown as `scheme://***@host`
  in text, JSON and SARIF, as `migate release` already did. Only URLs are recognised.
- **Stopping a run needs no `kill` command:** an interrupt or a time limit stopped the run's commands and servers
  through `kill`, which slim images lack, so a setup or test command could outlive the run. Signals now go through the
  kernel.
- **A run no longer removes another live run's folder or container:** the cleanup of runs killed outright judged a
  process dead whenever the `kill` command failed, so on a system without one (slim container images) every
  concurrent run of the same user lost its folder, and another user's live sandbox container could be removed. It now
  asks the kernel, and only "no such process" counts as dead.
- **MySQL 26 (`mysql:latest`) can be checked:** the overwritten-values check (MG106) hashed with `MD5()`, which
  MySQL 26 removed, so every run there was exit 3; it now uses `SHA2()`. The MySQL tests pass on 8.0, 8.4 and 26.10.
- **New rule MG108 (error): a migration whose result depends on the session's time zone.** The seeded rows are
  migrated again in a distant zone and in production's, and a column whose values move with the zone fails the check
  (a `timestamp` to `timestamptz` without `USING ... AT TIME ZONE`, a `current_date` default). Values that follow the
  clock are left out. Needs a `seed`; without one an MG801 note says so. Two more migrate runs per check.
- **The sandbox runs in production's time zone, UTC when unstated** (`time_zone` under `[sandbox]`), not the
  machine's: PostgreSQL and MySQL sessions default to it and every command gets it as `TZ`. A project's own tests that
  printed local times now see UTC unless `time_zone` says otherwise.
- **Exit code: MG806 on PostgreSQL and MySQL is now exit 3** (it was a warning, exit 0): with `target_version` set,
  migrations that ran on another major (or another MySQL release) than production's were not checked for what is
  newer, and neither engine has a syntax list (MG701) to fall back on, so `1_000` on a PostgreSQL 15 target passed.
  Install production's version (or set `MIGATE_PG_BIN`, or the MySQL `image`). Errors found still exit 2. SQLite is
  unchanged: its MG806 stays a note beside the MG701 list.
- **Severity changes:** a dropped primary or unique key (MG304) is a warning, as a dropped foreign key is; a column
  type changed to another kind of value (a number to text, MG206) is an error, while widening within a kind stays a
  warning; an index lost with a dropped column is a warning when no index left starts with its kept columns (MG402).
- **Values overwritten in place are caught (MG106):** a column that kept its type, rows and non-NULL count but not its
  values, as after `UPDATE users SET name = 'x'`, is an error.
- **Fixes:** dbmate files without an underscore after the version (`20260101000000-init.sql`) are read; MG012 no
  longer fires for a migration whose file was deleted; an applied Drizzle migration whose journal time moved later is
  caught with a ledger; MG206's note names indexes the migration rebuilt instead of saying they kept their storage.
- **Clean-up:** a command that exits while a process it started keeps its output open no longer holds the run until
  its time limit (that process is stopped after five seconds); a container a cancelled run left is removed by the
  next container run.
- **`migate rules [ID]`** prints every rule, or one, with what it risks and what it means.
- **Docs:** unbuilt features marked planned, the Rails pre-boot limit stated, the sandbox's cleared environment and
  `pass_env` documented, and out-of-order migrations described as a warning for five tools.

## v0.1.0 (2026-11-25)

The first release of migate, an offline release gate for database migrations: it blocks a change whose migrations
would break the version still serving traffic, or lose data, before it deploys.

**What it checks.**
- **Without a database**, from the repository and its history: a migration production already ran that was edited
  or removed (with a ledger), migrations out of order for the project's migration tool, a dependency graph with
  several heads, two migrations sharing a version (MG001-MG007). Migrations found in several separate sets (two
  databases, or a stray copy) stop the run until `migrations_dir` names the one the tool runs.
- **With a `[sandbox]`**: migate migrates a throwaway database to the base branch and to the change, then runs the
  base version's own tests against the migrated database (the primary check: what the running version does, not
  what a diff suggests), compares the two schemas (drops, renames, NOT NULL, narrowing, constraints, views,
  triggers, routines, enums), counts rows and values lost, flags a migration that empties a table outright, checks
  whether the base version's code still uses a dropped column, and reads syntax newer than production's engine. Every
  rule, 48 in all, is listed in `crates/core/src/rules.rs`.
- **At release**, `migate history` compares production's migration history with the repository and the ledger.
- An intended breaking change is accepted with a `migate: contract` comment that must give a reason; the evidence
  rules (a failing test, a failed migration) accept no marker.

**Engines and tools.** SQLite (including Cloudflare D1, locally) and PostgreSQL 15 to 18. Migration tools, as data
files: Payload, Prisma, Drizzle, Wrangler D1, Rails, Django, Supabase and dbmate. A binary for x86-64 Linux.

**How it was tested.** Beyond its test suite, every check was tried on real projects (`end-to-end-testing/`): a
Payload app on D1 over 36 cases, every bundled tool but dbmate run with its real CLI on at least one engine it
supports (Django and Rails on both; dbmate's apply logic was reproduced in a script), real PostgreSQL projects,
documenso run with its own API tests on four of its changes (both breaks it shipped caught, both safe changes passed),
and the history of eight open-source projects; findings on projects without runnable tests were labelled by
independent reviewers. Where tests decide, the latest runs had no missed break and one false alarm: a CHECK added to
an existing column that the old version's writes satisfy (a known limit, below).

**Known limits.**
- The sandbox needs the project's own migrate command, and the base version's tests to run offline against a database
  migate starts.
- A schema rule cannot know what the running app writes: a CHECK added to an existing column, or a dropped table that
  only mirrors another, is reported and needs a marker.
- A routine whose JSON result changes shape is not detected. A DELETE inside a PostgreSQL `DO` block is caught only
  by the row count (MG105), so only when the sandbox's table holds rows; the text check (MG107) does not read it.
- A change to row-level security or to privileges (a revoke) is named (MG801) but not judged: the tests connect as a
  superuser, unless they switch to another role.
- No Windows or macOS binary yet; MySQL and SQL Server are not supported.
