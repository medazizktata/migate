# Setting up the sandbox

The `[sandbox]` section of `migate.toml` turns on migate's primary check: a throwaway database migrated at the base
branch and at HEAD, and the base version's tests run against the migrated one. What each finding means is in
[`docs/checks.md`](../checks.md).

## The basic set-up

`migate check` always checks the migration files against the ledger and the order rules (no database needed). With a
`[sandbox]` section in `migate.toml` it also migrates a throwaway SQLite or PostgreSQL database at the base branch and
at HEAD, reports breaking schema changes, and runs the base version's tests against the migrated database:

```toml
migrator = "drizzle"
base = "origin/main"

[sandbox]
env = { DATABASE_URL = "file:{db}" }   # the variable your project reads; {db} is the throwaway database's path
pass_env = ["NODE_OPTIONS"]            # optional: your shell's variables to pass on; the rest are cleared, except
                                       # the system's (PATH, HOME, locale) and language managers' (tools.toml)
setup = "pnpm install --frozen-lockfile"   # run in each checkout first
seed = "pnpm run seed"                 # optional: rows, so a migration that loses rows or values is caught
test = "pnpm test"                     # the base version's tests: run on base's own database, at head (again if they
                                       # fail there), and on an emptied copy, so a run that never used the database
                                       # is "not checked"
readback = "pnpm run readback"         # optional: the base version reads every row the head version's tests wrote,
                                       # as after a rollback (MG812); load each row with the old code's models
timeout = "60m"                        # optional, the default: past it the run is stopped and nothing is checked
```

After each migrate run migate reads the tool's own history table and looks for every migration the checkout has. One
that is missing was not run, whatever the command's exit code said, so the run exits 3 and names it (MG804), or 2 when
it also found errors. The usual causes are a command that reads another folder, a filter, a tool that remembers what it
ran outside the database, or a `history_query` that does not return each migration's version or name. A Django app the
history never names is taken as not installed (a test's own app): migate says so (MG801) only when the change adds a
migration to it.

## Cloudflare D1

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
`npx --no --force payload migrate` at the repository root, finds nothing in a monorepo where Payload is installed in one app.
This set-up ran on such an app (Payload on D1, pnpm workspaces):

```toml
migrator = "payload"
out_of_order = "block"                 # when your own runner refuses a late migration
[sandbox]
shared = "apps/web/.wrangler"          # where the app keeps its local D1, inside the checkout
database = "{dir}/shared/state/v3/d1/miniflare-D1DatabaseObject/*.sqlite"
migrate = "pnpm db:migrate"            # the project's own script, run at the repository root
setup = "pnpm install --frozen-lockfile"
seed = "pnpm run seed"                 # rows to protect, beside those the tests leave behind
test = "pnpm --filter api test:int"
```

## PostgreSQL

For PostgreSQL, migate starts a throwaway server from the machine's own Postgres (found on PATH, in the usual install
folders, or at `MIGATE_PG_BIN`) and stops it when the run ends or is cancelled. Tested with PostgreSQL 15, 16, 17,
18 and 19, the majors the PostgreSQL project supports (an older one, past its end of life, is not tested):

```toml
[sandbox]
engine = "postgres"
env = { DATABASE_URL = "{url}" }   # postgresql://postgres:<password>@127.0.0.1:<free port>/migate
test = "pnpm test"
settings = { lock_timeout = "5s" } # optional: what production's role or connection sets, for every session
```

### Supabase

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

### Production's own image

To run production's own image instead, name it: `image = "postgres:17.6"` under `[sandbox]` starts the throwaway
database as a container through the `docker` command (podman, Colima and OrbStack provide one), pulling the image if
it is missing, and removes the container when the run ends, is cancelled, passes its time limit, or, for a run killed
outright, when the next run starts. The image's own configuration stays, so its preloaded extensions load; `settings`
apply to its database (`ALTER DATABASE ... SET`), and one only a server restart can change is refused. migate reads
the catalog as the image's superuser (its `POSTGRES_USER`); `{url}` connects as `postgres`, which Supabase's image
(`supabase/postgres`) makes a non-superuser, as production does. `psql` is still the machine's own. Tested with the
official `postgres` image; Supabase's image is not tested yet.

## MySQL

For MySQL, migate starts a throwaway server in a container, from `mysql:8.4` unless `image` names another, through
the `docker` command (podman, Colima and OrbStack provide one). It pulls the image if it is missing, and removes the
container when the run ends, is cancelled, passes its time limit, or, for a run killed outright, when the next run
starts. Every query, migate's own and `{mysql}`, runs through the container's own client, so the machine needs no
MySQL install. Tested with the official `mysql:8.0`, `mysql:8.4` and `mysql:latest` (26.10) images. A run on a
small project takes about ten seconds on an Apple-silicon Mac and 45 to 60 seconds on a Linux laptop, most of it the
server starting, and longer with several runs at once.

```toml
[sandbox]
engine = "mysql"
image = "mysql:8.4"                  # optional: production's version (this one when unset)
env = { DATABASE_URL = "{url}" }     # mysql://root:<password>@127.0.0.1:<free port>/migate
test = "pnpm test"
```

`{url}` connects as `root` to the `migate` database. `{mysql}` is the server's own client, run in its container and
connected to that database: pipe SQL into it, or add `--execute="..."`, for a seed or a migrate script of your own.
Findings name objects by database: `migate.users.email`.

What the MySQL engine reads and what it does not:

- **Read:** every database the migrations make, from `information_schema`: tables, columns (types in families, sizes,
  defaults with `ON UPDATE`, generated columns, `AUTO_INCREMENT`, collations), primary keys, unique keys, indexes (a
  prefix such as `email(10)` or a functional part is an expression), checks (a `NOT ENFORCED` one refuses no write,
  so it counts from when it is enforced), foreign keys, views, triggers and routines. An `ENUM` or `SET` column's
  values are an enum named after the column (`migate.users.status`), so a removed value is MG601 and an added one
  MG605, beside MG206 for the column's type.
- **Reported as not checked (MG801) when the migrations change them:** events, an invisible index, a table on another
  engine than InnoDB or with options (partitioning, a row format), its partitions, a database's character set, and
  `ON UPDATE` on a column without a default.
- **Not checked on MySQL, which an MG801 note says on every run:** lock waits and index builds that block writes
  (MG411, MG414), table rewrites (MG412; MG206 and MG208 stay warnings), the binary log the migrations write (MG413),
  statements a running app keeps prepared (MG814), and a migration that ends its tool's transaction (MG807, MG808):
  MySQL commits each DDL statement on its own, so a migration that fails partway stays partly applied whatever the
  tool does. Which online-DDL algorithm (`INSTANT`, `INPLACE`, `COPY`) a change takes is not hinted.
- **Privileges (MG211):** grants on databases, tables and columns; a table counts the grants on its database and on
  every database. Not compared: grants on routines, wildcard database names, and privileges an account holds through
  a role (the role's own are compared, under the role's name).
- **`target_version`** (`"8.0"`) is compared with the image's version: another version is MG806, naming the image to
  set, and the run exits 3 (could not check). There is no syntax check (MG701); run production's image instead.
- **Not supported:** `settings` (refused, exit 3), `migate rehearse`, MariaDB (its image has no `mysql` client, so
  the run stops at once, exit 3), and a MySQL server installed on the machine. MySQL has no publications, so the
  replication rules (MG213, MG214, MG218) never apply.

The bundled migration tools that run on MySQL keep their command, except dbmate, whose MySQL driver refuses the
`?sslmode=disable` its PostgreSQL command adds: on MySQL it runs `dbmate --url "{url}" up`. Django's history is read
with `CONCAT`, as MySQL reads `||` as OR. dbmate 2.28, Prisma 6, Drizzle Kit 0.31 and Django 5.2 (through PyMySQL)
were run end to end on `mysql:8.4` on Linux: each caught a dropped column the old version reads and passed an added
one. Rails has not been run on MySQL here yet.

## Production's time zone

Every sandbox session and command runs in one time zone: production's when `time_zone` under `[sandbox]` names it
(`time_zone = "Europe/Paris"`; on PostgreSQL a `timezone` setting counts too), UTC otherwise. It is never the
machine's, so a laptop and CI agree. PostgreSQL's server takes it as its default and MySQL's as its global zone (a
session's own `SET` still overrides both); every command gets it as `TZ`, which SQLite's `localtime` and the project's
own code read. A rehearsal leaves the zone of your copy's server alone.

The migrations then run twice more on the seeded rows, in a distant zone (Pacific/Chatham, or America/St_Johns when
production is in Chatham) and in production's again, and each column's values are compared (MG108). A value that
moves with the zone, such as a `timestamp` converted to `timestamptz` without `USING ... AT TIME ZONE 'UTC'` or a
default of `current_date`, is an error: production, staging and replicas in other regions would each get different
data. A value that moves between production's own two runs follows the clock (`now()`) and is left out, as is the
migration history. Only the seed's rows are migrated again, so without a `seed` an MG801 note says this was not
checked. It costs two more runs of the migrate command.

## Production's engine version

Production may run an older engine than the sandbox. Set `target_version` under `[sandbox]` (`"3.37.2"` for SQLite,
`"15"` for PostgreSQL). On SQLite, a SQL migration using a construct from a fixed list that version lacks is an error
(MG701); constructs off the list are not checked. PostgreSQL has no such list: it runs on that major when it is
installed and `MIGATE_PG_BIN` names no other. When it runs on another major, newer syntax and behaviour were not
checked: the MG806 warning says so and the run exits 3 (could not check), or 2 when it found errors. Install
production's major on the CI runner, or point `MIGATE_PG_BIN` at it. On SQLite, a migration in another language
(TypeScript, Python, Ruby) is checked through the schema it leaves: a table, view, index or trigger it creates or
changes. A statement that leaves no trace there, such as `ALTER TABLE ... DROP COLUMN`, is
reported as not checked (MG801), not passed.

Cloudflare D1 neither publishes its SQLite version nor lets a query read it: `sqlite_version()` is outside its function
allowlist. Probe a feature instead: `select 1_000` succeeds from SQLite 3.46.0 on. D1 refuses functions outside that
allowlist (`json_pretty()`, `if()`) whatever its version; local Wrangler enforces the same list, so a sandbox that
migrates through Wrangler fails on them (MG803) as production would.

## Files your repository does not hold

migate's checkouts are fresh, so the files your `.gitignore` keeps out (`.env`, `.dev.vars`) are not there, and a suite
that needs them fails before checking anything. Write them in `setup`, which runs first in each checkout, from the
project's committed example or the script your CI uses; never copy your own, which hold real secrets:

```toml
setup = "cp apps/web/.env.example apps/web/.env && pnpm install --frozen-lockfile"
```

## Test frameworks that build their own database

Test frameworks that build their own test database must be told to use the migrated one, or migate cannot judge the
run:

- **Django:** `test = "python manage.py test --keepdb"`, with `DATABASES["default"]["TEST"]["NAME"]` set to the
  migrated database (`migate` on Postgres, the `{db}` file on SQLite). Without `--keepdb` Django rebuilds the database
  from the old migrations and the run proves nothing.
- **Rails:** `DATABASE_URL` set to `{url}`, `PARALLEL_WORKERS=1` (workers rebuild their own databases) and
  `config.active_record.maintain_test_schema = false` in the test environment (otherwise Rails reloads the old
  `schema.rb` over the migrated database).
  Limit: the old app boots after the migration, so what a running Rails process holds (its loaded column list) is
  never exercised. On PostgreSQL, MG814 re-plans the statements the old tests ran, prepared before the migration, which
  shows GitLab #5171's error ("cached plan must not change result type") and a dropped column a prepared statement
  names; Rails' in-memory column list itself still needs the pre-boot mode, not built, and MG212 stays the main check
  on a dropped column.

The bundled migrate commands that use `npx` never download a package the project does not have (`--no`). `--force` is
there because npm refuses every `npx` call in a project whose `devEngines` names another package manager, such as pnpm;
it does not turn the download back on.
