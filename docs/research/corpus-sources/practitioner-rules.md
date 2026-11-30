# Practitioner rule sets and guides: hazards, coverage, candidate situations

Research for migate's corpus (`corpus/situations.json`, 149 situations). Scope: practitioner guides and tools beyond the seven whose test suites were harvested, plus the rule documentation (not tests) of those seven. Written 2026-11-30.

## How to read this

- **Claim labels.** `V`: I read the primary source. `R`: relayed (the source says so; I did not check it). `U`: unknown. `V(P)`: I ran it myself on PostgreSQL 18.6 (Homebrew, throwaway cluster on a socket) or SQLite 3.51.0. `V(code)`: read in migate's source. `src` labels the source's claim, `mech` the mechanism.
- **Coverage** was judged from the rule descriptions in `crates/core/src/rules.rs` (all read) and, where noted, from the PostgreSQL engine's catalogue queries (`crates/engine/postgres/src/lib.rs`). **No candidate was run through migate.** Every 'covered' and every `expect` list is a reading of the catalogue, not an observed finding: the corpus runner is the check.
- Classes: **covered** (a rule's text names the case), **weak** (a rule fires for another reason, at a lower level, or only with seed rows, base tests, readback or target_version), **not covered**, **out of engine** (MySQL), **out of model** (not a database schema property).
- Totals: **92 schema hazards** (45 covered, 29 weak, 13 not covered, 3 out of engine, 2 out of model) and **7 ledger/process hazards** (below the matrix). **26 candidate situations**, each applied on the real engine (section 4).

## 1. Sources

| ID | URL | What it covers | Engine | Licence or terms |
|---|---|---|---|---|
| S1 | https://docs.gitlab.com/development/database/avoiding_downtime_in_migrations/ | Drop/rename/retype columns over releases, defaults with Rails partial inserts, drop tables (FK locks), int-to-bigint swap (triggers, CHECK constraints), data migrations, JSON-schema properties | PG | CC BY-SA 4.0 (V: repo LICENSE, `doc/`) |
| S2 | https://docs.gitlab.com/development/migration_style_guide/ | Transactions, lock retries, FK removal lock order, default changes, timestamp age (required stops, 21 days), drop sequence, swap PK, high-traffic triggers | PG | CC BY-SA 4.0 (V) |
| S3 | https://docs.gitlab.com/development/database_review/ | Review checklist: rollback, 15 s transaction budget, post-deploy index/FK removal, ignore before drop | PG | CC BY-SA 4.0 (V) |
| S4 | https://docs.gitlab.com/development/database/ (not_null_constraints, strings_and_the_text_data_type, foreign_keys, adding_database_indexes, check_constraints) | NOT NULL as CHECK, text limits, FK NOT VALID/validate, reverse_lock_order, bigint FKs, unique on nullable columns | PG | CC BY-SA 4.0 (V) |
| S5 | https://github.com/doctolib/safe-pg-migrations | Lock/statement timeouts, no DDL transaction, volatile defaults, concurrent indexes, FK/CHECK two-step, NOT NULL via CHECK, drop table drops FKs first | PG (Rails) | MIT (V: GitHub API) |
| S6 | https://github.com/fatkodima/online_migrations | strong_migrations-style checks plus replace index, short int PK, hash index, multiple FKs, drop table with FKs, mismatched reference types, STI column, partial writes | PG (Rails) | MIT (V) |
| S7 | https://github.com/braintree/pg_ha_migrations | Braintree's rule set: safe/unsafe method split, no rollback (roll forward), no DDL transactions, enum rename, default evaluated at migration time, dependent-object checks | PG (Rails) | MIT (V) |
| S8 | https://medium.com/paypal-tech/postgresql-at-scale-database-schema-changes-without-downtime-20d3749ed680 | Braintree 'PostgreSQL at Scale' | PG | NOT READ: 403 bot wall ('Just a moment...'); skipped. S7 cites it and stands in for it |
| S9 | https://github.com/tbicr/django-pg-zero-downtime-migrations | Safe/unsafe table of 32 operations, view-shim renames, db_default vs code default, stored generated columns, NOT NULL via CHECK, timeouts | PG (Django) | MIT (V) |
| S10 | https://github.com/yandex/zero-downtime-migrations | Default backfill in batches; CONCURRENTLY index then check for INVALID | PG (Django) | BSD-3-Clause (V: LICENSE file; the API says NOASSERTION) |
| S11 | https://github.com/LendingHome/zero_downtime_migrations | Rails checks: no mixing data/index/schema migrations, concurrent indexes (repository archived) | PG (Rails) | MIT (V) |
| S12 | https://github.com/fabianlindfors/reshape | Views per schema version, up/down column transforms, remove column with a down value | PG | MIT (V) |
| S13 | https://github.com/xataio/pgroll/tree/main/docs | Expand/contract with versioned schemas via search_path, up/down triggers, raw SQL is unchecked | PG | Apache-2.0 (V) |
| S14 | https://github.com/shayonj/pg-osc | Shadow table + audit triggers; needs a PK; FKs re-added NOT VALID after swap | PG | MIT (V) |
| S15 | https://github.com/github/gh-ost/blob/master/doc/requirements-and-limitations.md | No FKs or triggers; shared PK/unique key without NULLs | MySQL | MIT (V) |
| S16 | https://docs.percona.com/percona-toolkit/pt-online-schema-change.html | --alter-foreign-keys-method: rebuild_constraints, drop_swap, none (FKs point at a missing table) | MySQL | tool GPL-2.0 (V: API); documentation terms U |
| S17 | https://planetscale.com/docs/vitess/schema-changes/deploy-requests | Revert window and when a revert fails (widened types, relaxed unique, NOT NULL to NULL), orphaned rows, instant DDL not revertible, FK validation skipped | MySQL/Vitess | U (no licence found on the page) |
| S18 | https://planetscale.com/docs/vitess/schema-changes/onlineddl-change-unique-keys ; https://planetscale.com/docs/vitess/schema-changes/column-has-no-default | Shared unique key required; AUTO_INCREMENT PK on keyless table diverges replicas; NOT NULL without default fails the copy | MySQL/Vitess | U |
| S19 | https://docs.liquibase.com/concepts/changelogs/attributes/runonchange.html ; https://docs.liquibase.com/concepts/bestpractices.html | runOnChange re-runs edited changesets; checksum errors otherwise; id+author uniqueness across branches. The best-practices URL served the FAQ page, not a best-practices list | any | U for the docs; the FAQ says Liquibase Community is under the FSL (V) |
| S20 | https://documentation.red-gate.com/fd/repeatable-migrations-273973335.html | R__ migrations re-applied whenever their checksum changes, always after versioned ones | any | Proprietary, copyright Red Gate (V: page footer) |
| S21 | https://www.sqlite.org/lang_altertable.html | ALTER TABLE edits schema text: renames vs views/triggers/FKs, NATURAL JOIN and SELECT * pitfalls, ADD COLUMN limits, DROP COLUMN limits, ALTER COLUMN NOT NULL (3.53.0), the 12-step rebuild and its wrong order | SQLite | Public domain (V: sqlite.org/copyright.html) |
| S22 | https://gocardless.com/blog/zero-downtime-postgres-migrations-the-hard-parts/ | FK on an unused table blocked the busy referenced table: 15 s of API downtime | PG | U |
| S23 | https://gocardless.com/blog/fear-free-postgresql-migrations-for-rails | Nandi: one ACCESS EXCLUSIVE table per transaction, FK in three migrations, timeouts | PG | U |
| S24 | https://shopify.engineering/add-not-null-colums-to-database | LHM shadow tables: NOT NULL without default breaks triggers in strict mode; a unique index loses duplicate rows | MySQL | U |
| S25 | https://samsaffron.com/archive/2018/03/22/managing-db-schema-changes-without-downtime | Discourse: defer drops, rename via new column + read-only trigger, enforcement in the PG driver | PG | U |
| S26 | https://technology.blog.gov.uk/2016/02/01/performing-complex-schema-changes-in-production/ | pt-osc, faking a migration in schema_migrations, Rails inserts every column so a NOT NULL column needs a default before removal | MySQL | Open Government Licence v3.0 (V: page footer) |
| S27 | https://m.signalvnoise.com/update-on-basecamp-3-being-stuck-in-read-only-as-of-nov-8-922am-cst/ | Basecamp read-only for ~5 h: integer key ran out | U (the post does not name the engine) | U |
| S28 | https://stripe.com/blog/online-migrations | Four-step dual-write migration between stores | app-level | U |
| S29 | https://github.com/mickelsamuel/migrationpilot/tree/main/docs/rules | 112 rule pages (MP001-MP112), read by title and summary; MP048, MP054, MP059, MP081, MP082, MP087, MP097 read in full | PG | MIT (V) |
| S30 | https://robert-sjoblom.github.io/pg-migration-lint/rules | PGM001-PGM901; PGM010-012, 020, 024, 027, 403 read in full. Young project (created 2026-02) | PG | Apache-2.0 (V: API) |
| S31 | https://github.com/sbdchd/squawk/tree/master/docs/docs | Rule docs (not tests): 13 opt-in rules read in full; all 13 already exist at the harvested commit 8051fb7, so their tests were in the harvested suite even though the corpus has no situation for most | PG | Apache-2.0 OR MIT (V) |
| S32 | https://github.com/ankane/strong_migrations | README checks, MySQL checks, invalid indexes, backfills, best practices | PG MySQL | MIT (V) |
| S33 | https://atlasgo.io/lint/analyzers | Analyzer and check list (BC, DS, MF, CD, PG1xx, PG3xx, MY, LT, TX); key overflow, nestedtx | PG MySQL SQLite | U for the docs site (Atlas repository Apache-2.0) |
| S34 | https://github.com/3YOURMIND/django-migration-linter/blob/main/docs/incompatibilities.md | Backward-incompatible operations and why (Django default vs DB default) | PG MySQL SQLite | Apache-2.0 (from the corpus notices, R) |
| S35 | https://kaaveland.github.io/eugene/ | Lint vs trace modes; little rule detail on the landing page | PG | MIT (from the corpus notices, R) |

Also searched, not used: Vitess's own docs (PlanetScale's pages cover the same deploy behaviour), Stripe and Shopify posts beyond the two above (searches found none on schema rules). The downloaded pages were not kept.

### Where sources disagree, and what the engine said

- **FK lock mode.** GoCardless (S22, 2016) says adding a FK takes ACCESS EXCLUSIVE on both tables, even NOT VALID. On PostgreSQL 18.6 it took SHARE ROW EXCLUSIVE on both (V(P)), as GitLab (S2) says. Reads of the parent now pass; writes still queue. Dropping a FK took ACCESS EXCLUSIVE on both (V(P)), as GitLab and S9 say.
- **DROP INDEX ... CASCADE on a constraint's index.** MigrationPilot MP097 (S29) says CASCADE drops the constraint and its foreign keys. pg-migration-lint PGM027 (S30) says PostgreSQL refuses with or without CASCADE. PostgreSQL 18.6 refused both forms (V(P)): S30 is right there, S29 is wrong at least on 18.
- **Unique column added inline.** S9 rates `ADD COLUMN ... UNIQUE` unsafe (index build time); the corpus situation `add-unique-new-column` (add column, then a unique index) is `safe`. Both can hold: the build scans the table even when every value is NULL. Worth a note on that situation (R: not timed).
- **Drop NOT NULL.** GitLab (S1) runs it as a regular, pre-deploy migration (safe); Squawk, MigrationPilot and pg-migration-lint flag it. migate's MG219 warning sides with the linters; GitLab's own version enforced through a CHECK reaches migate only as a note (row 'Drop a NOT NULL that is enforced as CHECK').
- **GitLab's overlapping FKs.** S4 says PostgreSQL 'honors the most recently added constraint' when two FKs overlap. Not checked (R).

## 2. Rule matrix (schema hazards)

| # | Hazard | Sources | Engine | Mechanism | Safe alternative they prescribe | migate rule | Coverage | Labels |
|---|---|---|---|---|---|---|---|---|
| H1 | Drop a column the running app still selects or inserts (ORMs list every column; Rails caches the schema at boot) | S1 S25 S26 S34 S17 S7 S6 S32 | PG MySQL | Old processes name the column in SELECT/INSERT and fail | Ignore the column in code (release M), drop it (M+1), remove the ignore (M+2) | MG201, MG212 | covered | src V |
| H2 | Drop a column that carries an index, UNIQUE, PK or FK: the dependents go with it, the index drop is not concurrent | S1 S7 S9 S30 | PG | DROP COLUMN cascades to its index/constraints under ACCESS EXCLUSIVE; guarantees vanish silently | Drop the index concurrently and the constraints first, then the column | MG201 (the column); lost guarantees not named | weak | src V; mech R |
| H3 | Drop or rename a column a view references | S1 S29(MP052) | PG | View depends on the column; DROP needs CASCADE and takes the view | Recreate the view without the column first | MG201, MG501/MG502 | covered | src V |
| H4 | Rename a column in place | S1 S6 S9 S17 S29 S30 S31 S32 S33 S34 | PG MySQL SQLite | Old code uses the old name | Add column, dual-write/backfill, switch reads, drop later; or a view shim | MG201, MG212 | covered | src V |
| H5 | Rename a column behind an updatable view that exposes both names (a safe pattern) | S9 | PG | Old and new code both write through the view; writing both names in one statement fails | This is the alternative | probably MG101/MG201 (stricter than the source) | weak | src V; mech V(P) |
| H6 | Add a NOT NULL column without a database default | S1 S9 S17 S18 S29 S30 S32 S33 S34 | PG MySQL SQLite | Old app's inserts omit it and fail; on rows the ALTER fails (the Vitess copy fails even where MySQL alone would not) | Nullable first, backfill, then NOT NULL; or a DB default (Django db_default) | MG203 | covered | src V |
| H7 | ORM default instead of a DB default: column added with DEFAULT then the default dropped in the same migration | S2 S9 S34 | PG | Django/Rails fill rows then drop the default; old code inserts without the column | Keep the DB default until after the deploy (post-deploy migration) | MG203 | covered | src V |
| H8 | Add a column with a volatile default (rewrite) | S5 S29(MP003) S32 S33(PG302) | PG | Every row computed under ACCESS EXCLUSIVE | Add nullable, SET DEFAULT, backfill in batches | MG412, MG411 | covered | src V |
| H9 | Add a column with an expression default (MySQL rewrite) | S32 | MySQL | Table rewritten, writes blocked | Add, then change default, then backfill | - | out of engine | src V |
| H10 | Add a stored generated column (rewrite); virtual is metadata only (PG 18) | S9 S29(MP062) S32 S33(PG309) | PG | Values computed for every row under ACCESS EXCLUSIVE | Virtual column, or new table and copy | MG208 | covered | src V |
| H11 | Add a serial/identity column (rewrite) | S29(MP015) S32 S33(PG310) | PG | Rewrite to fill values | New table, or add nullable bigint and backfill | MG208 | covered | src V |
| H12 | Add a json (not jsonb) column | S6 S32 | PG | json has no equality: DISTINCT/UNION on the row fail | jsonb | MG220 | covered | src V |
| H13 | Add an ORM inheritance discriminator (Rails STI `type`) with a default | S6 | PG MySQL | Old instances instantiate a subclass they do not have | Ignore the column, deploy, then use it | MG210 (note); MG810 only via base tests | weak | src V |
| H14 | Change a column's type with a rewrite | S1 S9 S22 S29(MP007) S30 S32 S33(PG301) | PG MySQL | Rewrite under ACCESS EXCLUSIVE; old app may write values that no longer fit | New column + trigger sync + backfill + swap (GitLab change_column_type_concurrently) | MG205, MG206 | covered | src V |
| H15 | Type changes PostgreSQL does without rewrite (varchar widen, varchar to text, numeric precision up) | S9 | PG | Metadata only | - | safe cases in the corpus | covered | src V |
| H16 | Widen a type, then roll back: the narrower column cannot hold rows written since | S17 S7 | MySQL PG | Revert or down migration fails or truncates once wider data exists | Roll forward only (pg_ha_migrations) | MG812 only with a readback command | weak | src V |
| H17 | Change a column's values in place (unit, format, JSON shape) while the old app reads them | S1 S12 S13 S28 | PG | Old code misreads every row; nothing is lost, so row and value counts stay | New column in the new format, copy, switch the app, drop the old (expand/contract; Reshape/pgroll up/down) | MG107 only for one literal, MG106 only for blanking, MG413 only from 1 MB | not covered | src V; mech V(P) |
| H18 | Backfill in the same transaction as the ALTER | S32 S2 S5 | PG | The ALTER's lock is held for the whole backfill | Separate, batched, non-transactional backfill | MG411 (statements after the lock), MG413 | covered | src V |
| H19 | Unbatched whole-table UPDATE/DELETE | S29(MP011, MP067) S9 S2 | PG | One long transaction, WAL burst, row locks | Batches with throttling | MG413 (from 1 MB), MG107 (literal or every row) | weak | src V |
| H20 | SET NOT NULL with a full scan | S1 S4 S5 S9 S29 S30 S31 S33 | PG | Scan under ACCESS EXCLUSIVE | CHECK (col IS NOT NULL) NOT VALID, VALIDATE, SET NOT NULL, drop the CHECK | MG204 | covered | src V |
| H21 | PG 18 NOT NULL ... NOT VALID still rejects new NULLs at once | S29(MP081) | PG 18 | attnotnull is true immediately; only the scan is skipped | Same as SET NOT NULL: the old app must stop writing NULL first | MG204 (if the diff reads attnotnull) | weak | src V; mech V(P) |
| H22 | Drop NOT NULL (old app never met a NULL; rollback) | S29(MP029) S30(PGM507) S31 S1 | PG | Head writes NULL, old code reads it | GitLab: a regular (pre-deploy) migration plus a data-fix migration | MG219 | covered | src V (GitLab treats it as safe) |
| H23 | Drop a NOT NULL that is enforced as CHECK (col IS NOT NULL) | S4(not_null_constraints) S31 | PG | Same as DROP NOT NULL, seen as a dropped CHECK | As above | MG304 (note) instead of MG219 | weak | src V |
| H24 | Change or drop a default while Rails partial inserts and the schema cache rely on it | S1 S2 S6 | PG | Old processes omit the column and get the new (or no) default | Make the app write the column explicitly (SafelyChangeColumnDefault), then change it | MG209, MG207 | covered | src V |
| H25 | Default given as the string 'now()' is frozen at migration time | S7 | PG | The literal is cast once; every insert gets the migration's timestamp | Use the function now(), not a quoted string | MG209 (generic) | weak | src V; mech V(P) |
| H26 | Integer primary/foreign keys run out (2^31) | S27 S6 S2 S29(MP038, MP068) S30(PGM107) S33(key overflow) | MySQL PG | Inserts fail at the limit; widening later rewrites the table | bigint (or bigint identity) from the start | - | not covered | src V |
| H27 | Foreign key column of a different type than the referenced key | S6 S4(foreign_keys) | PG | IDs representable by one type but not the other | Same type (bigint) | MG303 flags the FK generically | weak | src V |
| H28 | Add or change a text limit: varchar(n) ALTER vs text + CHECK NOT VALID | S4(strings) | PG | A varchar(n) change holds the lock while validating | text + CHECK NOT VALID, VALIDATE later; raise a limit by adding the new CHECK, then dropping the old | MG205, MG301, MG304 | covered | src V |
| H29 | Drop a table the running app uses | S1 S29 S30 S31 S32 S33 | all | Queries fail; rows gone | Remove code (M), drop FKs then the table (M+1) | MG101 | covered | src V |
| H30 | Drop a table that holds FKs to busy tables: ACCESS EXCLUSIVE on every referenced table | S1 S5 S6 S9 | PG | The parents lock too; the DROP can time out or block them | Drop each FK in its own migration (with lock retries), then the table | MG101 (the drop); the parent lock is not named | weak | src V |
| H31 | Rename a table | S1 S6 S9 S17 S29 S30 S31 S33 S34 | all | Old code uses the old name | Updatable view under the old name, switched in one transaction | MG101 (note with a view shim) | covered | src V |
| H32 | CREATE TABLE ... force: true (drop and create) | S7 S32 | PG | Existing rows dropped | Never use force | MG101, MG105 | covered | src V |
| H33 | CREATE TABLE IF NOT EXISTS over an existing table silently does nothing | S30(PGM403) | PG | A notice only; the head version expects columns that were never added | ALTER TABLE ADD COLUMN | - | not covered | src V; mech V(P) |
| H34 | Shadow-table swap leaves child FKs on the old table | S14 S15 S16 S21 | PG MySQL SQLite | PG FKs follow the OID through renames; MySQL and SQLite renames rewrite them to the old table | Drop and re-add child FKs (NOT VALID, then VALIDATE) after the swap | MG303 if the FK comparison resolves the table | weak | src V; mech V(P) on PG 18.6 |
| H35 | SQLite rebuild that renames the original away first | S21 | SQLite | 3.26+ rewrites child REFERENCES to the renamed table; the drop then fails (FKs on) or children dangle (FKs off) | Create new_X, copy, drop X, rename new_X to X | MG803 (FKs on); the FKs-off path is not covered | weak | src V; mech V(P) on 3.51.0 |
| H36 | Rebuild or copy into a table with a new UNIQUE, ignoring conflicts | S24 (MySQL/LHM) | MySQL SQLite | INSERT IGNORE / INSERT OR IGNORE drops duplicate rows silently | Check for duplicates before adding the UNIQUE | MG105, MG302 | covered | src V; mech V(P) on SQLite 3.51.0 |
| H37 | SET TABLESPACE, SET ACCESS METHOD, SET LOGGED/UNLOGGED rewrite the table | S9 S29(MP047, MP095) S33(PG307, PG311) | PG | Full rewrite under ACCESS EXCLUSIVE | New table and copy, or pg_repack | MG412, MG215 | covered | src V |
| H38 | Table without a primary key or NOT NULL unique key | S15 S18 S14 S29(MP045) S30(PGM502) | MySQL PG | Online schema change tools cannot correlate rows; MySQL replicas number rows differently | PK at creation; never add an AUTO_INCREMENT PK by direct ALTER (Vitess) | MG213 only inside a publication | weak | src V |
| H39 | CREATE TABLE ... PARTITION OF, or DROP TABLE of a partition, locks the parent | S30(PGM024) | PG | ACCESS EXCLUSIVE on the parent, so every partition queues | Create standalone, CHECK NOT VALID + VALIDATE, ATTACH; DETACH CONCURRENTLY then DROP | MG411 if the parent lock is counted | weak | src V; mech V(P) |
| H40 | ATTACH PARTITION scan (and a DEFAULT partition scan) | S29(MP072, MP094) S30(PGM005) | PG | Bound checked over every row under lock | A CHECK matching the bound first | MG216 | covered | src V |
| H41 | DETACH PARTITION / NO INHERIT changes which rows the parent shows; a non-concurrent detach locks | S31(ban-detach-inheritance) S29(MP046) S30(PGM004) | PG | Rows disappear from parent queries | Update clients first; DETACH CONCURRENTLY | MG216 | covered | src V |
| H42 | Add a FK without NOT VALID | S4 S5 S7 S9 S29 S30 S31 S32 S33 | PG | Validation scan while writes are blocked | NOT VALID, then VALIDATE in another transaction | MG303 | covered | src V |
| H43 | FK from an unused table locks the busy referenced table (lock-queue outage) | S22 S2 S23 | PG | The referenced table's lock waits behind a long query and everything queues behind it. PG 18.6: SHARE ROW EXCLUSIVE on both tables (GoCardless saw ACCESS EXCLUSIVE on an older PG) | lock_timeout + retry; one FK per transaction | MG303; MG411 only if it names the referenced table | weak | src V; mech V(P) |
| H44 | Drop a FK: ACCESS EXCLUSIVE on both tables; child-then-parent order deadlocks | S2 S4 S9 S17 | PG | Locks both; the app locks parent then child | with_lock_retries; lock parent then child explicitly | MG304 (warning); the lock via MG411 | covered | src V; mech V(P) |
| H45 | Several FKs in one migration or transaction | S2 S6 S23 S29(MP069) | PG | Locks on several busy tables held together | One FK per migration | MG411 per table | weak | src V |
| H46 | Replace a FK (CASCADE to SET NULL or back) | S4(foreign_keys) S2 | PG | Behaviour of deletes changes | Add the new FK before dropping the old | MG303 | covered | src V (GitLab's 'most recently added FK wins': R) |
| H47 | FK or CHECK made NOT ENFORCED (PG 18) | S29(MP082) | PG 18 | The constraint stays in the catalogue but rejects nothing | NOT VALID + VALIDATE if enforcement is wanted | MG303/MG304 if the definition text is compared | weak | src V; mech V(P) |
| H48 | Add a CHECK without NOT VALID | S5 S9 S29 S30 S31 S32 | PG | Scan under ACCESS EXCLUSIVE | NOT VALID then VALIDATE | MG301 | covered | src V |
| H49 | CHECK calling a volatile function (now()) | S29(MP087) | PG | Rows rot into violation: later UPDATE statements and restores fail | Trigger or app check | MG301 (on add) | covered | src V |
| H50 | Add UNIQUE or PK without USING INDEX | S9 S29 S30 S31 S33(PG104, PG105) | PG | Index built under ACCESS EXCLUSIVE | CREATE UNIQUE INDEX CONCURRENTLY, then ADD CONSTRAINT ... USING INDEX | MG302, MG305 | covered | src V |
| H51 | A failed CREATE INDEX CONCURRENTLY leaves an INVALID index; the rerun fails | S32 S10 S29(MP070) | PG | Duplicates (or a deadlock) abort the build; the index stays, invalid | Check indisvalid; DROP INDEX IF EXISTS before retrying | MG302, MG803 on seeded duplicates; the leftover is not named | weak | src V; mech V(P) |
| H52 | DROP INDEX of an index a constraint owns | S29(MP097) S30(PGM027) | PG | Refused even with CASCADE on PG 18.6 (MP097's CASCADE claim did not hold) | ALTER TABLE ... DROP CONSTRAINT | MG803 | covered | src V; mech V(P) |
| H53 | Replace an index by dropping the old one before building the new | S6 | PG | Queries lose their index while the new one builds | Build new, then drop old | MG402 (note) | weak | src V |
| H54 | Create or drop an index without CONCURRENTLY; REINDEX | S1 S5 S9 S29 S30 S31 S33 S34 | PG | SHARE / ACCESS EXCLUSIVE locks for the build | CONCURRENTLY, outside a transaction | MG411, MG820 (Squawk) | covered | src V |
| H55 | Hash indexes before PostgreSQL 10 are not WAL-logged | S6 | PG < 10 | Wrong answers on replicas, rebuild after a crash | B-tree | - | not covered | src V |
| H56 | DISABLE TRIGGER ALL switches off FK enforcement | S30(PGM020) S29(MP064) | PG | Internal RI triggers disabled: orphans accepted | Avoid; re-enable in the same transaction | MG504 only for user triggers (engine reads `not tgisinternal`) | not covered | src V; mech V(P); migate V(code) |
| H57 | Column swap leaves a trigger's UPDATE OF / WHEN on the old column | S1 | PG | Stored as attribute numbers: the trigger stops firing, and the old column cannot be dropped | Recreate dependent triggers after the swap | MG504 if pg_get_triggerdef is compared | weak | src V; mech V(P) |
| H58 | Column swap silently drops a CHECK on the old column | S1 | PG | The constraint belongs to the physical column and goes with it | Add the equivalent CHECK on the new column, validated, before the swap | MG304 (note) | weak | src V; mech V(P) |
| H59 | Create a trigger on a busy table | S2 S29(MP090) S33(PG308) | PG | SHARE ROW EXCLUSIVE blocks writes; the trigger changes writes | Post-deploy, lock retries, idempotent | MG503, MG411 | covered | src V |
| H60 | Use a new enum value in the transaction that added it | S29(MP054, MP012) | PG | 'unsafe use of new value' (PG 18.6 too); before PG 12 ADD VALUE cannot run in a transaction | Commit the ADD VALUE first | MG803 when the tool wraps the file | weak | src V; mech V(P) |
| H61 | Append an enum value where order matters (`<` on the enum) | S31(require-enum-value-ordering) | PG | The new value sorts last | ADD VALUE ... BEFORE/AFTER | MG605 | covered | src V |
| H62 | Rename or remove an enum value | S7 S32 S29(MP024, MP060) | PG | Old code writes the old value | Add the new value, migrate rows, stop writing the old | MG601 | covered | src V |
| H63 | Insert rows with explicit ids and leave the sequence behind | S29(MP059) | PG | The next app insert collides on the PK | setval after the insert | MG604 | covered | src V; mech V(P); migate V(code: compares state) |
| H64 | Drop a sequence a default still uses | S2 | PG | Inserts fail | Drop the default first | MG603, MG207 | covered | src V |
| H65 | CREATE OR REPLACE a view, function or trigger with new results | S31(ban-replace-view-function) | PG | Same SQL, different answers | Deploy compatible clients first | MG502; MG505 does not compare bodies | weak | src V |
| H66 | ALTER VIEW SET (security_invoker / security_barrier) | S31(ban-alter-view-options) | PG | Privileges checked as the caller: the old role gets permission denied | Review grants and RLS for every version first | - (the view detail has no reloptions) | not covered | src V; mech V(P); migate V(code) |
| H67 | ALTER FUNCTION SET search_path, SECURITY or other options | S31(ban-alter-function-options) S29(MP099) | PG | Unqualified names stop resolving; a definer without search_path is a security hole | Schema-qualify; set search_path deliberately | MG505 covers DEFINER to INVOKER only | weak | src V; mech V(P) |
| H68 | ALTER DATABASE / ROLE / SYSTEM SET (search_path, timezone, DateStyle) | S31(ban-alter-database-options, ban-alter-role-options, ban-alter-system-options) | PG | New sessions resolve names or format values differently | Review clients first | MG801 at most (pg_db_role_setting read as unmodelled); ALTER SYSTEM not read | weak | src V; mech V(P); migate V(code) |
| H69 | ALTER ROLE NOLOGIN and other role options | S31(ban-alter-role-options) | PG | The app's role cannot connect | Review clients | - | not covered | src V |
| H70 | ALTER EXTENSION UPDATE / DROP a member | S31(ban-alter-extension) | PG | Upgrade scripts change or remove functions | Read the upgrade notes; update clients first | MG505 if functions change; otherwise U | weak | src V |
| H71 | GRANT widening | S29(MP085) | PG | More access than intended | Grant the specific privilege | - | not covered | src V |
| H72 | Policy role list change; RLS enabled without a policy | S31(ban-alter-policy-roles) S29(MP057, MP079) | PG | Rows hidden or exposed for existing roles | Policies before enabling | MG801 | covered | src V |
| H73 | Identifier over 63 bytes silently truncated | S31(identifier-too-long) | PG | The object gets a different name than written | Shorter names | - | not covered | src V |
| H74 | Autovacuum disabled on a table | S29(MP066) S33(PG320) | PG | Dead rows accumulate | Leave it on | - | not covered | src V |
| H75 | REFRESH MATERIALIZED VIEW without CONCURRENTLY; matview built WITH DATA | S29(MP033, MP096) | PG | ACCESS EXCLUSIVE during the refresh or build | CONCURRENTLY (needs a unique index); WITH NO DATA, then refresh | MG411 if observed | weak | src V |
| H76 | SQLite: a NATURAL JOIN view changes meaning when a same-named column is added | S21 | SQLite | The view text is unchanged; the join now matches on the new column too (0 rows) | Explicit join columns in views | MG502 only if view output is compared | not covered | src V; mech V(P) on 3.51.0 |
| H77 | SQLite: a SELECT * view's columns follow a RENAME COLUMN | S21 | SQLite | The view column is renamed with the table's | Explicit column lists | MG201/MG212 on the rename | covered | src V; mech V(P) |
| H78 | SQLite: ADD COLUMN with a CHECK is tested against existing rows (3.37.0+) | S21 | SQLite | Fails on rows the default violates | A default that satisfies the CHECK | MG301, MG803 with rows | covered | src V; mech V(P) |
| H79 | SQLite: ALTER COLUMN SET/DROP NOT NULL needs 3.53.0+ | S21 | SQLite | Syntax error on older engines (3.51.0 probed) | 12-step rebuild on older engines | MG701 with target_version | covered | src V; mech V(P) |
| H80 | SQLite: an ADD COLUMN DEFAULT whose value changes between releases leaves an index on it stale | S21 | SQLite | Stale expression index (the page calls it theoretical) | Simple defaults on indexed added columns | - | not covered | src V |
| H81 | SQLite: rename behaviour depends on version and legacy_alter_table (3.25/3.26) | S21 | SQLite | Triggers, views and FKs renamed or not | Pin the engine version | MG805, MG806 | weak | src V |
| H82 | No lock_timeout | S5 S9 S22 S29(MP004) S31 S2 | PG | A queued ALTER blocks every later query | SET lock_timeout, retry | MG411 | covered | src V |
| H83 | No statement_timeout on long DDL | S5 S9 S29(MP020) S31 | PG | The lock is held as long as the statement runs | SET statement_timeout | MG411 accepts either timeout as the guard (lock.rs) | covered | src V; migate V(code) |
| H84 | Several DDL statements in one transaction accumulate locks | S7 S9 S23 S29(MP008, MP058) S30(PGM026) S34 | PG | Each lock held until commit; deadlocks | One table per transaction | MG411 per table | weak | src V |
| H85 | Non-transactional migration half-applied on failure | S5 S7 S9 S23 S2 | PG | Earlier statements stay; manual repair | Small idempotent migrations (IF [NOT] EXISTS) | MG803, MG807, MG808 | covered | src V |
| H86 | BEGIN/COMMIT inside a tool's transaction; a dangling BEGIN | S33(nestedtx) S29(MP053) S31 | PG SQLite | Error or silent rollback | Remove manual transaction control, or opt the file out | MG807, MG808, MG820 | covered | src V |
| H87 | DDL hidden in DO blocks | S29(MP063) | PG | Static linters cannot see it | - | the schema diff sees the result | covered | src V |
| H88 | Data changes mixed into schema migrations | S11 S29(MP080) S4(not_null_constraints) | PG | DML holds the DDL lock; not retryable | Separate data migrations | - | not covered | src V |
| H89 | Online DDL needs a shared NOT NULL unique key between old and new schema | S15 S18 | MySQL | The copy cannot correlate rows | Keep a shared key | - | out of engine | src V |
| H90 | MySQL ALGORITHM=COPY, LOCK=SHARED/EXCLUSIVE; instant DDL cannot be reverted | S32 S17 | MySQL | Writes (and reads) blocked; no revert window | Default algorithm; online deploys | - | out of engine | src V |
| H91 | Versioned schemas (Reshape, pgroll): the app is pinned by search_path to a schema of views | S12 S13 | PG | The old app reads views in its own schema; migrations run start then complete | This is the tools' own model | - (migate compares tables) | out of model | src V |
| H92 | JSON schema validation with additionalProperties: false in the app | S1 | app | Old instances reject rows with new properties | Add the property to the schema first, use it later; remove in reverse | - | out of model | src V |

### Ledger and process hazards

| # | Hazard | Sources | migate rule | Coverage | Labels |
|---|---|---|---|---|---|
| L1 | Edit a migration already applied (checksum mismatch) | S19 S20 S2 | MG001, MG007 | covered | src V |
| L2 | Repeatable migrations (Flyway R__) and Liquibase runOnChange are re-run on purpose when edited | S20 S19 | no Flyway or Liquibase migrator in migate (crates/migrators/migrators/*.toml), so neither the rerun nor an exemption from MG001 exists | not covered | src V; migate V(ls) |
| L3 | Migration timestamp older than the last required stop or a squash, or over 21 days old | S2 | MG004 | covered | src V |
| L4 | Backport given a new timestamp: instances run it again | S2 | - (the same content under two versions) | not covered | src V |
| L5 | Two changesets with the same id from two branches | S19 | MG006 | covered | src V |
| L6 | Migration applied by hand and faked into the history table | S26 | MG011 | covered | src V |
| L7 | Rollback by reverting the schema instead of rolling forward | S7 S17 | MG812 (readback), MG219 | weak | src V |

These do not fit the situations.json shape (one change on one schema); they need fixtures with several migration files and a recorded history.

## 3. The gaps worth a corpus situation first

| Candidate | Hazard | Why first |
|---|---|---|
| pr-update-in-place-unit-change | H17 | Most common real hazard on the list with no rule: every source on expand/contract (S1, S12, S13, S28) exists because of it. Only the base tests can see it. |
| pr-shadow-swap-child-fk-follows-old | H34 | Shadow-table tools (S14-S16) and hand-written swaps; the table keeps its name and columns, so only a FK that resolves its referenced table catches it. |
| pr-sqlite-rebuild-rename-first / pr-sqlite-rebuild-insert-or-ignore | H35, H36 | The 12-step rebuild is the only way to change most things on SQLite and D1; two wrong ways, both silent or half-silent, next to migate's MG104. |
| pr-disable-trigger-all | H56 | Read in the engine code: internal triggers are filtered out, and the constraint row does not change. Likely a silent miss. |
| pr-view-security-invoker / pr-function-set-search-path / pr-database-datestyle | H66-H68 | Breaks the old app without touching a table; Squawk documents all three as opt-in rules, and the corpus has none. |
| pr-swap-columns-check-lost / pr-swap-columns-trigger-update-of | H57, H58 | GitLab's own int-to-bigint procedure; the CHECK vanishes as a note today. |
| pr-sqlite-view-natural-join-add-column | H76 | An ADD COLUMN that empties a view, with the view text unchanged. SQLite only. |
| pr-fk-new-table-locks-parent / pr-partition-of-locks-parent | H43, H39 | Lock on a table the statement does not name. Calibrates whether MG411 attributes the lock to the parent. |

## 4. Candidate situations

Written for this file on the corpus's `users`/`orders` schema; none is copied from a source. `test`, where present, is an old-app check in the shape the corpus's `confirm-*` situations use.

**What I ran (V(P)).** A validation script (not kept; the candidates are in `candidates/practitioner-rules.json`) applies `before`, `seed` and `change` with psql `ON_ERROR_STOP=1` (PostgreSQL 18.6) or `sqlite3 -bail` with foreign keys on (3.51.0), the way `corpus/run.py` does, and runs `test` on a copy of the base database and again after the change. Result: every `before` and `seed` applies; the six changes marked 'fails' below fail with the error in their note; every `test` passes on the base and fails after the change, except the one `safe` situation, whose test passes after. That test was also run against a plain in-place rename, where it failed (column "legacy" does not exist), so it can fail. **Not run:** migate itself, so every `expect` is unverified.

| id | engine | verdict | axis | expect (unverified) | change applies | old-app test |
|---|---|---|---|---|---|---|
| `pr-update-in-place-unit-change` | pg | unsafe | B | (none: a miss today) | yes | yes |
| `pr-fk-new-table-locks-parent` | pg | unsafe | L | MG303, MG411 | yes | - |
| `pr-shadow-swap-child-fk-follows-old` | pg | unsafe | B | MG303 | yes | yes |
| `pr-swap-columns-check-lost` | pg | unsafe | L | MG206, MG304 | yes | - |
| `pr-swap-columns-trigger-update-of` | pg | unsafe | B | MG504 | yes | - |
| `pr-rename-column-view-shim` | pg | safe | - | (none: a miss today) | yes | yes |
| `pr-drop-index-backing-constraint` | pg | unsafe | F | MG803 | fails | - |
| `pr-enum-value-used-same-tx` | pg | unsafe | F | MG803 | fails | - |
| `pr-explicit-ids-sequence-behind` | pg | unsafe | B | MG604 | yes | yes |
| `pr-disable-trigger-all` | pg | unsafe | B | MG504 | yes | yes |
| `pr-create-table-if-not-exists-noop` | pg | unsafe | B | (none: a miss today) | yes | - |
| `pr-view-security-invoker` | pg | unsafe | B | MG502 | yes | yes |
| `pr-function-set-search-path` | pg | unsafe | B | MG505 | yes | yes |
| `pr-fk-not-enforced` | pg | unsafe | B | MG303, MG304 | yes | - |
| `pr-not-null-not-valid-pg18` | pg | unsafe | BF | MG204 | yes | - |
| `pr-partition-of-locks-parent` | pg | unsafe | L | MG411 | yes | - |
| `pr-unique-concurrently-invalid-left` | pg | unsafe | BF | MG302, MG803 | fails | - |
| `pr-database-datestyle` | pg | unsafe | B | MG801 | yes | yes |
| `pr-drop-check-not-null` | pg | unsafe | B | MG219 | yes | - |
| `pr-default-now-literal` | pg | unsafe | B | MG209 | yes | - |
| `pr-sti-type-column` | pg | unsafe | B | MG810 | yes | - |
| `pr-sqlite-rebuild-rename-first` | sqlite | unsafe | BD | MG803 | fails | - |
| `pr-sqlite-view-natural-join-add-column` | sqlite | unsafe | B | MG502 | yes | yes |
| `pr-sqlite-rebuild-insert-or-ignore` | sqlite | unsafe | D | MG105, MG302 | yes | - |
| `pr-sqlite-add-column-check-existing-rows` | sqlite | unsafe | F | MG301, MG803 | fails | - |
| `pr-sqlite-alter-column-set-not-null` | sqlite | unsafe | F | MG701 | fails | - |

The `sources` field holds `[source, URL, what it says]` instead of the corpus's `file:line@commit`, because these are documents, not test suites. `axis` follows rules.rs (B, L, D, F); where none fits well the note says so (`pr-swap-columns-check-lost` loses a guard, not data). For `pr-create-table-if-not-exists-noop` the B is the head version breaking, not the base.

```json
[
 {
  "id": "pr-update-in-place-unit-change",
  "title": "Rewrite a column's values in place to a new unit",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "update users set price = price * 100;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [],
  "note": "Every value stays, so MG106 counts none lost, and it is not one literal, so MG107 does not apply; MG413 needs 1 MB. The old app reads cents as euros. The test is the old app's assumption, written as a query.",
  "sources": [
   [
    "GitLab",
    "https://docs.gitlab.com/development/database/avoiding_downtime_in_migrations/#data-migrations",
    "change the format: add a new column, copy, switch the app"
   ],
   [
    "Reshape",
    "https://github.com/fabianlindfors/reshape#alter-column",
    "up/down expressions keep the old schema's values"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / (count(*) = 2)::int from users where price in (10, 20)\""
 },
 {
  "id": "pr-fk-new-table-locks-parent",
  "title": "Add a foreign key from an unused table to a busy one",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table invoices (id serial primary key, user_id int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table invoices add constraint invoices_user_fk foreign key (user_id) references users(id) not valid;",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG303",
   "MG411"
  ],
  "note": "The lock that matters is on users, which the migration never names as its target. Probed on PostgreSQL 18.6: SHARE ROW EXCLUSIVE on both tables (writes to users queue), not the ACCESS EXCLUSIVE the 2016 post saw. MG411 must name public.users to count.",
  "sources": [
   [
    "GoCardless",
    "https://gocardless.com/blog/zero-downtime-postgres-migrations-the-hard-parts/",
    "15 s API outage, lock queue on the referenced table"
   ],
   [
    "GitLab",
    "https://docs.gitlab.com/development/migration_style_guide/#creating-a-new-table-when-we-have-two-foreign-keys",
    "SHARE ROW EXCLUSIVE on the referenced table"
   ]
  ]
 },
 {
  "id": "pr-shadow-swap-child-fk-follows-old",
  "title": "Swap a rebuilt copy of a parent table into place by renames",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table users_new (like users including all);\ninsert into users_new select * from users;\nalter table users rename to users_old;\nalter table users_new rename to users;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG303"
  ],
  "note": "orders' foreign key follows the old table by OID and now points at users_old (probed on PostgreSQL 18.6), so an order for any user created after the swap is refused. users keeps its name and columns, so only a foreign-key comparison that resolves the referenced table sees it.",
  "sources": [
   [
    "pt-online-schema-change",
    "https://docs.percona.com/percona-toolkit/pt-online-schema-change.html",
    "--alter-foreign-keys-method: foreign keys keep referencing the old table"
   ],
   [
    "pg-osc",
    "https://github.com/shayonj/pg-osc#few-things-to-keep-in-mind",
    "foreign keys dropped and re-added NOT VALID after the swap"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email) values ('c@x')\" -c \"insert into orders (user_id, total) select max(id), 1 from users\""
 },
 {
  "id": "pr-swap-columns-check-lost",
  "title": "Widen a column by add-copy-rename-drop; its CHECK goes with the old column",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add constraint price_nonneg check (price >= 0);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column price_new bigint;\nupdate users set price_new = price;\nalter table users rename column price to price_old;\nalter table users rename column price_new to price;\nalter table users drop column price_old;",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG206",
   "MG304"
  ],
  "note": "PostgreSQL drops price_nonneg with price_old and says nothing; a negative price is accepted afterwards (probed, 18.6). MG304 reports a dropped CHECK as a note only, so today this is 'missed (a note only)' for the guard.",
  "sources": [
   [
    "GitLab",
    "https://docs.gitlab.com/development/database/avoiding_downtime_in_migrations/#check-constraints-on-a-swapped-column",
    "constraint stays on the physical column and is dropped silently"
   ]
  ]
 },
 {
  "id": "pr-swap-columns-trigger-update-of",
  "title": "Swap columns under a trigger that fires on UPDATE OF the column",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function touch_price() returns trigger language plpgsql as $$ begin new.nice := true; return new; end $$;\ncreate trigger users_price before update of price on users for each row execute function touch_price();\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column price_new bigint;\nupdate users set price_new = price;\nalter table users rename column price to price_old;\nalter table users rename column price_new to price;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG504"
  ],
  "note": "The trigger keeps the attribute number: its definition now reads UPDATE OF price_old, so an update of price no longer fires it, and dropping price_old later fails because the trigger depends on it (both probed, 18.6).",
  "sources": [
   [
    "GitLab",
    "https://docs.gitlab.com/development/database/avoiding_downtime_in_migrations/#triggers-that-reference-a-swapped-column",
    "UPDATE OF list and WHEN stored as attribute numbers"
   ]
  ]
 },
 {
  "id": "pr-rename-column-view-shim",
  "title": "Rename a column behind an updatable view that serves both names",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "begin;\nalter table users rename to users_t;\nalter table users_t rename column legacy to legacy2;\ncreate view users as select *, legacy2 as legacy from users_t;\ncommit;",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "Old code inserts and reads legacy, new code legacy2, both through the view (probed, 18.6; writing both names in one statement fails: 'multiple assignments to same column'). orders' foreign key moves to users_t, which is fine here. Expect migate to be stricter (MG101 on users, MG201 on legacy): the MG101 view-shim note requires the view to select the columns unchanged.",
  "sources": [
   [
    "django-pg-zero-downtime-migrations",
    "https://github.com/tbicr/django-pg-zero-downtime-migrations#rename-columns",
    "rename column with an updatable view in one transaction"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email, legacy) values ('c@x', 'L3')\" -c \"select legacy from users where email = 'c@x'\""
 },
 {
  "id": "pr-drop-index-backing-constraint",
  "title": "Drop the index behind a UNIQUE constraint, with CASCADE",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add constraint users_email_key unique (email);\ncreate table invoices (id serial primary key, email text references users(email));\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "drop index users_email_key cascade;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "PostgreSQL 18.6 refuses it with or without CASCADE ('constraint users_email_key ... requires it'), as pg-migration-lint PGM027 says; MigrationPilot MP097's claim that CASCADE drops the constraint and its foreign keys did not hold there.",
  "sources": [
   [
    "pg-migration-lint",
    "https://robert-sjoblom.github.io/pg-migration-lint/rules",
    "PGM027 DROP INDEX of a constraint's index is refused"
   ],
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP097.md",
    "ban-drop-constraint-backing-index"
   ]
  ]
 },
 {
  "id": "pr-enum-value-used-same-tx",
  "title": "Add an enum value and use it in the same transaction",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate type mood as enum ('sad', 'ok', 'happy');\nalter table users add column mood mood;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "begin;\nalter type mood add value 'ecstatic';\nupdate users set mood = 'ecstatic' where id = 1;\ncommit;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "ERROR: unsafe use of new value, on PostgreSQL 18.6 too (probed). The same two statements in autocommit succeed. A migrator that wraps each file in a transaction (Prisma, TypeORM, Alembic per MigrationPilot) fails at deploy.",
  "sources": [
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP054.md",
    "alter-type-add-value-in-transaction"
   ]
  ]
 },
 {
  "id": "pr-explicit-ids-sequence-behind",
  "title": "Insert rows with explicit ids and leave the sequence behind",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "insert into orders (id, user_id, total) values (3, 1, 9), (4, 2, 11);",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG604"
  ],
  "note": "The next insert takes id 3 and fails on orders_pkey (probed, 18.6). MG604 compares sequence state after the migrations, so it should see this as it sees a RESTART.",
  "sources": [
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP059.md",
    "sequence-not-reset-after-data-migration"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into orders (user_id, total) values (1, 1)\""
 },
 {
  "id": "pr-disable-trigger-all",
  "title": "Disable all triggers on a table, foreign-key triggers included",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table orders disable trigger all;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG504"
  ],
  "note": "Disables the internal RI_ConstraintTrigger_* triggers: an order for user 999 is accepted (probed, 18.6; needs a superuser). migate's trigger query reads 'not tgisinternal', and the constraint row is unchanged, so this is likely missed today.",
  "sources": [
   [
    "pg-migration-lint",
    "https://robert-sjoblom.github.io/pg-migration-lint/rules",
    "PGM020 DISABLE TRIGGER suppresses FK enforcement"
   ],
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP064.md",
    "ban-disable-trigger"
   ]
  ],
  "test": "! psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into orders (user_id, total) values (999, 1)\""
 },
 {
  "id": "pr-create-table-if-not-exists-noop",
  "title": "CREATE TABLE IF NOT EXISTS over an existing table with a new column",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table if not exists orders (id serial primary key, user_id int references users(id), total int,\n  currency text not null default 'EUR');",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [],
  "note": "A notice and no change (probed, 18.6): the head version expects orders.currency, which never exists. It breaks the new version, not the old one, so the schema diff and the base tests see nothing; only head-version tests on the migrated database would.",
  "sources": [
   [
    "pg-migration-lint",
    "https://robert-sjoblom.github.io/pg-migration-lint/rules",
    "PGM403 CREATE TABLE IF NOT EXISTS is a misleading no-op"
   ]
  ]
 },
 {
  "id": "pr-view-security-invoker",
  "title": "Make a view check privileges as the caller",
  "engine": "pg",
  "before": "do $$ begin if not exists (select 1 from pg_roles where rolname = 'app_view') then create role app_view; end if; end $$;\ncreate table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate view user_names as select id, name from users;\ngrant select on user_names to app_view;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter view user_names set (security_invoker = true);",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG502"
  ],
  "note": "app_view could read the view, not the table: afterwards 'permission denied for table users' (probed, 18.6). migate's view detail holds the definition and whether it is materialized, not reloptions, so this is likely missed today.",
  "sources": [
   [
    "Squawk",
    "https://raw.githubusercontent.com/sbdchd/squawk/master/docs/docs/ban-alter-view-options.md",
    "ban-alter-view-options (opt-in)"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"set role app_view\" -c \"select count(*) from user_names\""
 },
 {
  "id": "pr-function-set-search-path",
  "title": "Pin a function's search_path to a schema its body does not live in",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate schema private;\ncreate function order_total(u int) returns bigint language sql as 'select sum(total) from orders where user_id = u';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter function order_total(int) set search_path = private;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG505"
  ],
  "note": "'relation \"orders\" does not exist' afterwards (probed, 18.6). The signature and result type stay, and MG505 does not compare bodies; pg_get_functiondef does print the SET clause.",
  "sources": [
   [
    "Squawk",
    "https://raw.githubusercontent.com/sbdchd/squawk/master/docs/docs/ban-alter-function-options.md",
    "ban-alter-function-options (opt-in)"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select order_total(1)\""
 },
 {
  "id": "pr-fk-not-enforced",
  "title": "Stop enforcing a foreign key (PostgreSQL 18)",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table orders alter constraint orders_user_id_fkey not enforced;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG303",
   "MG304"
  ],
  "note": "An order for user 999 is accepted afterwards (probed, 18.6); the constraint stays in the catalogue, so a check that only lists constraints by name sees nothing. Same loosening as MG304's dropped foreign key.",
  "sources": [
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP082.md",
    "warn-not-enforced-constraint"
   ]
  ]
 },
 {
  "id": "pr-not-null-not-valid-pg18",
  "title": "Add a NOT NULL constraint NOT VALID (PostgreSQL 18)",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add constraint name_nn not null name not valid;",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG204"
  ],
  "note": "Probed on 18.6: existing NULLs stay, attnotnull is true at once, and the old app's insert without a name fails. NOT VALID skips the scan only; it does not delay enforcement for new rows. Needs target_version 18 (MG701 on older).",
  "sources": [
   [
    "MigrationPilot",
    "https://github.com/mickelsamuel/migrationpilot/blob/main/docs/rules/MP081.md",
    "prefer-pg18-not-null-not-valid"
   ]
  ]
 },
 {
  "id": "pr-partition-of-locks-parent",
  "title": "Create a new partition directly with PARTITION OF",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create table events_2026 partition of events for values from ('2026-01-01') to ('2027-01-01');",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG411"
  ],
  "note": "ACCESS EXCLUSIVE on the parent events (probed, 18.6), so every query on every partition queues. The created table is new, but the parent is not: MG411 must name public.events.",
  "sources": [
   [
    "pg-migration-lint",
    "https://robert-sjoblom.github.io/pg-migration-lint/rules",
    "PGM024 CREATE TABLE PARTITION OF locks the parent"
   ]
  ]
 },
 {
  "id": "pr-unique-concurrently-invalid-left",
  "title": "Build a unique index concurrently over duplicates",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\nupdate users set country = 'TN';\n",
  "change": "create unique index concurrently users_country_uq on users (country);",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG302",
   "MG803"
  ],
  "note": "Fails on the duplicate and leaves users_country_uq behind INVALID; running the migration again fails with 'relation already exists' (probed, 18.6). Nothing reports the leftover invalid index.",
  "sources": [
   [
    "strong_migrations",
    "https://github.com/ankane/strong_migrations#invalid-indexes",
    "invalid index left behind; rerun errors"
   ],
   [
    "zero-downtime-migrations (Yandex)",
    "https://github.com/yandex/zero-downtime-migrations#note-about-indexes",
    "checks index status after CONCURRENTLY"
   ]
  ]
 },
 {
  "id": "pr-database-datestyle",
  "title": "Change the database's DateStyle",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "do $$ begin execute format('alter database %I set datestyle = %L', current_database(), 'SQL, DMY'); end $$;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG801"
  ],
  "note": "New sessions render timestamps as 01/01/2026 12:00:00 (probed, 18.6). migate reads pg_db_role_setting as an unmodelled object (engine code), so MG801 is the most it can say.",
  "sources": [
   [
    "Squawk",
    "https://raw.githubusercontent.com/sbdchd/squawk/master/docs/docs/ban-alter-database-options.md",
    "ban-alter-database-options (opt-in)"
   ]
  ],
  "test": "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"select 1 / (deleted_at::text = '2026-01-01 12:00:00')::int from users where id = 1\""
 },
 {
  "id": "pr-drop-check-not-null",
  "title": "Drop a NOT NULL that is enforced by a CHECK constraint",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add constraint users_name_nn check (name is not null);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users drop constraint users_name_nn;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG219"
  ],
  "note": "Same effect as DROP NOT NULL, which MG219 warns about, but migate sees a dropped CHECK (MG304, a note). GitLab enforces NOT NULL this way on large tables, so the shape is common there.",
  "sources": [
   [
    "GitLab",
    "https://docs.gitlab.com/development/database/not_null_constraints/#dropping-a-not-null-constraint-with-a-check-constraint-on-the-column",
    "NOT NULL kept as a CHECK"
   ],
   [
    "Squawk",
    "https://raw.githubusercontent.com/sbdchd/squawk/master/docs/docs/ban-drop-not-null.md",
    "ban-drop-not-null"
   ]
  ]
 },
 {
  "id": "pr-default-now-literal",
  "title": "Set a timestamp default to the string 'now()'",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users alter column deleted_at set default 'now()';",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG209"
  ],
  "note": "Stored as the migration's own time, a constant (probed, 18.6), not now() per insert. MG209 flags any default change; the finding could say the default is frozen.",
  "sources": [
   [
    "pg_ha_migrations (Braintree)",
    "https://github.com/braintree/pg_ha_migrations#safe_change_column_default",
    "functional expression evaluated at migration time"
   ]
  ]
 },
 {
  "id": "pr-sti-type-column",
  "title": "Add an ORM inheritance discriminator column with a default",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column type text default 'Member';",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG810"
  ],
  "note": "Plain SQL is harmless; a Rails app with single-table inheritance on users instantiates a class Member the old code lacks. Only the base version's own tests (MG810) can show it; MG210 is a note.",
  "sources": [
   [
    "online_migrations",
    "https://github.com/fatkodima/online_migrations#adding-a-single-table-inheritance-column",
    "adding a single table inheritance column"
   ]
  ]
 },
 {
  "id": "pr-sqlite-rebuild-rename-first",
  "title": "Rebuild a parent table by renaming the original away first",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text);\nCREATE TABLE orders (id integer primary key, user_id integer references users(id), total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x'),(2,'b@x');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users RENAME TO users_old;\nCREATE TABLE users (id integer primary key, email text not null);\nINSERT INTO users SELECT id, email FROM users_old;\nDROP TABLE users_old;",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG803"
  ],
  "note": "SQLite 3.26+ rewrites orders' REFERENCES to \"users_old\" on the rename; with foreign keys on, DROP TABLE users_old then fails (FOREIGN KEY constraint failed), and with them off it succeeds and every later insert into orders fails with 'no such table: main.users_old' (both probed, 3.51.0). The safe order creates new_X, copies, drops X, renames new_X to X.",
  "sources": [
   [
    "SQLite",
    "https://www.sqlite.org/lang_altertable.html#otheralter",
    "the 12-step procedure; renaming first corrupts references"
   ]
  ]
 },
 {
  "id": "pr-sqlite-view-natural-join-add-column",
  "title": "Add a column that a NATURAL JOIN view starts joining on",
  "engine": "sqlite",
  "before": "CREATE TABLE users (user_id integer primary key, email text);\nCREATE TABLE orders (order_id integer primary key, user_id int, total int);\nCREATE VIEW user_orders AS SELECT * FROM orders NATURAL JOIN users;\n",
  "seed": "INSERT INTO users VALUES (1,'a@x');\nINSERT INTO orders VALUES (10,1,5);\n",
  "change": "ALTER TABLE orders ADD COLUMN email text;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG502"
  ],
  "note": "The view's text is unchanged, but it now joins on email too and returns no rows (probed, 3.51.0). PostgreSQL expands NATURAL JOIN when the view is created, so this is SQLite only. Likely missed: the view definition text does not change.",
  "sources": [
   [
    "SQLite",
    "https://www.sqlite.org/lang_altertable.html",
    "ALTER TABLE edits schema text; NATURAL JOIN in a view changes meaning"
   ]
  ],
  "test": "test \"$(sqlite3 \"$DB\" \"select count(*) from user_orders\")\" = 1"
 },
 {
  "id": "pr-sqlite-rebuild-insert-or-ignore",
  "title": "Rebuild with a new UNIQUE and copy with INSERT OR IGNORE",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text);\nCREATE TABLE orders (id integer primary key, user_id integer references users(id), total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x'),(2,'a@x');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "CREATE TABLE users_new (id integer primary key, email text unique);\nINSERT OR IGNORE INTO users_new SELECT id, email FROM users;\nPRAGMA foreign_keys=OFF;\nDROP TABLE users;\nALTER TABLE users_new RENAME TO users;\nPRAGMA foreign_keys=ON;",
  "verdict": "unsafe",
  "axis": "D",
  "expect": [
   "MG105",
   "MG302"
  ],
  "note": "The duplicate row is dropped without an error, and orders row 2 is left pointing at it (PRAGMA foreign_key_check, probed 3.51.0). On D1, PRAGMA foreign_keys has no effect inside a migration (relayed from migate's MG104 text), so there the DROP itself may cascade.",
  "sources": [
   [
    "Shopify Engineering",
    "https://shopify.engineering/add-not-null-colums-to-database",
    "shadow-table copy with a new unique index loses duplicate rows (MySQL, LHM)"
   ]
  ]
 },
 {
  "id": "pr-sqlite-add-column-check-existing-rows",
  "title": "Add a column whose CHECK the default violates",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text);\nCREATE TABLE orders (id integer primary key, user_id integer references users(id), total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x'),(2,'b@x');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE orders ADD COLUMN qty int DEFAULT 0 CHECK (qty > 0);",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG301",
   "MG803"
  ],
  "note": "Since SQLite 3.37.0 the new CHECK is tested against existing rows: 'CHECK constraint failed' (probed, 3.51.0). On an empty table it succeeds.",
  "sources": [
   [
    "SQLite",
    "https://www.sqlite.org/lang_altertable.html#alter_table_add_column",
    "CHECK on an added column tested against existing rows (3.37.0)"
   ]
  ]
 },
 {
  "id": "pr-sqlite-alter-column-set-not-null",
  "title": "SQLite 3.53 ALTER COLUMN SET NOT NULL on an older engine",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text);\nCREATE TABLE orders (id integer primary key, user_id integer references users(id), total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x'),(2,'b@x');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users ALTER COLUMN email SET NOT NULL;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG701"
  ],
  "note": "Added in SQLite 3.53.0 (2026-04-09); a syntax error on 3.51.0 (probed). Needs target_version below 3.53 and a sandbox SQLite of 3.53 or later to separate MG701 from MG803. Which SQLite D1 runs is not checked here.",
  "sources": [
   [
    "SQLite",
    "https://www.sqlite.org/lang_altertable.html#alter_table_alter_column",
    "ALTER COLUMN SET/DROP NOT NULL, 3.53.0"
   ]
  ]
 }
]
```

## 5. Not reached or not done

- Braintree's Medium post (S8): bot wall, skipped; no other route tried.
- Liquibase's best-practices page: the URL served the FAQ. Flyway's out-of-order page: the URL served the 'group' setting page. Neither re-searched.
- MySQL hazards are listed but have no candidates: migate's engines are SQLite and PostgreSQL.
- Coverage is read, not observed: no candidate went through `corpus/run.py`. The 'likely missed' calls for H56, H66 and H76 rest on reading the engine's catalogue queries, not on a run.
- PlanetScale, GoCardless, Shopify, Discourse, Basecamp, Stripe and the Atlas docs site state no licence I could find (U): cite them, do not copy text.
