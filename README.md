# migate

A free, offline release gate for database migrations that works with **any migrator, any database and any host**. Its
primary check runs the version of your app that is still live against the database after your new migrations, so a
migration that would break the running app is stopped before it ships. It also stops a migration from changing after
production ran it, from running out of order or being silently skipped, and from disagreeing with production's own
history. Offline means migate itself needs no network and sends nothing anywhere; the commands you give it run as
they would on your machine, so an install in `setup` still downloads what your lockfile names, and a framework's
telemetry still reports home (Payload's does on every `payload migrate`, unless its config sets `telemetry: false`).

Status: early. The first release, 0.1.0, was published on GitHub on 2026-11-25 (`CHANGELOG.md`). Works today on
SQLite projects (Cloudflare D1's local mode included) and on PostgreSQL projects, with a throwaway local server.
`docs/product.md` marks what is built and what is planned. (Earlier documents call it `migration-guard`, its working
name.) Licence: Apache-2.0 (`LICENSE`). Start here:

- `docs/product.md`: the product: the problem, who it is for, what it does, what it is not, and where it stands.
- `docs/research/README.md`: the summary: the gap, the validation, the architecture, the stack, what is not verified,
  and the decisions taken.
- `docs/research/validation.md`: is the problem real and weighty (41 classified incidents, kill criteria, the case
  against).
- `docs/research/blind-review.md`: a context-free review of the decisions, and the decisions taken after it.
- `docs/research/gap.md`, `architecture.md`, `stack.md`: the full reports; `docs/research/bench/`: the benchmark sources
  and validation data.
- `docs/research/first-pass.md`: the first round (landscape, 21 migrators' history tables), with corrections at the top.
- `docs/transcript.md`: the conversation this project came from, with the first round's research reports in full.

## Install

From a clone, on macOS or Linux, with Rust 1.89 or newer:

```sh
cargo install --locked --path crates/cli
```

This puts `migate` in `~/.cargo/bin`. Each GitHub release also carries a Linux binary.

## Use

```sh
cargo build --release            # the binary is target/release/migate (or under $CARGO_TARGET_DIR)
migate check --migrator drizzle --base origin/main
migate ledger record <migration-id>   # after production ran it
migate history --history-command "<cmd>"   # at release: production's history against the repo and the ledger
```

At release, before migrating, `migate history` compares what production's history table records with the repository
and the ledger: a migration production ran that the repository lacks (MG010), one no release recorded (MG011), and one
the ledger records that production lacks (MG012). The release job reads production with its own read-only
credentials; migate only runs the command and reads one migration per line, and hides the credentials in any URL it
prints. Any client that prints the migrator's history query one row per line works (`psql`, `sqlite3`, or
`wrangler d1 execute --remote` with its JSON reduced to names); for PostgreSQL and Payload:

```sh
migate history --history-command 'psql "$PROD_URL" -XAtc "SELECT name FROM payload_migrations WHERE batch <> -1"'
# Cloudflare D1, through Wrangler's own client (tested with --local; not yet run against a production database):
migate history --history-command 'npx wrangler d1 execute DB --remote --json \
  --command "SELECT name FROM payload_migrations WHERE batch <> -1" \
  | jq -r "if type == \"array\" then .[0].results[].name else error(.error.text) end"'
```

Wrangler reports a failure as a JSON object rather than rows, so the filter turns it into Wrangler's own message.
D1's `database_id` must be the real one: a committed placeholder reaches no database (Cloudflare error 7404).

`migate check` always checks the migration files against the ledger and the order rules (no database needed). With a
`[sandbox]` section in `migate.toml` it also migrates a throwaway SQLite or PostgreSQL database at the base branch and
at HEAD, reports breaking schema changes, and runs the base version's tests against the migrated database:

```toml
migrator = "drizzle"
base = "origin/main"

[sandbox]
env = { DATABASE_URL = "file:{db}" }   # the variable your project reads; {db} is the throwaway database's path
setup = "pnpm install --frozen-lockfile"   # run in each checkout first
seed = "pnpm run seed"                 # optional: rows, so a migration that loses rows or values is caught
test = "pnpm test"                     # the base version's tests: run on base's own database, at head, and on an
                                       # emptied copy, so a run that never used the database is "not checked"
readback = "pnpm run readback"         # optional: the base version reads every row the head version's tests wrote,
                                       # as after a rollback (MG812); load each row with the old code's models
timeout = "60m"                        # optional, the default: past it the run is stopped and nothing is checked
```

The old version's tests are the primary check, and the schema rules still decide on their own: passing tests do not
clear a schema error, since a suite that only reads a table cannot vouch for a trigger that rejects writes to it. A
constraint on a column the same change adds, empty in every existing row after the migration, is a note.

A dropped or renamed column the version still serving traffic uses is an error no contract marker can accept
(MG212): stop using it in one release, drop it in the next. Each migrator's file says how its code names a column, and
what that cannot see. A name in a comment does not count, in the languages `tools.toml` lists (Python, Ruby,
JavaScript and TypeScript, Go, Java, Kotlin, C#, Rust, PHP, Prisma); in a string, it does:

| Migrator | The old code uses a column when | It cannot see |
|---|---|---|
| Rails | no model lists it in `ignored_columns` or `ignore_column` (Rails loads every column) | which model ignores it: any model ignoring a column of that name counts |
| Prisma | the table's model in `schema.prisma` has a field named like it or `@map`ped to it | raw SQL (`$queryRaw`) |
| Drizzle | a schema file naming the table has it as a string | raw SQL, a column named in another file than its table |
| Django | `models.py` has the field (a foreign key's without `_id`) or a `db_column` | `extra()`, raw SQL, models outside `models.py` |
| Payload | a collection or global has the field (camelCase) | nested groups and arrays (their columns carry a prefix) |
| Wrangler D1, Supabase, dbmate | the app's source has its name in a file that also names its table (Supabase's generated types do not count) | SQL built at run time; a field read off a row in a file that does not name the table (`user.name`: when the generated types list the column, its MG201 says to regenerate them and run the type checker); a name shared with another table can mislead it |

Lost data needs rows to be seen, so set `seed` when the tests delete their own rows. A rebuilt table whose children
cascade on delete is an error even without rows (MG104) when the tool renames a copy into place, as Drizzle does
(drizzle-orm#4938); Django rebuilds that way too, but only with foreign keys off, so it is exempt. A tool that drops
the table and creates it again under its own name leaves no trace without rows: Rails 8.1 on SQLite does this, and its
`change_column_null` deleted a parent's cascading children in our test, so with Rails only a seed shows it (MG105).
A SQL migration that empties a table outright (a `DELETE` with no `WHERE`, also inside a `WITH`, or a `TRUNCATE`) is an
error from its text (MG107), rows or not, in a check with a `[sandbox]` section; a table the same migration creates is
exempt, and a marker accepts a deliberate emptying. So is an `UPDATE` with no `WHERE` that sets a column the base
version had to one literal in every row; a backfill of a column the change adds, or a value computed per row, passes.
A SQL migration whose top-level `COMMIT` (or `END`, `ROLLBACK`) ends the transaction its tool runs it in is a warning
(MG807): a statement failing after it leaves the migration half applied. Each tool's data file says how it wraps a
migration (`[transaction]`: each file, the whole run, none, or the file's own) and how a file opts out (dbmate's
`transaction:false`). On PostgreSQL, a file that opens a transaction and never ends it, for a tool that runs it in
none of its own, is a warning too (MG808): the connection closing rolls the migration back after it was recorded.
Changes the running app meets as values it never saw are warnings: a column no longer `NOT NULL` (MG219), an enum
value added (MG605), and on PostgreSQL a `json` column added to an existing table, which makes the app's
`SELECT DISTINCT *` and `UNION` over that table fail, since `json` has no equality operator (MG220). A dropped foreign
key is a warning (MG304), unless its column goes too or the same key is added back.
A dropped index is a warning (MG402) when no index or key left on its table starts with its key: the running version's
queries that used it read the whole table, a cause of several public outages. One the base version's code names in a
query hint (SQLite's `INDEXED BY`, MySQL's `FORCE INDEX`) is an error (MG403): the engine refuses that query.
On PostgreSQL, a sequence the migrations set at or below the largest value its column holds (a `RESTART`, a `setval`)
is an error (MG604), when the sandbox's database holds rows there.
A table made `UNLOGGED` is an error (MG215): a crash empties it, and replicas never get its rows.
A table left in a publication of updates or deletes with no replica identity (`REPLICA IDENTITY NOTHING`, its
primary key dropped, or a table without one added) is an error too (MG213): PostgreSQL refuses every `UPDATE` and
`DELETE` on it; a partitioned table published by its root is judged by each partition's identity. A table that leaves
a publication, or whose replica identity is no longer `FULL`, is a warning (MG214): its subscribers receive less.
A published table that sends a new column, added or listed, is a warning (MG218): logical replication copies no
DDL, so a PostgreSQL subscriber whose table lacks the column stops applying changes until it is added there too.

An intended breaking change (the contract step of expand/contract) is accepted by a comment in the new migration, naming
one rule and one object, with a reason:

```sql
-- migate: contract drop-column users.legacy -- the app stopped using it in v42
ALTER TABLE users DROP COLUMN legacy;
```

The finding stays in the report as a note. A marker with no reason, one that matches nothing, or one that matches
several objects (`users.legacy` when two schemas each drop one: write `public.users.legacy`) is an error (MG901), and
nothing accepts a failing old-version test.

Triggers a migration adds or changes, disabling one included, are always errors (MG503, MG504): nothing migate can see
proves the running app never writes what a new trigger refuses. Not the rows the database already holds, either: a
migration that fills a new column and then requires it passes every stored row and refuses every insert from the old
app. When stored rows would already be refused, the error says how many. Each trigger error prints the marker that
accepts it, ready to copy; the reason is the reviewer's answer to the one question that matters:

```sql
-- migate: contract add-trigger users.need_tenant -- the old app has sent a tenant on every insert since v41
```

The marker is read in any comment style, so a TypeScript migration (Payload, Drizzle) uses `//`.

A project that already keeps its own record of deployed migrations, as `{name: sha256 of the file}`, can have migate
read and extend that record instead of keeping a second ledger. That format holds no code-only hash, so any edit to a
recorded migration is MG001, a comment-only one included. A project that already marks its contract steps its own way
can have migate take that marker too: a migration holding `// CONTRACT: <why>` accepts its findings at known lines, as
one `migate: contract` marker per finding would. A failing old-version test, a failed run and the migration record are
never accepted.

```toml
ledger = "db/deployed.json"
ledger_format = "sha256"
[sandbox]
contract_marker = "CONTRACT"
```

For Cloudflare D1, migate runs `wrangler d1 migrations apply --local` into its own folder and finds the database
there; it only needs the database's name from your wrangler configuration:

```toml
migrator = "wrangler-d1"
[sandbox]
database_name = "app"
test = "pnpm test"
```

That is for Wrangler's own SQL migrations. An app whose ORM writes the migrations (Payload, Drizzle) and runs them on
D1 names its ORM's migrator instead, and usually its own migrate script: the bundled Payload command,
`npx --no payload migrate` at the repository root, finds nothing in a monorepo where Payload is installed in one app.
This set-up ran on such an app (Payload on D1, pnpm workspaces):

```toml
migrator = "payload"
out_of_order = "block"                 # when your own runner refuses a late migration
[sandbox]
shared = "apps/web/.wrangler"          # where the app keeps its local D1, inside the checkout
database = "{dir}/shared/state/v3/d1/miniflare-D1DatabaseObject/*.sqlite"
migrate = "pnpm db:migrate"            # the project's own script, run at the repository root
setup = "pnpm install --frozen-lockfile"
seed = "pnpm run seed"                 # a suite that deletes its own rows leaves nothing to show lost data
test = "pnpm --filter api test:int"
```

For PostgreSQL, migate starts a throwaway server from the machine's own Postgres (found on PATH, in the usual install
folders, or at `MIGATE_PG_BIN`) and stops it when the run ends or is cancelled. Tested with PostgreSQL 15, 16, 17,
18 and 19:

```toml
[sandbox]
engine = "postgres"
env = { DATABASE_URL = "{url}" }   # postgresql://postgres:<password>@127.0.0.1:<free port>/migate
test = "pnpm test"
settings = { lock_timeout = "5s" } # optional: what production's role or connection sets, for every session
```

For Supabase, migate runs `supabase migration up --include-all` against that server, with no Docker. First it loads
what a Supabase database has before any migration: the API roles (`anon`, `authenticated`, `service_role`), the auth
schema (`auth.users`, `auth.uid()`, `auth.jwt()`), storage (`storage.buckets`, `storage.objects`), `pgcrypto` and
`uuid-ossp` in the `extensions` schema with `postgres`'s search path, the `supabase_realtime` publication, the
default grants new tables get, and the realtime service's schema (`realtime.messages`, `realtime.send()`,
`realtime.topic()`). It is Supabase's own SQL at the versions Supabase CLI 2.121 pins, bundled
(`scripts/supabase-baseline.sh` and, with Docker, `scripts/supabase-realtime.sh` regenerate it), and is skipped when
the project's own `setup` already made an `auth` schema. Then, because `migration up` never runs `supabase/roles.sql`
and `db push --include-roles` does at deploy, migate runs head's once with the server's own `psql`. A project that
sets its own `migrate` runs these itself: `{psql}` is that client's path and `{files}` the folder holding the bundled
`baseline.sql` and `realtime.sql`. On PostgreSQL 18 and
later, migate also loads stand-ins for the extensions only Supabase's image has (`pg_net`, `supabase_vault`,
`pg_cron`), and installs vault as that image does: each extension's own SQL at the version Supabase pins, its C
functions made into no-ops (`scripts/supabase-extensions.sh` regenerates them), so migrations that create or call them
run; nothing is sent, encrypted or scheduled. Not included: extensions that are real data types (`vector`, `postgis`:
install them for the sandbox's PostgreSQL), `wrappers`, and the daily partitions of `realtime.messages` (a migration
that inserts into it directly fails here). The migrations run as the sandbox's superuser `postgres`, where Supabase's
`postgres` is not one, so a migration Supabase refuses for lack of a privilege can pass here.

To run production's own image instead, name it: `image = "postgres:17.6"` under `[sandbox]` starts the throwaway
database as a container through the `docker` command (podman, Colima and OrbStack provide one), pulling the image if
it is missing, and removes the container when the run ends, is cancelled, passes its time limit, or, for a run killed
outright, when the next run starts. The image's own configuration stays, so its preloaded extensions load; `settings`
apply to its database (`ALTER DATABASE ... SET`), and one only a server restart can change is refused. migate reads
the catalog as the image's superuser (its `POSTGRES_USER`); `{url}` connects as `postgres`, which Supabase's image
(`supabase/postgres`) makes a non-superuser, as production does. `psql` is still the machine's own. Tested with the
official `postgres` image; Supabase's image is not tested yet.

The schema diff covers tables, columns, keys, constraints, indexes, views, triggers, routines, enums and sequences.
Grants are compared too: a role that loses a privilege on an object still there is an error (MG211), since the base
version fails there if it connects as that role. migate also watches the locks the migrations take: a statement that
waits, with no `lock_timeout` or `statement_timeout` set, for a lock that holds up the app's writes on a table that
already existed (`ALTER TABLE`, a plain `CREATE INDEX`, a new table referencing it) is a warning (MG411). Queued behind
one long query, it would stall every query after it; set a timeout first and retry the deploy when it times out. A
timeout production sets on the role or the connection, outside the migrations, goes in `settings` under `[sandbox]`. A
plain `CREATE INDEX` on such a table is a warning of its own, timeout or not (MG414): it blocks writes until the index
is built, which a timeout does not shorten; `CREATE INDEX CONCURRENTLY` does not. A table the migrations rewrote for a reason no other rule names (`VACUUM FULL`, `CLUSTER`, a column added with a volatile
default such as `clock_timestamp()`) is a warning too (MG412): the sandbox sees its files replaced. Migrations that
write at least half as much write-ahead log as the data the tables held (a backfill of every row, a rewrite, a delete)
are a warning (MG413), once the tables hold 1 MB: replicas replay it all and fall behind. A table attached as a
partition is not a drop: attaching is a warning when no `CHECK` lets PostgreSQL skip the scan of its rows, and detaching
one is a warning, since queries on the parent no longer see its rows (MG216). A type change PostgreSQL makes in place
(`varchar` to `text`, a wider `numeric`) is a note, not MG206's warning: the sandbox sees the table and its indexes keep
their storage. `timestamp` to `timestamptz` is in place only in a UTC session, so it stays a warning unless the
migration sets its zone or `settings` gives production's (`timezone = "UTC"`). A new collation stays a warning too: the
running app's queries sort and compare the column differently. A column the database stops or starts filling is an error
(MG217): a generated expression or an identity dropped leaves the running app's inserts storing NULL, and a column made
generated refuses its writes. A column made `GENERATED ALWAYS AS IDENTITY` is a warning (MG208), since the running app's
inserts that give it a value fail; `BY DEFAULT`, and serial turned into an identity, are not. Where
[Squawk](https://squawkhq.com) is installed, migate runs it on the SQL migrations a change adds, with the project's
`.squawk.toml` and `target_version`, and reports what it finds as MG820 under Squawk's own rule names; its timeout rules
are left to MG411, and `require-concurrent-index-creation` to MG414. A project with no `.squawk.toml` also goes without `prefer-robust-stmts` and the rules on changes the
schema diff reports itself (`ban-drop-column`, `renaming-column`, `adding-required-field`). A change to anything else (a
policy, a domain, an exclusion constraint, a partition and the like) is named as not checked (MG801): only the base
version's tests judged it. Not even they judge row-level security: they connect as the sandbox's superuser, which no
policy restricts, unless they switch to another role. A new index that is not unique, on a materialized view or with
`INCLUDE` columns, is only a note: it cannot break the running app.

Production may run an older engine than the sandbox. Set `target_version` under `[sandbox]` (`"3.37.2"` for SQLite,
`"15"` for PostgreSQL): a SQL migration using syntax that version lacks is an error (MG701), PostgreSQL runs on that
major when it is installed, and the run says what it could not check on production's version (MG806). On SQLite, a
migration in another language (TypeScript, Python, Ruby) is checked through the schema it leaves: a table, view, index
or trigger it creates or changes. A statement that leaves no trace there, such as `ALTER TABLE ... DROP COLUMN`, is
reported as not checked (MG801), not passed.

Cloudflare D1 neither publishes its SQLite version nor lets a query read it: `sqlite_version()` is outside its function
allowlist. Probe a feature instead: `select 1_000` succeeds from SQLite 3.46.0 on. D1 refuses functions outside that
allowlist (`json_pretty()`, `if()`) whatever its version; local Wrangler enforces the same list, so a sandbox that
migrates through Wrangler fails on them (MG803) as production would.

migate's checkouts are fresh, so the files your `.gitignore` keeps out (`.env`, `.dev.vars`) are not there, and a suite
that needs them fails before checking anything. Write them in `setup`, which runs first in each checkout, from the
project's committed example or the script your CI uses; never copy your own, which hold real secrets:

```toml
setup = "cp apps/web/.env.example apps/web/.env && pnpm install --frozen-lockfile"
```

Test frameworks that build their own test database must be told to use the migrated one, or migate cannot judge the
run:

- **Django:** `test = "python manage.py test --keepdb"`, with `DATABASES["default"]["TEST"]["NAME"]` set to the
  migrated database (`migate` on Postgres, the `{db}` file on SQLite). Without `--keepdb` Django rebuilds the database
  from the old migrations and the run proves nothing.
- **Rails:** `DATABASE_URL` set to `{url}`, `PARALLEL_WORKERS=1` (workers rebuild their own databases) and
  `config.active_record.maintain_test_schema = false` in the test environment (otherwise Rails reloads the old
  `schema.rb` over the migrated database).

Migrate commands that use `npx` never download a package the project does not have.

Exit codes: 0 clean, 2 errors found, 3 could not check. `--format json` or `--format sarif` for machines.

## Direction (the owner's, 2026-11-19)
- The goal is any database and any host, reached through the architecture: the ledger and production-history layers
  work for every engine from the first release; breaking-change detection is a plug-in per engine (a throwaway database
  plus a schema reader), and reaching production is a plug-in per host.
- D1 is one host of the SQLite engine, the way RDS is one host of PostgreSQL. SQLite is the first engine to build and
  dogfood; PostgreSQL ships in the same first release and leads the public launch.
- Independent and pluggable into any system; no vendor is a dependency of the core. The general solution comes first;
  a feature dedicated to one vendor only once it works for most databases.
- Rust; Apache-2.0; pure open source, no revenue.

## Development
- Rust is pinned in `rust-toolchain.toml` (1.93.1). `scripts/check.sh` and the pre-commit hook run on that toolchain
  whatever the PATH says (`scripts/pinned-toolchain.sh`): they put rustup's tools first and refuse a cargo, clippy or
  rustfmt of another build, since a newer clippy passes what CI's fails. `just doctor` shows what your shell resolves.
- `just` lists the usual commands: `just check`, `just test`, `just lint`, `just fmt`. Run `just hooks` once per clone
  to enable the hooks in `.githooks`: pre-commit (spelling for docs; format and clippy for the packages a change
  touches; CI runs the tests and the full suite on the push) and commit-msg (the message rule in `CLAUDE.md`). Skip it
  if your global `core.hooksPath` already calls a repository's `.githooks`.
- The code follows `docs/architecture-decisions/0001-hexagonal-core.md`: a pure core, ports added only when needed.
- `bash scripts/check.sh` runs the checks of CI's main job, on the same pinned toolchain: rustfmt, clippy (lints and
  type checks, `-D warnings`), rustdoc, tests, the core dependency rule, cargo-deny (advisories, licences, sources),
  shellcheck, actionlint and typos. It leaves out CI's other two jobs: the minimum Rust version and the PostgreSQL
  versions. A missing tool fails the run; `MIGATE_ALLOW_MISSING=1` runs what is installed.
- CI (`.github/workflows/ci.yml`) runs that script, checks the minimum Rust version (1.89) and runs the PostgreSQL
  tests on 15 to 19 (a pull request: 15, 19 and the image's; `scripts/ci-pg-versions.sh`); its actions are pinned to commit SHAs. It runs on GitHub's runners, and a run that fails there runs
  again on a self-hosted runner (`docs/ci-runner.md`).
- Every rule migate enforces gets a case it must fail and one it must pass, and is shown failing by deliberate sabotage
  before it is trusted.

**Known local issue (development Mac):** `/opt/homebrew/bin` comes before rustup's `~/.cargo/bin` on the PATH, so a
plain `cargo clippy` in a shell runs Homebrew's newer clippy. The checks and the hook are not affected (they pin the
toolchain themselves); commands typed by hand are. The fix, still open, is to put `~/.cargo/bin` first on the PATH
or to keep a single Rust install.

## Next
- The next release (`docs/releasing.md`): the work on `main` since 0.1.0, once it is tried on real projects
  (`docs/end-to-end-testing/`).
