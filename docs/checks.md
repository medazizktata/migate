# What migate checks

`migate check` always checks the migration files against the ledger and the order rules, with no database. With a
`[sandbox]` section ([`guides/sandbox.md`](guides/sandbox.md)) it also migrates a throwaway database and reports what
the change breaks. Each finding has a rule id (`MG201`) and a severity: an error fails the check, a warning asks for a
look, a note informs. `migate rules` prints every rule with what it risks and what it means (`migate rules MG105`
for one).

A change cannot switch off its own check unseen. Compared with the settings where its branch started, removing the
`[sandbox]` section or its `test` is an error (MG801), and so is a `base` in the settings that is the change itself
(`HEAD`). [`guides/contract-markers.md`](guides/contract-markers.md#removing-a-check) says how to accept a removal
that is meant. Other settings are not compared: a removed `strict = true`, or a `base` naming another branch.

## The old version's tests

The old version's tests are the primary check, and the schema rules still decide on their own: passing tests do not
clear a schema error, since a suite that only reads a table cannot vouch for a trigger that rejects writes to it.

A failure counts when it happens twice: migate puts the migrated database back as it was and runs the tests once more.
If they pass then, MG810 is a warning that shows the first failure, since the same tests on the same database gave two
answers. If the database cannot be copied (on PostgreSQL, one another session still uses), there is no second run and
one failure is an error.

A constraint on a column the same change adds, empty in every existing row after the migration, is a note.

## Columns the running app still uses

A dropped or renamed column the version still serving traffic uses is an error no contract marker can accept
(MG212): stop using it in one release, drop it in the next. Each migrator's file says how its code names a column, and
what that cannot see. A name in a comment does not count, in the languages `tools.toml` lists (Python, Ruby,
JavaScript and TypeScript, Go, Java, Kotlin, C#, Rust, PHP, Prisma); in a string, it does. For Rails, MG212 is the main
check on a dropped column: the old app's tests boot after the migration and load the new column list, so a column
only a running process's cached list still names goes unseen (the pre-boot mode that would show it is not built).

| Migrator | The old code uses a column when | It cannot see |
|---|---|---|
| Rails | no model lists it in `ignored_columns` or `ignore_column` (Rails loads every column) | which model ignores it: any model ignoring a column of that name counts |
| Prisma | the table's model in `schema.prisma` has a field named like it or `@map`ped to it | raw SQL (`$queryRaw`) |
| Drizzle | a schema file naming the table has it as a string | raw SQL, a column named in another file than its table |
| Django | `models.py` has the field (a foreign key's without `_id`) or a `db_column` | `extra()`, raw SQL, models outside `models.py` |
| Payload | a collection or global has the field (camelCase) | nested groups and arrays (their columns carry a prefix) |
| Wrangler D1, Supabase, dbmate | the app's source has its name within three lines of its table's name (Supabase's generated types do not count); farther apart in the same file, it is a possible use, a warning | SQL built at run time; a field read off a row in a file that does not name the table (`user.name`: when the generated types list the column, its MG201 says to regenerate them and run the type checker); a name shared with another table can mislead it |

## Lost and overwritten data

Lost data needs rows to be seen: those `seed` writes and those the base version's tests leave. A suite that deletes its
own rows leaves none, so set `seed`; with no row anywhere, MG801 says lost data was not checked. A rebuilt table whose children
cascade on delete is an error even without rows (MG104) when the tool renames a copy into place, as Drizzle does
(drizzle-orm#4938); Django rebuilds that way too, but only with foreign keys off, so it is exempt. A tool that drops
the table and creates it again under its own name leaves no trace without rows: Rails 8.1 on SQLite does this, and its
`change_column_null` deleted a parent's cascading children in our test, so with Rails only a seed shows it (MG105).
A SQL migration that empties a table outright (a `DELETE` with no `WHERE`, also inside a `WITH`, or a `TRUNCATE`) is an
error from its text (MG107), rows or not, in a check with a `[sandbox]` section; a table the same migration creates is
exempt, and a marker accepts a deliberate emptying. So is an `UPDATE` with no `WHERE` that sets a column the base
version had to one literal in every row; a backfill of a column the change adds, or a value computed per row, passes.
A migration whose result depends on the session's time zone is an error (MG108): the seeded rows are migrated again
in a distant zone and in production's (`time_zone`, UTC when unstated), and a column whose values move with the zone
fails, while one that moves between production's two runs follows the clock and is left out
([the sandbox guide](guides/sandbox.md#productions-time-zone)).

## Statements a running app keeps prepared

A running app keeps its prepared statements across a deploy; a fresh test process does not. On PostgreSQL, where
`pg_stat_statements` is installed (its contrib package), migate records the statements the base version's tests run,
prepares each on a session that stays open across the migrations, and plans it again afterwards without running it
(MG814). A statement that names what the migrations removed is an error. One whose result changed shape, a `SELECT *`
on a table that gained a column ("cached plan must not change result type", GitLab #5171), is a warning: it fails an
app that keeps statements prepared, and a driver that prepares again recovers. Without the extension, an MG801 note
says the check did not run.

## Transactions

A SQL migration whose top-level `COMMIT` (or `END`, `ROLLBACK`) ends the transaction its tool runs it in is a warning
(MG807): a statement failing after it leaves the migration half applied. Each tool's data file says how it wraps a
migration (`[transaction]`: each file, the whole run, none, or the file's own) and how a file opts out (dbmate's
`transaction:false`). On PostgreSQL, a file that opens a transaction and never ends it, for a tool that runs it in
none of its own, is a warning too (MG808): the connection closing rolls the migration back after it was recorded.

## Values the running app never saw, keys and indexes

Changes the running app meets as values it never saw are warnings: a column no longer `NOT NULL` (MG219), an enum
value added (MG605), and on PostgreSQL a `json` column added to an existing table, which makes the app's
`SELECT DISTINCT *` and `UNION` over that table fail, since `json` has no equality operator (MG220). A dropped foreign
key is a warning (MG304), unless its column goes too or the same key is added back.
A foreign key added or changed is an error (MG303), or a note when it is on a new column that is empty in every row.
When only its `ON DELETE` action changed, it is a warning that says what the running version's deletes now do: take
the referencing rows along, or clear their reference. It stays an error when the new action can refuse a delete the
old one let through: to `RESTRICT` or `NO ACTION` from `CASCADE` or `SET NULL`, or where a `NOT NULL` column, a
`CHECK`, a trigger or another key on the way could refuse it.
A dropped index is a warning (MG402) when no index or key left on its table starts with its key: the running version's
queries that used it read the whole table, a cause of several public outages. One the base version's code names in a
query hint (SQLite's `INDEXED BY`, MySQL's `FORCE INDEX`) is an error (MG403): the engine refuses that query.
On PostgreSQL, a sequence the migrations set at or below the largest value its column holds (a `RESTART`, a `setval`)
is an error (MG604), when the sandbox's database holds rows there.

## Storage and replication

A table made `UNLOGGED` is an error (MG215): a crash empties it, and replicas never get its rows.
A table left in a publication of updates or deletes with no replica identity (`REPLICA IDENTITY NOTHING`, its
primary key dropped, or a table without one added) is an error too (MG213): PostgreSQL refuses every `UPDATE` and
`DELETE` on it; a partitioned table published by its root is judged by each partition's identity. A table that leaves
a publication, or whose replica identity is no longer `FULL`, is a warning (MG214): its subscribers receive less.
A published table that sends a new column, added or listed, is a warning (MG218): logical replication copies no
DDL, so a PostgreSQL subscriber whose table lacks the column stops applying changes until it is added there too.

## The schema diff, locks and rewrites (PostgreSQL)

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
`INCLUDE` columns, is only a note: it cannot break the running app. On MySQL, an MG801 note on every run names the checks
that engine does not do yet (locks, rewrites, the binary log, prepared statements, transaction ends; the sandbox guide's
MySQL section has the list).
