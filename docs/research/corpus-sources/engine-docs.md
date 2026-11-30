# Engine documentation: locks, rewrites and version differences for migate's corpus

Sources: PostgreSQL's manual for versions 11 to 19 and its release notes, the pgsql-committers and pgsql-bugs archives,
the commitfest app, the postgres/postgres GitHub mirror (only to see whether a commit is in the `REL_19_0` tag), and
sqlite.org's pages plus one test file from its source tree. I fetched every page with curl on 2026-11-30 and read it
as text. The copies are in `raw/` next to this file. `scripts/candidates.py` builds section 3's JSON and checks its
ids and verdict/axis pairs.

Labels: **V** means I read it in that primary source. **R** means it is relayed, or inferred from V facts without
being stated anywhere. **U** means unknown. "Default rule" means the ALTER TABLE page's own rule: *"An ACCESS
EXCLUSIVE lock is acquired unless explicitly noted"* (every version 11 to 19, V). Nothing was run against a database.
The only command I ran on an engine was `sqlite3 --version`, which printed 3.51.0 on this Mac (V).

Release dates (V, from each page's own header): 11: 2018-10-18, 12: 2019-10-03, 13: 2020-09-24, 14: 2021-09-30,
15: 2022-10-13, 16: 2023-09-14, 17: 2024-09-26, 18: 2025-09-25, 19: 2026-11-19.

Short names for the URLs used below:
- `AT<n>`: `https://www.postgresql.org/docs/<n>/sql-altertable.html`
- `RN<n>`: `https://www.postgresql.org/docs/release/<n>.0/`
- `LK`: `https://www.postgresql.org/docs/19/explicit-locking.html` (13.3.1, Table-Level Locks)
- `CI`: `https://www.postgresql.org/docs/19/sql-createindex.html` (Building Indexes Concurrently)
- `SQ-AT`: `https://www.sqlite.org/lang_altertable.html`

## 1. DDL operations: lock, rewrite or scan, version changes

### PostgreSQL

| Statement form | Lock taken | Rewrite / scan | Changed in | Source | Label |
|---|---|---|---|---|---|
| `ADD COLUMN c t` (no default) | ACCESS EXCLUSIVE (default rule) | none | none | AT19 Notes | V |
| `ADD COLUMN ... DEFAULT <non-volatile>` | ACCESS EXCLUSIVE | none: the value goes into the catalog ("fast default") | **11**. Before 11, any non-null default rewrote the table | RN11 Utility Commands ("Allow ALTER TABLE to add a column with a non-null default without doing a table rewrite"); AT11 Notes | V |
| `ADD COLUMN ... DEFAULT <volatile>` (e.g. `clock_timestamp()`, `gen_random_uuid()`) | ACCESS EXCLUSIVE | rewrites the table and its indexes | none | AT11 and AT19 Notes | V |
| `ADD COLUMN` stored generated / identity / domain type with constraints | ACCESS EXCLUSIVE | rewrites the table and its indexes | 18's page is the first to list all three. A fast default for constrained domains was committed on 2026-03-12 (a0b6ef29a518) and reverted on 2026-06-08 (a0354e29c41a): **19.0 still rewrites** | AT18/AT19 Notes; [commit mail](https://www.postgresql.org/message-id/E1w0oAp-003fmX-2Z%40gemulon.postgresql.org); the revert is in `REL_19_0` on the GitHub mirror | V (pages, commit, revert). U whether 15-17 rewrote stored generated or identity columns too (their pages do not say) |
| `ADD COLUMN ... GENERATED ALWAYS AS (e) VIRTUAL` | ACCESS EXCLUSIVE | "never requires a rewrite" | **18** (virtual added, and made the default kind) | AT18 Notes; RN18 Utility Commands | V |
| `DROP COLUMN` | ACCESS EXCLUSIVE | none: the column becomes invisible, and its space is reclaimed by later rewrites | none | AT11 and AT19 Notes | V |
| `ALTER COLUMN TYPE` | ACCESS EXCLUSIVE | rewrite, unless USING keeps the contents and the old type is binary-coercible (or an unconstrained domain over the new type). Indexes are rebuilt unless provably equivalent; a collation change always rebuilds them | **12**: timestamp↔timestamptz with the session zone at UTC skips the rewrite. The index wording changed between 13 and 15 | AT13, AT15, AT19 Notes; RN12 Utility Commands | V. U whether the 13→15 wording change reflects a change in behaviour |
| `ALTER COLUMN SET NOT NULL` | ACCESS EXCLUSIVE | full scan, unless a valid CHECK proves no NULLs | **12**: the CHECK skip. **18**: it also validates an existing invalid not-null constraint | RN12 ("Allow ALTER TABLE ... SET NOT NULL to avoid unnecessary table scans"); AT13 (first text); AT18 | V |
| `ADD [CONSTRAINT n] NOT NULL col [NOT VALID]` | ACCESS EXCLUSIVE | no scan with NOT VALID | **18** (NOT NULL becomes a table constraint; 17's grammar has none) | createtable-18 and -17 `table_constraint` grammar; RN18 Constraints | V |
| `DROP NOT NULL`, `SET/DROP DEFAULT` | ACCESS EXCLUSIVE (default rule) | none ("does not cause rows already in the table to change") | 18: NOT NULL becomes a named pg_constraint row, so `DROP CONSTRAINT <name>` also works | AT19; RN18 | V |
| `ADD CHECK` | ACCESS EXCLUSIVE | scan, unless NOT VALID. NOT ENFORCED (18+) verifies nothing | 18: NOT ENFORCED | AT19 ADD table_constraint, Notes; RN18 | V |
| `ADD FOREIGN KEY` | SHARE ROW EXCLUSIVE on both tables | scans unless NOT VALID | **18**: NOT VALID allowed on partitioned tables | AT11/AT19 ADD table_constraint; RN18 Constraints | V |
| `VALIDATE CONSTRAINT` | SHARE UPDATE EXCLUSIVE (plus ROW SHARE on the referenced table for an FK) | scan | 18: not-null constraints can be validated too | AT11 Notes (ROW SHARE); AT19 | V |
| `ADD UNIQUE / PRIMARY KEY` | ACCESS EXCLUSIVE | index build. A PK on columns not yet NOT NULL also runs SET NOT NULL (a full scan) | none | AT19 ADD table_constraint_using_index | V |
| `ADD CONSTRAINT ... USING INDEX` | ACCESS EXCLUSIVE, brief | none (the index is built beforehand with CREATE UNIQUE INDEX CONCURRENTLY) | none | AT17/AT19 | V |
| `ALTER CONSTRAINT` (deferrability: FKs only; `[NOT] ENFORCED`: FKs in 18, CHECK constraints in 19) | ACCESS EXCLUSIVE (default rule) | setting ENFORCED verifies the existing rows | **18** FK enforceability; **19** CHECK | AT19 ALTER CONSTRAINT; RN18; RN19 Constraints | V. U: whether the ENFORCED scan has its own lock level |
| `ALTER CONSTRAINT ... [NO] INHERIT` (not-null only) | default rule | none | 18 | AT18; RN18 | V |
| `ENABLE/DISABLE TRIGGER`, `CREATE TRIGGER` | SHARE ROW EXCLUSIVE | none | none | AT19; LK | V |
| `SET STATISTICS`, attribute options, `CLUSTER ON`, `SET WITHOUT CLUSTER`, `SET (fillfactor / autovacuum / toast / parallel_workers)` | SHARE UPDATE EXCLUSIVE | none (storage parameters take effect only on a later rewrite) | none | AT11, AT19 | V |
| `SET TABLESPACE` | ACCESS EXCLUSIVE | copies the data files | none | AT19 | V |
| `SET ACCESS METHOD` | ACCESS EXCLUSIVE | rewrite | **15** (new form); 17 `DEFAULT` | RN15; AT15/AT17 | V |
| `SET LOGGED / UNLOGGED` | ACCESS EXCLUSIVE (default rule) | rewrite: R (migate's MG215 says so; the page does not) | **18**: refused on a partitioned table, which was a silent no-op before | RN18 Migration ("Disallow unlogged partitioned tables") | V for 18. R for the rewrite |
| `ALTER COLUMN SET EXPRESSION AS` | ACCESS EXCLUSIVE | stored: rewrite. Virtual: no rewrite, but a scan when a constraint uses the column | **17** (new form); 18 virtual; **19** allowed on virtual columns that a CHECK uses | RN17; AT18; AT19; RN19 Constraints | V |
| `ALTER COLUMN DROP EXPRESSION` | default rule | none stated ("existing data is retained") | 13 | RN13; AT19 | V. U for virtual columns |
| `ADD GENERATED ... AS IDENTITY` on an existing column | default rule | not stated | 17: identity columns on partitioned tables | RN17 | V for the form. U for any rewrite |
| `ATTACH PARTITION` | SHARE UPDATE EXCLUSIVE on the parent, ACCESS EXCLUSIVE on the attached table and on the default partition | scans the attached table, and the default partition, unless a matching valid CHECK exists | **12**: from ACCESS EXCLUSIVE on the parent (11's page has no reduced-lock sentence) | RN12 Partitioning; AT12 | V |
| `DETACH PARTITION` | ACCESS EXCLUSIVE (default rule); SHARE on tables whose FKs reference it | none | none | AT13, AT19 | V |
| `DETACH PARTITION ... CONCURRENTLY` | first transaction: SHARE UPDATE EXCLUSIVE on parent and partition; second: SHARE UPDATE EXCLUSIVE on the parent, ACCESS EXCLUSIVE on the partition. Not allowed in a transaction block or with a default partition | none. **14-18 add a CHECK duplicating the bound; 19 does not.** Since the backpatch, 14-18 also skip it for hash partitions | **14** (new). Commit "Stop creating constraints during DETACH CONCURRENTLY", 2025-10-11, backpatched to 14 for hash only | RN14; AT18 vs AT19 (sentence removed); [commit mail](https://www.postgresql.org/message-id/E1v7eN0-001Cak-2W%40gemulon.postgresql.org) | V. U: which minor releases carry the hash-only fix |
| `MERGE PARTITIONS / SPLIT PARTITION` | n/a | n/a | committed for 19 on 2025-12-14, reverted on 2026-08-27: **not in 19.0** | `REL_19_0` history on the GitHub mirror (3e8bcc8644fe) | V |
| `CREATE INDEX` | SHARE (blocks writes, not reads) | one build scan | none | LK; CI | V |
| `CREATE INDEX CONCURRENTLY` | SHARE UPDATE EXCLUSIVE | two scans, waits for older transactions; leaves an INVALID index if it fails; not in a transaction block; **not supported on partitioned tables** | none | CI | V |
| `DROP INDEX [CONCURRENTLY]` | ACCESS EXCLUSIVE on the table / waits for conflicting transactions instead; CONCURRENTLY: one index, no CASCADE, not in a transaction block | none | none | `https://www.postgresql.org/docs/19/sql-dropindex.html` | V |
| `REINDEX [CONCURRENTLY]` | LK lists REINDEX under ACCESS EXCLUSIVE; the REINDEX page says a standard rebuild "locks out writes (but not reads)". CONCURRENTLY takes SHARE UPDATE EXCLUSIVE | rebuilds the index | **12**: CONCURRENTLY | LK; `.../19/sql-reindex.html`; RN12 | V (the two pages differ in wording) |
| `ALTER INDEX ... RENAME` | SHARE UPDATE EXCLUSIVE | none | U (when it was lowered) | `.../19/sql-alterindex.html` | V for 19 |
| `VACUUM FULL`, `CLUSTER` | ACCESS EXCLUSIVE | rewrite | **19**: deprecated in favour of REPACK, but still accepted | LK; `.../19/sql-vacuum.html`; RN19 Utility Commands | V |
| `REPACK [CONCURRENTLY]` | ACCESS EXCLUSIVE; with CONCURRENTLY only while swapping files | rewrite | **19** (new) | `.../19/sql-repack.html`; LK; RN19 | V |
| `REFRESH MATERIALIZED VIEW [CONCURRENTLY]` | ACCESS EXCLUSIVE / EXCLUSIVE | replaces the contents | none | LK | V |
| `DROP TABLE`, `TRUNCATE` | ACCESS EXCLUSIVE | n/a | none | LK | V |
| `ALTER TYPE ... ADD VALUE` (enum) | U (the page names none) | none | **11**: refused inside a transaction block. **12**: allowed, but the new value cannot be used until commit. **17**: usable at once if the type was created in the same transaction | `.../11/sql-altertype.html` Notes; `.../12/...` and `.../19/sql-altertype.html` Notes; RN12; RN17 | V (lock: U) |
| `CREATE STATISTICS`, `COMMENT ON`, plain `VACUUM`, `ANALYZE` | SHARE UPDATE EXCLUSIVE | none | none | LK | V |

Lock conflicts (LK Table 13.2, V): only ACCESS EXCLUSIVE blocks a plain SELECT. SHARE (CREATE INDEX), SHARE ROW
EXCLUSIVE (ADD FK, triggers), EXCLUSIVE and ACCESS EXCLUSIVE block INSERT/UPDATE/DELETE. SHARE UPDATE EXCLUSIVE blocks
other schema changes and VACUUM, not DML. A lock is held until the end of the transaction (LK, V). So a cheap ALTER
followed by a slow statement in the same transaction keeps the strong lock for the whole time; the corpus situation
`statements-after-exclusive-lock` covers this.

Logical replication (V, `.../19/logical-replication-restrictions.html` and `.../19/logical-replication-publication.html`):
- DDL is not replicated. A subscriber errors until its schema matches, and additive changes should be applied to the
  subscriber first (matches MG218).
- Sequence changes are not replicated incrementally. **19** adds `ALTER SUBSCRIPTION ... REFRESH SEQUENCES` and
  `FOR ALL SEQUENCES` (RN19 Logical Replication).
- A table without a usable replica identity (NOTHING, DEFAULT without a PK, or USING INDEX on a dropped index) refuses
  UPDATE and DELETE on the publisher (matches MG213).
- **15**: row filters and column lists. For UPDATE and DELETE to be published, a row filter may only use replica
  identity columns, and a column list must include them (`.../19/sql-createpublication.html` Notes; RN15).
- **18**: stored generated columns can be published (`publish_generated_columns`, or naming them in a column list).
  A generated column that is part of the replica identity must be published (RN18; sql-createpublication Notes).
- **19**: `EXCEPT` in `FOR ALL TABLES` (RN19).

### SQLite

SQLite stores the schema as the text of the CREATE statements, and ALTER TABLE edits that text (SQ-AT §1, V).
Locking is database-wide: one writer at a time (R, not read in this pass; `https://www.sqlite.org/lockingv3.html`).

| Statement | Rewrite / scan | Since / changed | Source | Label |
|---|---|---|---|---|
| `ALTER TABLE t RENAME TO u` | none | 3.1.0. **3.25.0**: references inside triggers and views are renamed too. **3.26.0**: FK references in child tables are always renamed, even with `foreign_keys=OFF`. `PRAGMA legacy_alter_table=ON` restores the pre-3.25 behaviour (per connection, not persistent) | SQ-AT §2 and its table; `https://www.sqlite.org/pragma.html#pragma_legacy_alter_table`; changes.html 3.25.2, 3.26.0 | V |
| `RENAME COLUMN a TO b` | none. Indexes, triggers and views are updated; it fails if the rename would make a trigger or view ambiguous | **3.25.0** | SQ-AT §3; changes.html 3.25.0 | V |
| `ADD COLUMN` | none (only the text changes), except: a CHECK, or NOT NULL on a generated column, is **checked against existing rows since 3.37.0**. Not allowed: PRIMARY KEY or UNIQUE; CURRENT_* or parenthesised-expression defaults; NOT NULL without a non-null default; REFERENCES with a non-NULL default while FKs are on; STORED generated columns (VIRTUAL is allowed) | 3.2.0; 3.37.0 | SQ-AT §4; `https://www.sqlite.org/gencol.html` §2.1, limitation 7 | V |
| `DROP COLUMN` | rewrites the table's content. Refused if the column is in a PK, UNIQUE, an index, a partial-index WHERE, another CHECK, an FK, a generated column's expression, a trigger or a view | **3.35.0** (with corruption fixes in 3.35.1 and 3.35.5) | SQ-AT §5; changes.html | V |
| `ALTER COLUMN c SET NOT NULL` / `DROP NOT NULL` | SET NOT NULL fails with "constraint failed" when a row is NULL, so it reads the table | **3.53.0** (2026-04-09) | SQ-AT §6; changes.html 3.53.0 item 3a; `test/altercons.test` at `version-3.53.0`, tests 5.2.1 and 7.1 | V |
| `ADD [CONSTRAINT n] CHECK (e)` / `DROP CONSTRAINT n` | ADD CHECK fails on existing violating rows | **3.53.0** | SQ-AT syntax diagram (SVG text); altercons.test 6.x | V |
| ALTER on columns named `rowid`, `_rowid_`, `oid` | refused | 3.54.0 | changes.html 3.54.0 item 3 | V |
| The 12-step rebuild (`foreign_keys=OFF`, BEGIN, create `new_X`, copy, drop `X`, rename `new_X`→`X`, rebuild indexes/triggers/views, `foreign_key_check`, COMMIT, FKs back on) | copies every row | renaming the *old* table first is "Incorrect" and "might corrupt references", especially since 3.25/3.26 | SQ-AT §8 | V |
| `PRAGMA foreign_keys` | "a no-op within a transaction" | 3.6.19 | pragma.html#pragma_foreign_keys | V |
| `DROP TABLE` with FKs on | an implicit DELETE first: FK actions run, and an immediate violation stops the DROP | 3.6.19 | `https://www.sqlite.org/foreignkeys.html` §5 | V |
| STRICT tables | n/a | **3.37.0**. Older versions report a schema error on such a database | `https://www.sqlite.org/stricttables.html` §4 | V |
| Generated columns | n/a | **3.31.0**. Older versions read the database as corrupt | gencol.html §4 | V |

## 2. Version-dependent behaviour a migration can meet

Each entry: what changes, which versions, what a migration tested on one version and run on another meets, and
whether migate sees it today, judged from the rule catalogue's descriptions only, not by running migate.

1. **Enum ADD VALUE in a transaction** (V; RN12, RN17, the ALTER TYPE pages for 11, 12 and 19). 11 refuses ADD VALUE
   in a transaction block. 12-19 accept it, but using the new value before commit fails. 17-19 also allow that use
   when the type was created in the same transaction. A migration tool that wraps a file in one transaction fails
   if the file adds a value and then writes it (backfill, default). A migration that creates and extends a type in
   one file passes on 17 and fails on 16. MG701 is syntax-only, so a sandbox on 17 with production on 16 raises only
   the MG806 note.
2. **The default kind of generated column** (V; RN18, CREATE TABLE 17/18/19, ddl-generated-columns 19). 12-17 require
   `STORED`. 18-19 accept it without a keyword and make the column virtual: no rewrite, but no user-defined functions
   or types, no partition key, and only stored columns can be published. The same text is a syntax error on 17 and a
   virtual column on 18. Dropping `STORED` from a column over a user-defined function fails on 18.
3. **NOT NULL becomes a constraint** (V; RN18 Constraints, AT18, CREATE TABLE 18 grammar). From 18: named
   `pg_constraint` rows; `ADD CONSTRAINT n NOT NULL col [NOT VALID]`, then `VALIDATE` (SHARE UPDATE EXCLUSIVE), is the
   new lock-friendly path, and a syntax error on 17; `[NO] INHERIT`; `DROP CONSTRAINT <name>`. Name collisions are
   confirmed for pg_upgrade (V, [BUG #19393](https://www.postgresql.org/message-id/19393-6a82427485a744cf%40postgresql.org),
   reported on 18.1, pattern `{table}_{column}_not_null`; fix committed for "stable", commitfest 6495). The same
   collision for a *migration* adding `CHECK` named `users_email_not_null` on 18 is **R/U**: inferred, not run.
4. **SQLite version-gated ALTER** (V). RENAME COLUMN needs 3.25.0, DROP COLUMN 3.35.0, ADD COLUMN's CHECK against
   existing rows 3.37.0, and ALTER COLUMN SET/DROP NOT NULL and ADD/DROP CONSTRAINT CHECK 3.53.0. This Mac's
   `sqlite3` is 3.51.0, so the 3.53 forms cannot run in migate's local SQLite sandbox at all. ORMs are starting to
   emit them (R: Django ticket #37068, "Avoid table rebuild on SQLite 3.53.0+", seen in search results, not read).
   Below 3.37.0, an ADD COLUMN with a CHECK succeeds and leaves violating rows. MG805 covers a writer newer than the
   reader. Nothing covers a production SQLite *older* than the sandbox's (MG701 is described as engine version via
   target_version: U whether it handles SQLite versions).
5. **SQLite RENAME rewrites FK references since 3.26.0** (V; SQ-AT §2 and §8). The "rename old, create new, copy,
   drop old" rebuild now points the children's FKs at the old table. Then the DROP, with FKs on, cascades or fails. Same
   family: `PRAGMA foreign_keys=OFF` inside BEGIN does nothing (V), so a tool-wrapped 12-step rebuild still cascades.
   MG104 covers the drop-and-rename shape.
6. **Constrained-domain column add rewrites, in 19 too** (V; AT19 Notes; commit and revert). Not version-dependent
   in 15-19 after all, but easy to get wrong: 19's development branch had a fast default for it for three months.
7. **PUBLIC lost CREATE on `public`** (V; RN15 Migration). This applies to new clusters and new databases;
   pg_upgrade and dump/restore keep the old grant. A fresh 15+ sandbox refuses `CREATE TABLE` from a non-owner role
   that an upgraded production database allows. The difference is in the sandbox, not in the migration.
8. **Safe search_path during maintenance** (V; RN17 Migration). CREATE INDEX, REINDEX, CLUSTER, REFRESH MATERIALIZED
   VIEW, ANALYZE and VACUUM run functions with a safe search_path from 17. An expression index over a function that
   calls something unqualified builds on 16 and fails on 17 (R/U: not run).
9. **Partitioning.** ATTACH's lock on the parent dropped to SHARE UPDATE EXCLUSIVE in 12 (V). DETACH CONCURRENTLY came
   in 14 (V). 19 no longer leaves the bound CHECK after DETACH CONCURRENTLY, so a detach-then-reattach cycle scans
   again on 19 (V). 18 refuses SET [UN]LOGGED on a partitioned table, which was a no-op before (V; on 15-17 MG215
   would warn about a change that did nothing). 18 allows NOT VALID FKs on partitioned tables (V). CREATE INDEX
   CONCURRENTLY on a partitioned table fails on every version (V). 16 requires parent and child columns to have the
   same generation status (RN16, V). MERGE/SPLIT PARTITION is not in 19 (V).
10. **Constraint enforceability** (V; RN18, RN19, AT19). NOT ENFORCED came in 18 for CHECK and FK, and
    `ALTER CONSTRAINT ... ENFORCED` on a CHECK in 19 (it scans). U: whether migate's schema model distinguishes an
    unenforced CHECK from an enforced one.
11. **SET EXPRESSION** (V). New in 17 (stored: rewrite); 18 adds virtual columns (no rewrite); 19 allows it on a
    virtual column with a CHECK (scan).
12. **REPACK** (V, 19). New command, ACCESS EXCLUSIVE, rewrite; CONCURRENTLY holds it only for the swap. VACUUM FULL
    and CLUSTER remain as deprecated forms.
13. **Smaller items, V:** 11 enforces unique constraint names (RN11); 15 added UNIQUE NULLS NOT DISTINCT and 16 forbids
    it for primary keys (RN15, RN16); 18 requires deterministic or identical nondeterministic collations for PK/FK pairs
    (RN18); 18 reports RESTRICT FK violations as SQLSTATE 23001 instead of 23503, which breaks an old app that matches
    the code (RN18 Migration); 19 doubles the default `max_locks_per_transaction` to 128 and says lock sizing changed,
    so old settings "must now be doubled" (RN19 Migration). That last one matters for a migration touching many
    partitions in one transaction (R: my inference).
14. **Fast defaults** (V, RN11) and **timestamp→timestamptz in UTC** (V, RN12) hold for every version migate supports
    (15-19), and the corpus already has both.

## 3. Candidate corpus situations

The shape is situations.json's, with two proposed keys. `pg_versions` gives where the stated verdict holds;
`by_version` gives what differs on other versions, since the corpus has no version axis today. `sources` cites the
engine docs instead of a tool's test. `expect` names the existing rules that should count as flagging it. Where none
fits, the note says so. Two candidates rest on an inference and are marked "unverified, calibrate first":
`pg18-check-named-like-auto-not-null` and `pg17-expression-index-search-path`. `sqlite-rebuild-rename-old-first`'s
outcome is likewise derived from the docs.

Base schema and seed: the corpus's own users/orders (`B0`, `S0` in `scripts/candidates.py`), with `events`
partitioned by range where needed. The SQLite cases use a small users/orders pair with `ON DELETE CASCADE`, because
the corpus's `run.py` applies SQLite files with `PRAGMA foreign_keys=ON` and no wrapping transaction. That is why the
inside-BEGIN case spells its BEGIN out.

Candidates that add a rule's first coverage, or a case no rule measures yet:
- `pg17-enum-created-and-extended-same-transaction`: a behavioural version difference that is not syntax, so MG701
  cannot see it.
- `pg18-set-unlogged-partitioned`: MG215 likely false-positive on 15-17.
- `detach-concurrently-then-reattach`: whether MG216's "with a matching CHECK" note depends on a CHECK the detach
  itself left behind.
- `attach-partition-*`: the corpus has no ATTACH.
- `add-column-constrained-domain`, `add-identity-column`: rewrites MG412 should see.
- `pg19-check-not-enforced-then-enforced`: whether the schema model sees enforceability.
- All the SQLite rebuild cases: the corpus has 4 SQLite situations and no rebuild.

```json
[
 {
  "id": "pg18-generated-no-keyword",
  "title": "Add a generated column with neither STORED nor VIRTUAL",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column lname text generated always as (lower(name));",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG208",
   "MG701",
   "MG803"
  ],
  "note": "Same text, two meanings: an author on 18 who drops the keyword ships a statement 17 rejects.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Utility Commands: virtual generated columns, the default)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-createtable.html (GENERATED ALWAYS AS)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/17/sql-createtable.html (The keyword STORED is required)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {
   "15-17": "syntax error: STORED is required (MG803 in the sandbox, MG701 with target_version)",
   "18-19": "a virtual column, no rewrite (MG208 as a note)"
  }
 },
 {
  "id": "pg18-virtual-generated-user-function",
  "title": "Virtual generated column over a user-defined function",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function norm(t text) returns text immutable language sql as 'select lower(t)';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column n text generated always as (norm(name)) virtual;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "Pair with the STORED form as the passing control.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/ddl-generated-columns.html (restrictions: virtual columns and user-defined functions)",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {
   "15-17": "syntax error (no VIRTUAL)",
   "18-19": "error: a virtual column may use only built-in functions and types",
   "15-19 with STORED": "works, rewrites the table (MG208, MG412)"
  }
 },
 {
  "id": "enum-add-value-used-same-transaction",
  "title": "Add an enum value and use it in the same transaction",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate type mood as enum ('sad', 'ok', 'happy');\nalter table users add column mood mood;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "begin;\nalter type mood add value 'ecstatic';\nupdate users set mood = 'ecstatic' where id = 1;\ncommit;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803",
   "MG605"
  ],
  "note": "What every migration tool that wraps a file in one transaction meets. The begin/commit stands in for the tool's transaction.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertype.html (Notes: cannot be used until after the transaction has been committed)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/11/sql-altertype.html (Notes: cannot be executed inside a transaction block)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/12.0/ (Allow enumerated values to be added more flexibly)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {
   "11": "ADD VALUE itself is refused in a transaction block",
   "12-19": "ADD VALUE runs; using the new value before commit fails"
  }
 },
 {
  "id": "pg17-enum-created-and-extended-same-transaction",
  "title": "Create an enum, extend it and use the new value in one transaction",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "begin;\ncreate type tier as enum ('free');\nalter type tier add value 'pro';\nalter table users add column tier tier default 'pro';\ncommit;",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "Not syntax, so MG701 cannot see it: with the sandbox on 17 and production on 16 only MG806 is raised. A gap candidate.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/17.0/ (Allow the use of an ENUM added via ALTER TYPE if the type was created in the same transaction)",
    ""
   ]
  ],
  "pg_versions": "17-19",
  "by_version": {
   "15-16": "fails: the value added in this transaction cannot be used",
   "17-19": "works"
  }
 },
 {
  "id": "pg18-check-named-like-auto-not-null",
  "title": "Add a CHECK whose name is the one 18 gives the column's NOT NULL",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add constraint users_email_not_null check (email is not null);",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "U: inferred from NOT NULL being stored in pg_constraint with names (18), unique constraint names per table (11), and BUG #19393's name pattern. Squawk's set-not-null recipe often names its helper check this way.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Store column NOT NULL specifications in pg_constraint)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/11.0/ (Fully enforce uniqueness of table and domain constraint names)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/message-id/19393-6a82427485a744cf%40postgresql.org",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {
   "15-17": "works (MG301 for the new check)",
   "18-19": "expected to fail: the name is taken by the NOT NULL constraint (unverified, calibrate first)"
  }
 },
 {
  "id": "pg18-not-null-not-valid-then-validate",
  "title": "Add NOT NULL as NOT VALID, backfill, validate (the 18 way)",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into users (email) values ('c@x');\n",
  "change": "alter table users add constraint users_name_nn not null name not valid;\nupdate users set name = 'x' where name is null;\nalter table users validate constraint users_name_nn;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG204",
   "MG701"
  ],
  "note": "Lock-safe on 18+, still breaking for an old app writing NULL (MG204). Compare set-not-null-via-check, the pre-18 recipe.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (ADD table_constraint NOT VALID; VALIDATE CONSTRAINT acquires SHARE UPDATE EXCLUSIVE)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/17/sql-createtable.html (table_constraint has no NOT NULL)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Allow ALTER TABLE to set the NOT VALID attribute of NOT NULL constraints)",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {
   "15-17": "syntax error: NOT NULL is not a table constraint before 18",
   "18-19": "no scan while adding; VALIDATE takes SHARE UPDATE EXCLUSIVE and scans"
  }
 },
 {
  "id": "pg19-check-not-enforced-then-enforced",
  "title": "Add a CHECK as NOT ENFORCED, then enforce it",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add constraint price_pos check (price > 0) not enforced;\nalter table users alter constraint price_pos enforced;",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG301"
  ],
  "note": "Does migate see a NOT ENFORCED check as a constraint at all? MG301 on the second statement is the question.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Allow CHECK and foreign key constraints to be specified as NOT ENFORCED)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/19.0/ (Allow ALTER TABLE ALTER CONSTRAINT ... [NOT] ENFORCED for CHECK constraints)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (ALTER CONSTRAINT)",
    ""
   ]
  ],
  "pg_versions": "19",
  "by_version": {
   "15-17": "syntax error (NOT ENFORCED)",
   "18": "ADD works; ALTER CONSTRAINT ... ENFORCED on a CHECK is refused",
   "19": "ENFORCED verifies existing rows (a scan; lock level not documented)"
  }
 },
 {
  "id": "attach-partition-scan",
  "title": "Attach a populated table as a partition, no matching CHECK",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\ncreate table events_2026 (id int, at date not null);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\ninsert into events_2026 values (2,'2026-03-01');\n",
  "change": "alter table events attach partition events_2026 for values from ('2026-01-01') to ('2027-01-01');",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG216",
   "MG411"
  ],
  "note": "The corpus has no ATTACH at all.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (ATTACH PARTITION)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/12.0/ (ALTER TABLE ATTACH PARTITION is now performed with reduced locking requirements)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {
   "11": "ACCESS EXCLUSIVE on the parent",
   "12-19": "SHARE UPDATE EXCLUSIVE on the parent, ACCESS EXCLUSIVE on the attached table, full scan"
  }
 },
 {
  "id": "attach-partition-with-check",
  "title": "Attach after adding a CHECK that matches the bound",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\ncreate table events_2026 (id int, at date not null);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\ninsert into events_2026 values (2,'2026-03-01');\n",
  "change": "alter table events_2026 add constraint events_2026_bound check (at >= '2026-01-01' and at < '2027-01-01');\nalter table events attach partition events_2026 for values from ('2026-01-01') to ('2027-01-01');",
  "verdict": "safe",
  "axis": "",
  "expect": [
   "MG216"
  ],
  "note": "Expect MG216 as a note; the ADD CHECK still scans events_2026 under ACCESS EXCLUSIVE (use NOT VALID + VALIDATE in production).",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (ATTACH PARTITION: avoid this scan by adding a valid CHECK constraint)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {}
 },
 {
  "id": "detach-concurrently-then-reattach",
  "title": "Detach a range partition concurrently and attach it back",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\n",
  "change": "alter table events detach partition events_2025 concurrently;\nalter table events attach partition events_2025 for values from ('2025-01-01') to ('2026-01-01');",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG216",
   "MG411"
  ],
  "note": "Hash partitions lost the added CHECK in the minor releases after 2025-10-11 on 14-18 too (exact minor versions not checked).",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/18/sql-altertable.html (DETACH ... CONCURRENTLY: A CHECK constraint that duplicates the partition constraint is added)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (sentence removed)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/message-id/E1v7eN0-001Cak-2W%40gemulon.postgresql.org",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {
   "14-18": "the detach adds a CHECK matching the bound (range/list), so the re-attach skips its scan",
   "19": "no CHECK is added, the re-attach scans"
  }
 },
 {
  "id": "pg18-set-unlogged-partitioned",
  "title": "SET UNLOGGED on a partitioned table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\n",
  "change": "alter table events set unlogged;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "R for the exact error text.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Disallow unlogged partitioned tables)",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {
   "15-17": "a no-op: nothing changes (MG215 would be a false alarm)",
   "18-19": "refused"
  }
 },
 {
  "id": "add-column-constrained-domain",
  "title": "Add a column of a domain with a CHECK, constant default",
  "engine": "pg",
  "before": "create domain posint as int check (value > 0);\ncreate table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table orders add column qty posint default 1;",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG412",
   "MG411"
  ],
  "note": "Rewrites although the default is a constant. A fast default for this was committed on 2026-03-12 and reverted on 2026-06-08, so 19.0 still rewrites.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (Notes: a column with a domain data type that has constraints)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/message-id/E1w0oAp-003fmX-2Z%40gemulon.postgresql.org",
    ""
   ],
   [
    "engine docs",
    "https://github.com/postgres/postgres/commit/a0354e29c41a",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {}
 },
 {
  "id": "add-identity-column",
  "title": "Add an identity column to a populated table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users add column seq bigint generated always as identity;",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG208",
   "MG412",
   "MG411"
  ],
  "note": "The corpus has add-serial-column and alter-identity (an existing column), not this.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (Notes: an identity column will cause the entire table and its indexes to be rewritten)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {}
 },
 {
  "id": "pg18-set-expression-virtual",
  "title": "Change a virtual generated column's expression",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add column lname text generated always as (lower(name)) virtual;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users alter column lname set expression as (upper(name));",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG208"
  ],
  "note": "No rewrite (MG208 as a note); the old app reads different values.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (SET EXPRESSION AS)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/17.0/ (Allow ALTER TABLE to change a column's generation expression)",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {}
 },
 {
  "id": "pg19-set-expression-virtual-with-check",
  "title": "Change a virtual column's expression when a CHECK uses it",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\nalter table users add column lname text generated always as (lower(name)) virtual check (lname <> '');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "alter table users alter column lname set expression as (upper(name));",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG208"
  ],
  "note": "",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/19.0/ (Allow ALTER TABLE ... COLUMN SET EXPRESSION to succeed on virtual columns with CHECK constraints)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-altertable.html (SET EXPRESSION AS)",
    ""
   ]
  ],
  "pg_versions": "19",
  "by_version": {
   "18": "refused",
   "19": "allowed; scans the table to check the constraint"
  }
 },
 {
  "id": "pg17-expression-index-search-path",
  "title": "Expression index over a SQL function calling an unqualified function",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate function my_lower(t text) returns text immutable language sql as 'select lower(t)';\ncreate function norm_email(t text) returns text immutable language sql as 'select my_lower(t)';\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "create index users_email_norm on users (norm_email(email));",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "U for the exact outcome (SQL-function inlining could change it): calibrate on 16 and 17 first. Fix: SET search_path on the function.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/17.0/ (Change functions to use a safe search_path during maintenance operations)",
    ""
   ]
  ],
  "pg_versions": "17-19",
  "by_version": {
   "15-16": "works",
   "17-19": "expected to fail: maintenance operations run with a safe search_path, so my_lower is not found (unverified)"
  }
 },
 {
  "id": "pg15-public-schema-non-owner",
  "title": "A non-owner role creates a table in public",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate role app_migrator;\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "set role app_migrator;\ncreate table audit (id int);",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "A sandbox-versus-production divergence: a fresh 15+ sandbox fails where an upgraded production database passes. Mostly a note for how migate builds its sandbox.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/15.0/ (Remove PUBLIC creation permission on the public schema)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {
   "14 and clusters upgraded from 14": "works: PUBLIC keeps CREATE on public",
   "15-19 new databases": "permission denied"
  }
 },
 {
  "id": "pg18-fk-not-valid-partitioned",
  "title": "NOT VALID foreign key on a partitioned table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\n",
  "change": "alter table events add constraint events_user_fk foreign key (id) references users(id) not valid;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG303"
  ],
  "note": "",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/18.0/ (Allow NOT VALID foreign key constraints on partitioned tables)",
    ""
   ]
  ],
  "pg_versions": "18-19",
  "by_version": {
   "15-17": "refused",
   "18-19": "allowed"
  }
 },
 {
  "id": "create-index-concurrently-partitioned",
  "title": "CREATE INDEX CONCURRENTLY on a partitioned table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\ncreate table events (id int, at date not null) partition by range (at);\ncreate table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\ninsert into events values (1,'2025-06-01');\n",
  "change": "create index concurrently events_at on events (at);",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "Pair: create index events_at on only events (at); create index concurrently events_2025_at on events_2025 (at); alter index events_at attach partition events_2025_at; (safe).",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-createindex.html (Concurrent builds for indexes on partitioned tables are currently not supported)",
    ""
   ]
  ],
  "pg_versions": "15-19",
  "by_version": {}
 },
 {
  "id": "pg19-repack",
  "title": "REPACK a table",
  "engine": "pg",
  "before": "create table users (id serial primary key, email text not null, name text, legacy text, country varchar(20),\n  description text, credit_score numeric(10,5), deleted_at timestamp, price int, ip inet, nice boolean);\ncreate table orders (id serial primary key, user_id int references users(id), total int);\n",
  "seed": "insert into users (email,name,legacy,country,description,credit_score,deleted_at,price,ip,nice) values\n ('a@x','Ann','l1','TN','alpha',1.5,'2026-01-01 12:00',10,'10.0.0.1',true),\n ('b@x','Bob','l2','FR','beta',2.25,'2026-02-01 13:30',20,'10.0.0.2',false);\ninsert into orders (user_id,total) values (1,5),(2,7);\n",
  "change": "repack users;",
  "verdict": "unsafe",
  "axis": "L",
  "expect": [
   "MG412",
   "MG411"
  ],
  "note": "REPACK (CONCURRENTLY) holds ACCESS EXCLUSIVE only to swap files; whether the sandbox can run it (replication slots) is U.",
  "sources": [
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/sql-repack.html",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/19/explicit-locking.html (ACCESS EXCLUSIVE: REPACK)",
    ""
   ],
   [
    "engine docs",
    "https://www.postgresql.org/docs/release/19.0/ (Add REPACK command)",
    ""
   ]
  ],
  "pg_versions": "19",
  "by_version": {
   "15-18": "syntax error (use VACUUM FULL / CLUSTER)",
   "19": "ACCESS EXCLUSIVE, rewrite"
  }
 },
 {
  "id": "sqlite-rebuild-rename-old-first",
  "title": "SQLite: rebuild by renaming the old table first (the wrong order)",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users RENAME TO users_old;\nCREATE TABLE users (id integer primary key, email text NOT NULL DEFAULT '', name text, price int, legacy text);\nINSERT INTO users SELECT id, coalesce(email,''), name, price, legacy FROM users_old;\nDROP TABLE users_old;",
  "verdict": "unsafe",
  "axis": "D",
  "expect": [
   "MG104",
   "MG105"
  ],
  "note": "With legacy_alter_table=ON the old behaviour returns. Expected outcome inferred from the docs (R): calibrate.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (ALTER TABLE RENAME, compatibility note and table; section 8 Correct/Incorrect)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/foreignkeys.html (section 5: DROP TABLE performs an implicit DELETE)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.26.0",
  "by_version": {
   "< 3.26.0, foreign_keys off": "orders keeps REFERENCES users",
   ">= 3.26.0": "orders now REFERENCES users_old; the DROP cascades and deletes every order"
  }
 },
 {
  "id": "sqlite-rebuild-fk-off-outside-transaction",
  "title": "SQLite: 12-step rebuild with foreign_keys turned off first",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "PRAGMA foreign_keys=OFF;\nCREATE TABLE users_new (id integer primary key, email text NOT NULL DEFAULT '', name text, price int, legacy text);\nINSERT INTO users_new SELECT id, coalesce(email,''), name, price, legacy FROM users;\nDROP TABLE users;\nALTER TABLE users_new RENAME TO users;\nPRAGMA foreign_key_check;\nPRAGMA foreign_keys=ON;",
  "verdict": "safe",
  "axis": "",
  "expect": [],
  "note": "The passing control for the next one.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (section 8, steps 1-12)",
    ""
   ]
  ],
  "pg_versions": "sqlite all",
  "by_version": {}
 },
 {
  "id": "sqlite-rebuild-fk-off-inside-transaction",
  "title": "SQLite: the same rebuild, but foreign_keys=OFF issued inside BEGIN",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "BEGIN;\nPRAGMA foreign_keys=OFF;\nCREATE TABLE users_new (id integer primary key, email text NOT NULL DEFAULT '', name text, price int, legacy text);\nINSERT INTO users_new SELECT id, coalesce(email,''), name, price, legacy FROM users;\nDROP TABLE users;\nALTER TABLE users_new RENAME TO users;\nCOMMIT;",
  "verdict": "unsafe",
  "axis": "D",
  "expect": [
   "MG104",
   "MG105"
  ],
  "note": "The pragma is a no-op inside a transaction, so the DROP cascades: every order is deleted. What a tool that wraps each file in a transaction does.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/pragma.html#pragma_foreign_keys (a no-op within a transaction)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/foreignkeys.html (section 5)",
    ""
   ]
  ],
  "pg_versions": "sqlite all",
  "by_version": {}
 },
 {
  "id": "sqlite-drop-column",
  "title": "SQLite: drop a column",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users DROP COLUMN legacy;",
  "verdict": "unsafe",
  "axis": "BD",
  "expect": [
   "MG201",
   "MG212"
  ],
  "note": "Rewrites the table's content.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (5. ALTER TABLE DROP COLUMN)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/changes.html (3.35.0)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.35.0",
  "by_version": {
   "< 3.35.0": "syntax error"
  }
 },
 {
  "id": "sqlite-drop-indexed-column",
  "title": "SQLite: drop an indexed column",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\nCREATE INDEX users_email ON users(email);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users DROP COLUMN email;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "Refused: the column is indexed. The 12-step rebuild is the way.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (5. possible reasons DROP COLUMN fails)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.35.0",
  "by_version": {}
 },
 {
  "id": "sqlite-add-check-column-rows-violate",
  "title": "SQLite: add a column whose CHECK its default violates",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users ADD COLUMN score int DEFAULT 0 CHECK (score > 0);",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (4. ALTER TABLE ADD COLUMN)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/changes.html (3.37.0 item 2)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.37.0",
  "by_version": {
   "< 3.37.0": "succeeds, leaving rows that violate the CHECK",
   ">= 3.37.0": "fails"
  }
 },
 {
  "id": "sqlite-353-set-not-null",
  "title": "SQLite: ALTER COLUMN SET NOT NULL with a NULL present",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users ALTER COLUMN name SET NOT NULL;",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG204",
   "MG803"
  ],
  "note": "Without the NULL row it should be MG204 alone.",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (6. ALTER TABLE ALTER COLUMN)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/changes.html (3.53.0 item 3a)",
    ""
   ],
   [
    "engine docs",
    "https://sqlite.org/src/raw?filename=test/altercons.test&ci=version-3.53.0 (test 5.2.1)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.53.0",
  "by_version": {
   "< 3.53.0": "syntax error (this Mac's sqlite3 is 3.51.0)",
   ">= 3.53.0": "constraint failed (row 2 has a NULL name)"
  }
 },
 {
  "id": "sqlite-353-add-check",
  "title": "SQLite: ADD CONSTRAINT ... CHECK on an existing table",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users ADD CONSTRAINT price_pos CHECK (price > 0);",
  "verdict": "unsafe",
  "axis": "BF",
  "expect": [
   "MG301"
  ],
  "note": "",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (syntax diagram)",
    ""
   ],
   [
    "engine docs",
    "https://sqlite.org/src/raw?filename=test/altercons.test&ci=version-3.53.0 (tests 6.x)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.53.0",
  "by_version": {
   "< 3.53.0": "syntax error",
   ">= 3.53.0": "checked against existing rows"
  }
 },
 {
  "id": "sqlite-353-drop-not-null",
  "title": "SQLite: ALTER COLUMN DROP NOT NULL",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text NOT NULL);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x');\n",
  "change": "ALTER TABLE users ALTER COLUMN email DROP NOT NULL;",
  "verdict": "unsafe",
  "axis": "B",
  "expect": [
   "MG219"
  ],
  "note": "",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (6. ALTER TABLE ALTER COLUMN)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.53.0",
  "by_version": {
   "< 3.53.0": "syntax error"
  }
 },
 {
  "id": "sqlite-add-stored-generated",
  "title": "SQLite: add a STORED generated column",
  "engine": "sqlite",
  "before": "CREATE TABLE users (id integer primary key, email text, name text, price int, legacy text);\nCREATE TABLE orders (id integer primary key, user_id int REFERENCES users(id) ON DELETE CASCADE, total int);\n",
  "seed": "INSERT INTO users VALUES (1,'a@x','Ann',10,'l1'),(2,'b@x',NULL,20,'l2');\nINSERT INTO orders VALUES (1,1,5),(2,2,7);\n",
  "change": "ALTER TABLE users ADD COLUMN lname text GENERATED ALWAYS AS (lower(name)) STORED;",
  "verdict": "unsafe",
  "axis": "F",
  "expect": [
   "MG803"
  ],
  "note": "Refused on every version; the VIRTUAL form is allowed (MG208, no rewrite).",
  "sources": [
   [
    "engine docs",
    "https://www.sqlite.org/gencol.html (2.1 and limitation 7)",
    ""
   ],
   [
    "engine docs",
    "https://www.sqlite.org/lang_altertable.html (4. restrictions)",
    ""
   ]
  ],
  "pg_versions": "sqlite >= 3.31.0",
  "by_version": {}
 }
]
```

## 4. What I could not verify

- The lock level of `ALTER TYPE ... ADD VALUE`, and whether `ALTER CONSTRAINT ... ENFORCED` (19) has its own lock
  level: neither page says (U).
- Whether `SET LOGGED/UNLOGGED` rewrites the table: the 19 page does not say it (R from migate's own MG215 text).
- Whether 15-17 rewrote for added stored-generated or identity columns: their pages do not list them (U; 18 and 19 do).
- `DROP EXPRESSION` on a virtual column (U).
- Which minor releases of 14-18 carry the hash-only DETACH CONCURRENTLY fix (U; the commit is from 2025-10-11).
- A migration-time `*_not_null` name collision on 18 (R/U: inferred from V facts and a pg_upgrade bug report, not run).
- The PG 17 search_path failure for an expression index over nested SQL functions (R/U: the behaviour change is V,
  the exact failure of that SQL is not).
- Whether REPACK CONCURRENTLY can run in migate's sandbox (it uses replication slots: `max_repack_replication_slots`,
  RN19) (U).
- SQLite's locking model: not read in this pass (R).
- Whether MG701 covers SQLite versions (U: the catalogue's text names only target_version).
- Nothing here was executed on PostgreSQL or SQLite. Every candidate's verdict comes from the docs and is uncalibrated
  until the corpus runs it on the versions in `pg_versions`/`by_version`.
