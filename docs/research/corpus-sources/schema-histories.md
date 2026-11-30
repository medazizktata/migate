# Real schema histories and migration folders: a false-positive corpus for migate

Written 2026-11-30. Medium: datasets of real schema histories and real migration files.

**Labels.** **V**: I read the primary source myself (raw file, API response, or a run I did). **V\***: primary
source, but read through a summarising page fetch, so the wording is a summary with quotes and was not checked line
by line. **R**: relayed from a secondary source or a search snippet. **U**: unknown or not checked.
Sizes from the GitHub API `size` field are in KB, the API's unit.

**What I ran (V).** I fetched only the migration folders (sparse, blob-filtered clones of a single folder) from 9
repositories. I counted statement shapes with a regex scanner (`scripts/shapes.py`), and replayed four of the folders
in order on a throwaway PostgreSQL 18.6 (`scripts/replay.sh`). I built 17 candidate situations and checked that each
applies, then checked their behavioural claims (`scripts/schema_hist_candidates.py`, `scripts/probe_candidates.py`).
The scripts stayed in a scratch folder; the candidates are in `candidates/schema-histories.json`. **I did not run migate on any of
this**, so no alarm count below is measured.

---

## 1. Sources

### Ranked by usefulness for a false-positive (FP) run

An FP needs ground truth: a change that shipped *while the old code was still running*, without breaking it. So the
ranking favours projects that **state in writing** that migrations must stay compatible with the previous release, and
whose migrations are plain PostgreSQL that `psql` can replay.

| # | Source | Engine / format | Size (counted) | Licence | Written compatibility promise | Use |
|---|---|---|---|---|---|---|
| 1 | Mattermost `server/channels/db/migrations/postgres` | PG, plain `.up.sql`/`.down.sql` | 242 up files, 613 statements; replays 242/242 | AGPL-3.0 or commercial, with exceptions | yes: "backwards compatible until the last ESR" | **first FP run** |
| 2 | Synapse `synapse/storage/schema/main/delta` | PG + SQLite, `.sql`, `.sql.postgres`, `.py` | 80 version dirs, 341 `.sql`, 54 `.sql.postgres`, 34 `.py` | AGPL-3.0 (element-hq); Apache-2.0 (archived matrix-org) | yes, machine-readable: `SCHEMA_COMPAT_VERSION` | second FP run, labelled pairs |
| 3 | GitLab `db/migrate` + `db/post_migrate` | PG, Rails | 721 + 784 entries (squashed) | MIT outside `ee/`, `jh/`, `doc/` | yes: pre-deploy vs post-deploy split | shapes, Rails reference rule |
| 4 | Cal.diy (ex Cal.com) Prisma migrations | PG, `migration.sql` | 595 files, 1,864 statements; replays 595/595 | MIT since 2026-04-15; earlier commits mixed | none found (U) | shapes; FP run with weak labels |
| 5 | Documenso Prisma migrations | PG, `migration.sql` | 171 files, 806 statements; replays 171/171 | AGPL-3.0 | none found (U) | shapes |
| 6 | Lemmy diesel migrations | PG, `up.sql`/`down.sql` | 349 dirs, 2,686 statements; replays 348/349 | AGPL-3.0 | none found (U) | shapes; "tolerated breakage" class |
| 7 | Sentry Django migrations | PG, Django | 154 files (squashed) | FSL-1.1-Apache-2.0 | yes (V\*), plus its own safe-migration operations | shapes; Django FP run later |
| 8 | Mastodon / Discourse `db/post_migrate` | PG, Rails | 82 / 40 post-deploy files (553 / 1,796 in `db/migrate`) | AGPL-3.0 / GPL-2.0 | post-deploy split | shapes; Rails reference rule |
| 9 | DAINTINESS Schema_Evolution_Datasets (Ioannina) | mostly MySQL DDL snapshots | 195 projects, 2,796 schema versions | no licence file | n/a | change-frequency prior; not migrations |
| 10 | Qiu/Li/Su FSE 2013 data | mostly MySQL DDL snapshots (PHP apps) | 10 apps, 2,734 versions | none stated | n/a | prior; MySQL only |
| 11 | MediaWiki `sql/postgres/patch-*.sql` | PG patches | 40 patches, 117 statements | GPL-2.0-or-later | Wikimedia policy (production runs MariaDB) | small; shapes |
| 12 | Curino's Schema Evolution Benchmark (MediaWiki, 171 versions) | MySQL DDL | site offline, Wayback only | none found | n/a | historical |
| 13 | Zulip `zerver/migrations` | PG, Django | 796 entries | Apache-2.0 | not checked (U) | Django later |
| 14 | The Stack (BigCode) SQL subset | single files, no history | 4.3 GB parquet (dedup) | "other": per-file original licences plus terms | n/a | **skipped: login wall** |
| 15 | GitHub on BigQuery `github_repos` | file contents, commits | ~3 TB (R) | per-repo | n/a | **skipped: account and billing wall** |
| 16 | Software Heritage | archive API; graph export | 16 to 33 TiB per export | Ethical Charter + bulk-access terms | n/a | per-file API fallback only |

Licences in this table are for the *source code* the files sit in. A fixture that copies a migration copies code under
that licence. This is why section 3 rewrites every shape on migate's own schema rather than copying any file.

### 1.1 Mattermost: PostgreSQL migrations (rank 1)

- URL: https://github.com/mattermost/mattermost, folder `server/channels/db/migrations/postgres` (fetched at `cec85ac`,
  2026-11-29). **V**
- Contents: 242 `.up.sql` files numbered `000001` to `000244` (for example `000001_create_teams.up.sql`), each with a
  `.down.sql` file. There is a `migrations.list` index. 44 files carry `-- morph:nontransactional`. **V**
- Shapes (per-file counts, `shapes.py`) **V**:
  - 40 `CREATE INDEX CONCURRENTLY`;
  - 47 files with a `DO $$` block;
  - 203 files with `IF [NOT] EXISTS` guards;
  - 25 files that test `information_schema.columns` before an `ALTER`;
  - 10 `ALTER TYPE ... ADD VALUE`;
  - 7 `TYPE ... USING`, including `text -> jsonb USING col::jsonb` in `000058`, `000059`, `000062` and `000066`;
  - autovacuum tuning in `000111_update_vacuuming.up.sql`.
- Policy, from `server/channels/db/migrations/README.md` **V**:
  - "Schema migrations must **ALWAYS** be backwards compatible until the last ESR."
  - It also bans `CREATE INDEX` without `CONCURRENTLY`, a full-table `UPDATE`, and `ADD FOREIGN KEY` without `NOT VALID`.
  - It gives the two-step recipe for a unique constraint: `CREATE UNIQUE INDEX CONCURRENTLY`, then `ADD UNIQUE USING
    INDEX`.
- Licence, from `LICENSE.txt` **V**:
  - source is under "GNU AGPL v3.0, subject to the exceptions outlined in this policy", or a commercial licence;
  - compiled versions are under MIT;
  - the GitHub API reports `NOASSERTION`.
- Download: repository 1,428,376 KB per the API. The single-folder sparse fetch took 5.1 MB on disk. **V**
- Replay **V**: all 242 up files, in name order, with `psql -v ON_ERROR_STOP=1 -f` (no wrapping transaction): 242
  applied, 0 failed.
- Use: the best first FP run. The files are plain SQL, so `run.py`'s psql apply loop works unchanged. The written
  policy turns "migate alarmed" into a checkable claim: alarms between releases inside one ESR window are FP candidates.
  The file names already match `wrangler-d1`'s `migrations/<digits>_<name>.sql` pattern (V, from
  `crates/migrators/migrators/wrangler-d1.toml`). The `.down.sql` files would match too and must be left out.

### 1.2 Synapse: schema deltas with a compatibility version (rank 2)

- URL: https://github.com/element-hq/synapse, folder `synapse/storage/schema/main/delta/<version>/` (fetched at
  `850d8c6`, 2026-11-27). The archived fork, https://github.com/matrix-org/synapse, is Apache-2.0. **V**
- Contents **V**:
  - 80 version directories, holding 341 `.sql`, 54 `.sql.postgres` and 34 `.py` deltas;
  - full schema snapshots in `full_schemas/` (only `72` is present now);
  - delta 16 removes duplicate rows (`16/remove_duplicates.sql`) and then adds unique constraints
    (`16/unique_constraints.sql`);
  - `18/server_keys_bigger_ints.sql` rebuilds a table by copying it and renaming the copy (`INSERT INTO new_...`,
    `DROP TABLE`, `RENAME TO`).
- Ground truth, from `synapse/storage/schema/__init__.py` **V**:
  - `SCHEMA_VERSION = 96`, `SCHEMA_COMPAT_VERSION = 84`;
  - the docstring reads "Limit on how far the synapse codebase can be rolled back without breaking db compat";
  - Synapse refuses to start when the stored compat version is greater than its `SCHEMA_VERSION`.
- Docs (https://element-hq.github.io/synapse/develop/development/database_schema.html) **V\***:
  - the aim is to "maintain compatibility with at least one or two previous releases";
  - dropping a column waits a release, because otherwise it "would break a rollback to the previous version";
  - a breaking change bumps `SCHEMA_COMPAT_VERSION`.
- Licence **V**:
  - AGPL-3.0, per the API and the file headers;
  - headers note "Originally licensed under the Apache License, Version 2.0" with New Vector modifications.
- Download: repository 663,159 KB. The delta folder alone took 2.7 MB. **V**
- Use: the strongest *labelled* FP set. The labelling rule is mine, not Synapse's (it is derived from the policy):
  - a delta in schema version *v* that leaves the compat version at or below the previous release's `SCHEMA_VERSION`
    is promised compatible with the previous release;
  - an alarm on such a delta is an FP candidate;
  - a delta that bumped `SCHEMA_COMPAT_VERSION` is a labelled true positive.
- Costs:
  - the deltas run on top of `full_schemas/72`;
  - 34 deltas are Python and need Synapse's runner;
  - some indexes are built later by Python "background updates" that no SQL file holds. **V** for the file counts;
    **U** for how many deltas a pure-SQL replay would break.

### 1.3 GitLab: Rails, pre-deploy and post-deploy migrations (rank 3)

- URL: https://github.com/gitlabhq/gitlabhq (fetched `db/post_migrate` at `d7b9a61`, 2026-10-23). **V**
- Contents: `db/migrate` has 721 entries. The oldest is `20211202041233_init_schema.rb`, then they jump to 2026-03.
  `db/post_migrate` has 784 entries (783 `.rb`). `db/init_structure.sql` (2,820,694 bytes) and `db/structure.sql`
  (2,973,370 bytes) hold the full schema. **V** History before the squash exists only in git history.
- In the 783 post-deploy files **V**:
  - 563 call `disable_ddl_transaction!`;
  - 173 use concurrent index helpers;
  - 101 add or validate foreign keys concurrently;
  - 30 clean up a column rename or bigint conversion;
  - 194 queue or finalise batched background migrations.
- Policy, from `doc/development/database/post_deployment_migrations.md` **V**: post-deploy migrations "can optionally
  be executed after a deployment"; running them with the rest "would require downtime"; skip them with
  `SKIP_POST_DEPLOYMENT_MIGRATIONS`.
- Licence, from `LICENSE` **V**:
  - `doc/` is CC BY-SA 4.0;
  - `ee/` and `jh/` are under their own licences;
  - client-side JavaScript and everything else is MIT ("MIT Expat").
- Download: repository 2,975,186 KB. Do not clone it. The post-deploy folder alone took 19 MB. **V**
- **Finding for migate (V for the code; U for behaviour, not run):**
  - GitLab models declare dropped-to-be columns with `ignore_column :ci_id, remove_with: '19.4', remove_after:
    '2026-09-17'` (`app/models/project.rb:62-63`, `app/models/user.rb:47`);
  - the helper (`app/models/concerns/ignorable_columns.rb`) does `self.ignored_columns += columns.flatten`;
  - migate's `rails.toml` reference pattern is `ignored_columns.*\b{column}\b`, matched one line at a time
    (`crates/migrators/src/lib.rs:553`), in `mode = "unless"`. So a GitLab post-deploy `remove_column` of a properly
    ignored column finds no match, and the column reads as still used (`ColumnUse::UsedByDefault`).
  - By the same code, Mastodon's one-line `self.ignored_columns += %w(private_key)` (`app/models/account.rb:66`)
    matches, but a multi-line `ignored_columns = [ ... ]` array would not.
  - A systematic FP risk for MG212 on Rails apps that wrap `ignored_columns`. Worth one fixture.

### 1.4 Prisma apps: Cal.diy and Documenso (ranks 4, 5)

**Cal.diy**

- URL: https://github.com/calcom/cal.diy (`calcom/cal.com` redirects here), folder `packages/prisma/migrations`
  (fetched at `ae027bb`, 2026-11-13). **V**
- Contents: 595 `migration.sql` files, from `20210605225044_init` on. **V**
- Shapes **V**:
  - 43 files add enum values;
  - 3 swap an enum type to remove values (`ALTER TYPE x RENAME TO x_old`, `CREATE TYPE`, `ALTER COLUMN ... TYPE ...
    USING`, `DROP TYPE`), for example `20260305043434_remove_routing_forms`;
  - 23 files drop a foreign key and re-add it under the same name;
  - 6 do the same for a primary key, for example `20230216171757_host_user_id_event_type_id`, which drops `id` and
    makes `(userId, eventTypeId)` the key;
  - 5 files rename indexes (`20220305233635_rename_indexes`);
  - the foreign key `Membership_teamId_fkey` moves from `ON DELETE RESTRICT` (`20211217201940_upgrade_to_v3`) to
    `ON DELETE CASCADE` (`20220628190334_adds_missing_oncascades`).
- Licence **V**:
  - `LICENSE` is MIT since commit `ab21c7f805a0` (2026-04-15, "Cal.diy — community-driven MIT-licensed fork");
  - the `LICENSE` at `06695f41ee19` (2024-03-26) starts "Portions of this software are licensed as follows", with
    `packages/features/ee` under its own terms;
  - the exact terms of older revisions: **U**.
- Download: repository 1,161,986 KB; the folder took 4.8 MB. **V**
- Replay **V**: 595 applied, 0 failed.

**Documenso**

- URL: https://github.com/documenso/documenso, the same folder layout (fetched at `3cfdf7f`). **V**
- Contents: 171 files, 806 statements. **V**
- Licence: AGPL-3.0 (API). **V**
- Replay **V**: 171 applied, 0 failed.

**Use for both**

- These files are the most typical output of an ORM migration generator, so they are the best source of *frequent*
  shapes.
- An FP run on them is possible today: migate has a `prisma` migrator, or use flat SQL with psql.
- Neither project states a mixed-version policy (none found: **U**). An alarm there means "shipped", not "shipped
  while old code ran".

### 1.5 Lemmy: diesel migrations (rank 6)

- URL: https://github.com/LemmyNet/lemmy, folder `migrations/` (fetched at `1e2cbf9`, 2026-11-27). **V**
- Contents **V**:
  - 349 directories, each with `up.sql`, from 2019 to 2026-11-17;
  - 2,686 statements;
  - 194 `RENAME COLUMN` statements across 22 files;
  - 180 view statements;
  - 90 `CREATE OR REPLACE FUNCTION`;
  - `2023-08-02-174444_fix-timezones` sets `timezone = 'UTC'` inside the migration, then converts
    `timestamp -> timestamptz`.
- Licence: AGPL-3.0. **V**
- Download: repository 40,323 KB; the folder took 4.2 MB. **V**
- Replay **V**: 348 of 349 applied. The one failure, `2025-08-01-000017_forbid_diesel_cli`, needs diesel's own ledger
  table `__diesel_schema_migrations`. A fixture would create that table first.
- Use: a rich source of shapes. It is not an FP oracle: no compatibility policy was found (**U**), and renames that
  big look like a project that migrates with downtime. Alarms on Lemmy belong to a separate class, "breaking by
  migate's standard, tolerated by the project's deploy model". They are not FPs.

### 1.6 Sentry, Mastodon, Discourse, Zulip (ranks 7, 8, 13)

**Sentry** (https://github.com/getsentry/sentry)

- 154 entries in `src/sentry/migrations` (squashed). **V**
- Licence: FSL-1.1-Apache-2.0 (`LICENSE.md` heading "Functional Source License, Version 1.1, Apache 2.0 Future
  License"). **V**
- Its migration guide (https://develop.sentry.dev/backend/application-domains/database-migrations/) **V\***:
  - a column or table is removed in two deploys: `SafeRemoveField` / `SafeDeleteModel` with `MOVE_TO_PENDING`, then
    `DELETE`;
  - `is_post_deployment` migrations are run by hand;
  - "all statements must complete within 5 seconds";
  - `varchar(n)` to a larger `varchar`, `varchar` to `text`, and numeric precision up are listed as no-rewrite type
    changes;
  - "Even when no rewrite is needed, altering the type of a column that participates in an index can be unsafe";
  - use `db_default`, not `default`, or inserts fail mid-deploy.

**Mastodon and Discourse**

- `db/post_migrate`: Mastodon 82 files (AGPL-3.0), Discourse 40 files (GPL-2.0). **V**
- Discourse drops columns through `Migration::ColumnDropper.execute_drop` in 3 of its post-deploy files. **V**
- Its model-side ignore idiom: not checked (**U**).

**Zulip** (https://github.com/zulip/zulip)

- 796 entries in `zerver/migrations`; licence Apache-2.0. **V**
- Deploy policy: not checked (**U**).

### 1.7 DAINTINESS Schema_Evolution_Datasets, University of Ioannina (rank 9)

- URL: https://github.com/DAINTINESS-Group/Schema_Evolution_Datasets (master; pushed 2025-10-16; repository 743,357 KB).
  **V**
- Contents **V**:
  - `SchemaEvolutionDatasets2020/schemaHistories/version20200420/SCHEMA_EVO_2019_v1_HecateResults.zip`: 79,500,855
    bytes, 337 MB unzipped, 6,529 entries. I downloaded and scanned it.
  - It holds 195 projects with `schemata/*.sql` (2,796 schema versions; per project min 2, median 4, max 516), plus
    Hecate results per project (`transitions.csv`, `SchemaHeartbeat.tsv`, per-version metrics).
  - Engine, guessed by regex on each project's last version: 121 MySQL-like, 35 PostgreSQL-like, 8 both, 31 neither.
    The PG-like projects with the most versions are mozilla/tls-observatory (43), mozilla/mig (31), enova/landable (24),
    comforme (21) and lamassu-admin (18).
  - `SchemaEvolutionDatasets2017/` holds older CERN (Atlas, CASTOR, DQ2, DRAC, EGEE), CMS (Coppermine, Joomla, phpBB,
    TikiWiki, Typo3, wikimedia...) and Med (Ensembl, biosql) collections.
  - 2023 EDBT (source and schema co-evolution) and 2025 EDBT (time-related patterns) folders hold data and code.
- Method, from `experimentalMethod/201912_ExperimentalMethod.pdf` **V**:
  - candidates came from the GitHub Activity dataset on BigQuery (".sql" files), matched with Libraries.io;
  - non-forks with more than 0 stars and more than one contributor;
  - paths with "example, demo, test, migrat" filtered out;
  - only projects whose schema is one evolving DDL file were kept;
  - MySQL was chosen, then Postgres, when a project had several vendors.
- **So this is a set of schema snapshots, one per commit that touched the DDL file, not migrations.**
- Hecate's events over all 195 projects (`scripts/hecate_events.py`) **V**:
  - 2,601 transitions, of which only 1,477 change any table or attribute;
  - per attribute: 6,638 born with a new table, 5,095 die with a dropped table, 1,838 injected into an existing table,
    1,026 ejected from one, 1,631 type changes, 136 key changes.
  - Hecate cannot see a rename; it appears as an ejection plus an injection.
- Licence: none. The GitHub API reports `license: null`, and there is no LICENSE file in the root or the two
  collection folders. The READMEs ask for citation (ICDE 2021; EDBT 2023). **V** Each schema file stays under its
  project's own licence. Treat the data as citable research data with no grant: **do not commit it into migate**.
- Papers named in the READMEs **V**: ICDE 2021 ("Profiles of Schema Evolution in Free Open Source Software Projects"),
  EDBT 2023 ("Joint Source and Schema Evolution", 195 FOSS projects), CAiSE 2014 (Skoulis et al.), EDBT 2025
  (Vassiliadis, Karakasidis). IS 2022 ("Taxa / SuperTaxa", URL from search) **R**.
- Use:
  - (a) **A frequency prior:** weight the corpus toward what really happens. Table and attribute births and deaths
    dominate; type changes are about one sixth of the attribute events.
  - (b) **A crude FP probe for PG-only projects:** synthesise a migration per transition with a diff tool. That tests
    migate on generated diffs that cannot express renames, so it is a weak second choice.

### 1.8 Qiu, Li, Su: FSE 2013 subject data (rank 10)

- Paper: https://www.cs.ucdavis.edu/~su/publications/fse13-db-study.pdf. Data page:
  https://dong-qiu.github.io/papers/fse_db_study/fse13_db_study.html **V**
- Subjects and schema versions, from the data page **V**: Coppermine 116, Dotproject 163, e107 76, Joomla! 532,
  MediaWiki 377, PrestaShop 211, RoundCube 56, TikiWiki 941, TYPO3 73, webERP 189. That totals 2,734, from SVN.
  "Over 160K revisions" overall **R** (search snippet of the paper).
- Files: `data/<app>_schemas.rar` plus `_schema_changes.xlsx` and `_code_changes.xlsx` per app. The ten `.rar` files
  total 37,162,501 bytes (TikiWiki alone 21.5 MB). The analyser is `data/da_change_analyzer.rar` (9.1 MB). **V** (HTTP
  `content-length`; not downloaded.)
- Licence: none stated on the page. **V** The engine is mostly MySQL: **R** (PHP applications; files not opened).
- Use: the `_schema_changes.xlsx` files classify changes per version, which could serve as a second prior. For an FP
  run it is out of scope: migate's engines are PostgreSQL and SQLite.

### 1.9 MediaWiki and the Wikipedia schema studies (ranks 11, 12)

- Current PostgreSQL patches: https://github.com/wikimedia/mediawiki `sql/postgres/` (fetched at `2dd8e75`): 40
  `patch-*.sql` files with 117 statements (16 drop an index, 14 create one, 6 add a primary key), plus
  `tables-generated.sql`. **V** Older `maintenance/archives` is gone from master (404). **V**
- Licence: GPL-2.0-or-later (`COPYING`). **V**
- Policy, from https://wikitech.wikimedia.org/wiki/Schema_changes **V\***: "Do not break compatibility with existing
  code". Each change's task must say whether it "is compatible with the current code deployed". Page text is CC BY-SA.
  Wikimedia production runs MySQL/MariaDB: **R** (common knowledge; not checked here). So the PostgreSQL patches are
  community-tested, not production-tested.
- Curino et al.'s benchmark (Curino, Moon, Tanca, Zaniolo):
  - The site (http://yellowstone.cs.ucla.edu/schema-evolution/) timed out. The Wayback copy from 2014-03-25 reads:
    "MediaWiki has seen, during its 4 years and 7 months of life, 171 different DB schema versions". It also notes
    that sudden drops come from "schema versions with syntax errors, i.e., schema versions that could not be properly
    installed". **V** (Wayback.)
  - The DAINTINESS 2017 collection re-hosts the `wikimedia` histories: `CMS's/wikimedia/2013_collection` and
    `2017_collection`. **V** (folder listing.)
  - Licence: none found. **U**

### 1.10 Large code datasets (ranks 14 to 16)

**The Stack** (https://huggingface.co/datasets/bigcode/the-stack-dedup)

- Gated:
  - the API reports `gated: auto`;
  - the README returns 401: "Access to dataset bigcode/the-stack-dedup is restricted ... Please log in";
  - access requires a Hugging Face account and accepting its terms, which share your email with the maintainers.
- **Skipped: login wall.** **V**
- Sizes from the public tree API **V**:
  - `the-stack-dedup` `data/sql`: 27 parquet files, 4,299,081,446 bytes;
  - `the-stack` `data/sql`: 21 files, 3,717,950,406 bytes. That is smaller than the dedup listing, odd and not
    explained.
- Licence tag: `other`. The terms say use "must abide by the terms of the original licenses". **V**
- Use: single files with repository and path, but no history. A migrations folder in one snapshot is still a
  sequence (migrations are append-only), so files under `*/migrations/*.sql` grouped by repository could give pairs.
  That is unverified, and the dataset exceeds this disk.

**GitHub on BigQuery** (`bigquery-public-data.github_repos`)

- Needs a Google Cloud account with billing. **Skipped: account wall.**
- "3TB+", "2.8 million open source GitHub repositories": **V** (as quoted in the DAINTINESS method PDF). Current size
  and update date: **U**. About 2.68 TB for `SELECT *` on `contents`: **R** (a third-party guide).

**Software Heritage**

- The REST API answers anonymously. For example `/api/1/origin/https://github.com/LemmyNet/lemmy/get/` returned 200,
  with `X-Ratelimit-Limit: 120`. **V**
- The graph export (docs at https://docs.softwareheritage.org/devel/swh-export/graph/dataset.html, read with curl) **V**:
  - `2026-06-04` is 33 TiB ORC and 16 TiB compressed;
  - "most directories and contents are excluded" from the history-hosting variant;
  - access means agreeing to the "Ethical Charter" and "terms of use for bulk access".
- The docs host served a bot-check page (Anubis) to the summarising fetcher. I did not retry around it; the same URL
  answered plain curl.
- Use: only as an archive fallback for a project that left GitHub, at 120 requests per hour.

**Other, relayed**

- arXiv 1710.07660 (equivalence of database-driven apps): 100 Rails apps, about 28 schema changes each over their
  lifetime. **R** (search snippet.)
- No MSR dataset of Django, Rails, Flyway or Liquibase migration files turned up in three searches. **U** (absence of
  evidence, not evidence.)

---

## 2. Plan for the first false-positive run

### 2.1 Dataset: Mattermost PostgreSQL migrations, then Synapse

Mattermost comes first:

- it is plain SQL that replays cleanly (242/242, V);
- it has a written promise of backward compatibility;
- it uses no ORM and has no Python deltas;
- it is small (5 MB).

Synapse comes second, for its machine-readable labels.

### 2.2 Pairs: releases, not single files

migate's question is "does the version serving traffic survive this pull request", so a pair should be **two
releases**, not two files:

1. Fetch the folder's history cheaply. In the existing sparse, blob-filtered clone, run
   `git fetch --filter=blob:none --tags` and then `git log --format=%H --diff-filter=A -- <folder>`. Map each tag to
   the set of `.up.sql` files it contains.
2. For each consecutive pair of release tags (and, as a second set, ESR to ESR):
   - base = the files at the older tag;
   - head = the files at the newer tag.
   With N tags this gives N-1 fixtures, against 241 fixtures for single files.
3. Also keep the single-file pairs (base = files 1..k-1, head = file k). They give per-statement attribution: which
   file raised which alarm.

### 2.3 Fixture: reuse `corpus/run.py`'s shape

`fixture()` in `run.py` already builds what is needed:

- a git repo with `main` and `pr`;
- `migrate.toml` with `migrator = "wrangler-d1"`, `[sandbox] engine = "postgres"`, `migrate = "sh apply.sh"`;
- `apply.sh` replays `migrations/*.sql` into a `d1_migrations` ledger with psql.

The changes are:

- `main` commits `migrations/<file>.up.sql` for the base set, and `pr` adds the head's new files. Copy only `.up.sql`;
  the names already match `(?P<version>\d+)_[^/]+\.sql`.
- No `seed` in round 1. Round 2 adds a seed: a few rows per table, generated from the schema at base. MG105, MG106,
  MG604 and MG803 need rows to fire, and the user rule on seed variety applies: several distinct values per enum and
  per foreign key.
- No `test` (no old-app tests). **This measures the schema-diff rules only, not migate's primary mixed-version test.**
  Say so in the result.
- Keep Mattermost's files out of the migate repository (AGPL-3.0). Generate the fixtures into an output folder from a
  local fetch, and commit only the generator and the classified results (ids, rules, file names). That is the same
  split `run.py` already makes between `situations.json` and `<out>/fixtures`.
- `-- morph:nontransactional` files (44) need no special handling under psql's autocommit. Note that a migrator that
  wraps files in transactions would fail them, which migate should not count.

For Synapse, round 2:

- `main` = `full_schemas/72/full.sql.postgres` plus the deltas up to the base release; `pr` adds the next release's
  deltas.
- Leave out `.py` deltas and the `.sql.sqlite` variants, and list them as "not replayed".
- Label each pair from `SCHEMA_COMPAT_VERSION` at the head tag. If it did not rise above the base tag's
  `SCHEMA_VERSION`, the pair is promised compatible.

### 2.4 Classification (what counts as a false positive)

Run `migate check --format json` on each fixture. Keep findings with severity `error` or `warning` after the same
noise filter as `run.py`:

- drop MG806 and MG810;
- drop MG411 outside the lock cases: Mattermost sets no `lock_timeout`, and lock hazards are Squawk's;
- count MG820 separately.

Then put every alarm into exactly one class:

| Class | Meaning | Counts as an FP? |
|---|---|---|
| **FP: harmless** | The change cannot affect the older release: no-op guarded DDL, index rename, storage parameters, widening, `ADD VALUE` to an enum the old code reads as text... | **yes** |
| **FP: policy-proven** | The project's own policy and history say the older release ran on this schema: the Synapse compat rule, or the Mattermost ESR window with no follow-up fix | **yes**, after reading the change |
| **True, tolerated** | Breaking by migate's standard, shipped because the project deploys with downtime (Lemmy-like) | no; report separately |
| **True, fixed later** | A later migration reverts or repairs it within two releases (search the folder for the object's name) | no; these are migate's wins |
| **Setup** | MG803, MG804 or MG813 from the fixture itself (missing extension or ledger) | no; fix the fixture |

**What to report:**

- FP rate = (FP: harmless + FP: policy-proven) / pairs, and also / pairs with any alarm;
- per rule, the FP count and the example files.

**Calibration (the project rule):**

- Before trusting the run, plant one breaking change in a copy of one head set (a `DROP COLUMN` of a column the base
  creates) and confirm migate alarms on it.
- Plant one no-op (`ADD COLUMN IF NOT EXISTS` of an existing column) and confirm it stays quiet.
- Pin the binary by hash, as `run.py` does.

### 2.5 Cost (estimates, U)

The single-file mode replays about k files per fixture, twice (base and head). Over 241 fixtures that is roughly 60
thousand file applications. At the tens of milliseconds a small DDL file took here, that is minutes, not hours. The
release mode is far cheaper.

---

## 3. Change shapes seen in the wild that `situations.json` lacks

I checked each against all 149 ids and titles in `corpus/situations.json` (V). Each is rewritten on migate's own
schema: `before` and `seed` are those of the corpus's `drop-column` situation (users and orders), plus the extra
statements shown. `sources` names the *pattern* each shape came from, never copied text.

**Checks I ran (V):**

- All 17 apply cleanly (before, then seed, then change) on PostgreSQL 18.6.
- The apply check bites: a deliberately broken `ALTER` returned exit code 3.
- The behavioural claims in the notes were observed with `probe_candidates.py`:
  - the copy-and-rename swap's next insert fails with `duplicate key ... Key (id)=(1)`;
  - the view keeps output columns `id,name` after the rename;
  - `ALTER INDEX` renamed the constraint to `users_email_key`;
  - `SET (autovacuum...)` takes `ShareUpdateExclusiveLock`;
  - `DEFAULT now()` and `varchar(20->40)` keep the table's filenode, while `text->jsonb` changes it (rewrite);
  - jsonb reads back `{"lang": "fr", "theme": "dark"}` (reordered) and refuses `'plain'`;
  - the dedupe leaves 2 of 3 users;
  - the enum swap turns `void` into `new` and refuses a later `'void'`;
  - `RESTRICT` refuses the user delete;
  - `CASCADE` removes the user's order.

**Not checked (U):**

- **what migate reports on any of them**;
- whether each `expect` is the rule migate would raise.

The `verdict` is the shape's real-world effect on the older release, which I reasoned out and partly observed. It
does not come from another tool's test suite, unlike the corpus's 135 sourced situations. Flag them as their own
group (`sh-*`) if added.

The full JSON, with `before` and `seed` expanded, is in `scripts/sh-candidates.json` (17 objects).

### `sh-enum-value-removed-by-type-swap`

```json
{
 "id": "sh-enum-value-removed-by-type-swap",
 "title": "Remove an enum value by swapping in a new type and remapping rows (USING CASE)",
 "engine": "pg",
 "before": "BASE + create type order_status as enum ('new', 'paid', 'void');\nalter table orders add column status order_status not null default 'new';\n",
 "seed": "BASE + update orders set status = 'void' where id = 2;\n",
 "change": "alter type order_status rename to order_status_old;\ncreate type order_status as enum ('new', 'paid');\nalter table orders alter column status drop default;\nalter table orders alter column status type order_status using (case when status::text = 'void' then 'new' else status::text end)::order_status;\nalter table orders alter column status set default 'new';\ndrop type order_status_old;",
 "verdict": "unsafe",
 "axis": "BD",
 "expect": [
  "MG601"
 ],
 "note": "The old app still writes 'void' (now refused); the row holding it is rewritten to 'new'. Prisma's generated form for a removed enum value.",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20260305043434_remove_routing_forms/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-fk-on-delete-restrict-to-cascade`

```json
{
 "id": "sh-fk-on-delete-restrict-to-cascade",
 "title": "Re-create a foreign key under the same name with ON DELETE CASCADE instead of RESTRICT",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table orders drop constraint orders_user_id_fkey,\n  add constraint orders_user_id_fkey foreign key (user_id) references users(id) on delete cascade;",
 "verdict": "unsafe",
 "axis": "D",
 "expect": [
  "MG303"
 ],
 "note": "Deleting a user now deletes their orders; the old app's delete used to be refused. The same name hides the change from a name-based diff.",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20220628190334_adds_missing_oncascades/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-fk-on-delete-cascade-to-restrict`

```json
{
 "id": "sh-fk-on-delete-cascade-to-restrict",
 "title": "Re-create a foreign key under the same name with ON DELETE RESTRICT instead of CASCADE",
 "engine": "pg",
 "before": "BASE + alter table orders drop constraint orders_user_id_fkey,\n  add constraint orders_user_id_fkey foreign key (user_id) references users(id) on delete cascade;\n",
 "seed": "BASE",
 "change": "alter table orders drop constraint orders_user_id_fkey,\n  add constraint orders_user_id_fkey foreign key (user_id) references users(id) on delete restrict;",
 "verdict": "unsafe",
 "axis": "B",
 "expect": [
  "MG303"
 ],
 "note": "The old app's delete of a user with orders now fails.",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20211217201940_upgrade_to_v3/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-surrogate-pk-to-composite`

```json
{
 "id": "sh-surrogate-pk-to-composite",
 "title": "Drop a surrogate id and make two columns the primary key",
 "engine": "pg",
 "before": "BASE + create table user_tags (id serial primary key, user_id int not null references users(id), tag text not null);\n",
 "seed": "BASE + insert into user_tags (user_id, tag) values (1, 'vip'), (2, 'new');\n",
 "change": "alter table user_tags drop constraint user_tags_pkey,\n  drop column id,\n  add constraint user_tags_pkey primary key (user_id, tag);",
 "verdict": "unsafe",
 "axis": "BD",
 "expect": [
  "MG201",
  "MG305"
 ],
 "note": "The old app reads and orders by user_tags.id.",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20230216171757_host_user_id_event_type_id/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-rename-plain-index` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-rename-plain-index",
 "title": "Rename a non-unique index (an ORM's naming-convention change)",
 "engine": "pg",
 "before": "BASE + create index orders_user_idx on orders(user_id);\n",
 "seed": "BASE",
 "change": "alter index orders_user_idx rename to orders_user_id_idx;",
 "verdict": "safe",
 "axis": "",
 "expect": [],
 "note": "No query names a plain index; migate should not report it as dropped (MG402).",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20220305233635_rename_indexes/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-rename-index-backing-unique`

```json
{
 "id": "sh-rename-index-backing-unique",
 "title": "Rename the index behind a UNIQUE constraint (PostgreSQL renames the constraint with it)",
 "engine": "pg",
 "before": "BASE + alter table users add constraint \"users.email_unique\" unique (email);\n",
 "seed": "BASE",
 "change": "alter index \"users.email_unique\" rename to users_email_key;",
 "verdict": "unsafe",
 "axis": "B",
 "expect": [
  "MG302",
  "MG305",
  "MG304"
 ],
 "note": "Same effect as rename-constraint (an ON CONFLICT ON CONSTRAINT or error-name match breaks), reached through ALTER INDEX.",
 "sources": [
  [
   "Cal.diy",
   "packages/prisma/migrations/20220305233635_rename_indexes/migration.sql@ae027bb",
   "pattern"
  ]
 ]
}
```

### `sh-guarded-add-column-noop` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-guarded-add-column-noop",
 "title": "Add a column guarded by IF NOT EXISTS / a DO block, on a database that already has it",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table users add column if not exists name text;\ndo $$ begin\n  if not exists (select 1 from information_schema.columns where table_name = 'users' and column_name = 'nice') then\n    alter table users add column nice boolean;\n  end if;\nend $$;",
 "verdict": "safe",
 "axis": "",
 "expect": [],
 "note": "Idempotent migrations written for installs at different versions; nothing changes here.",
 "sources": [
  [
   "Mattermost",
   "server/channels/db/migrations/postgres/000001_create_teams.up.sql@cec85ac",
   "pattern"
  ]
 ]
}
```

### `sh-set-autovacuum-params` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-set-autovacuum-params",
 "title": "Tune a table's autovacuum storage parameters",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table orders set (autovacuum_vacuum_scale_factor = 0.1, autovacuum_analyze_scale_factor = 0.05);",
 "verdict": "safe",
 "axis": "L",
 "expect": [],
 "note": "Takes SHARE UPDATE EXCLUSIVE, which does not block reads or writes, and rewrites nothing: neither MG411 nor MG412 should fire.",
 "sources": [
  [
   "Mattermost",
   "server/channels/db/migrations/postgres/000111_update_vacuuming.up.sql@cec85ac",
   "pattern"
  ]
 ]
}
```

### `sh-widen-varchar` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-widen-varchar",
 "title": "Widen a varchar limit (20 -> 40)",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table users alter column country type varchar(40);",
 "verdict": "safe",
 "axis": "",
 "expect": [],
 "note": "No rewrite, no value can stop fitting (Sentry's migration guide lists it as a safe type change).",
 "sources": [
  [
   "Sentry docs",
   "develop.sentry.dev/backend/application-domains/database-migrations/",
   "safe"
  ]
 ]
}
```

### `sh-text-to-jsonb`

```json
{
 "id": "sh-text-to-jsonb",
 "title": "text -> jsonb USING col::jsonb",
 "engine": "pg",
 "before": "BASE + alter table users add column prefs text;\n",
 "seed": "BASE + update users set prefs = '{\"theme\": \"dark\",  \"lang\": \"fr\"}' where id = 1;\n",
 "change": "alter table users alter column prefs type jsonb using prefs::jsonb;",
 "verdict": "unsafe",
 "axis": "BLF",
 "expect": [
  "MG205",
  "MG206"
 ],
 "note": "Stricter type: the old app's non-JSON writes are refused; values read back normalised (whitespace, key order). Rewrites the table.",
 "sources": [
  [
   "Mattermost",
   "server/channels/db/migrations/postgres/000059_upgrade_users_v6.0.up.sql@cec85ac",
   "pattern"
  ]
 ]
}
```

### `sh-table-swap-sequence-restart`

```json
{
 "id": "sh-table-swap-sequence-restart",
 "title": "Rebuild a table by copy-and-rename; the new serial sequence starts at 1 below the copied ids",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "create table orders_new (id serial primary key, user_id int references users(id), total bigint);\ninsert into orders_new select * from orders;\ndrop table orders;\nalter table orders_new rename to orders;",
 "verdict": "unsafe",
 "axis": "C",
 "expect": [
  "MG604"
 ],
 "note": "Rows survive, but the next insert takes id 1, which exists. Also widens total and drops any grants on orders. The primary key is left named orders_new_pkey.",
 "sources": [
  [
   "Synapse",
   "synapse/storage/schema/main/delta/18/server_keys_bigger_ints.sql@850d8c6",
   "pattern (keyed by text there; the sequence is this variant's)"
  ]
 ]
}
```

### `sh-dedupe-then-unique`

```json
{
 "id": "sh-dedupe-then-unique",
 "title": "Delete duplicate rows, then add a unique index",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE + insert into users (email, name) values ('a@x', 'Ann again');\n",
 "change": "delete from users a using users b where a.email = b.email and a.id > b.id;\ncreate unique index users_email_key on users(email);",
 "verdict": "unsafe",
 "axis": "BDF",
 "expect": [
  "MG302",
  "MG105"
 ],
 "note": "A WHERE-bearing DELETE no linter flags loses a row; the old app's duplicate inserts then fail.",
 "sources": [
  [
   "Synapse",
   "synapse/storage/schema/main/delta/16/remove_duplicates.sql@850d8c6",
   "pattern"
  ],
  [
   "Synapse",
   "synapse/storage/schema/main/delta/16/unique_constraints.sql@850d8c6",
   "pattern"
  ]
 ]
}
```

### `sh-backfill-with-where` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-backfill-with-where",
 "title": "Backfill NULLs with an UPDATE that has a WHERE",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE + update users set name = null where id = 2;\n",
 "change": "update users set name = 'anon' where name is null;",
 "verdict": "safe",
 "axis": "",
 "expect": [],
 "note": "Fills values, loses none: neither MG107 (has a WHERE) nor MG106 (more values, not fewer) should fire.",
 "sources": [
  [
   "Mattermost",
   "server/channels/db/migrations/postgres/000066_upgrade_posts_v6.0.up.sql@cec85ac",
   "pattern"
  ]
 ]
}
```

### `sh-default-now-not-null` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-default-now-not-null",
 "title": "Add a NOT NULL timestamptz column with DEFAULT now()",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table orders add column created_at timestamptz not null default now();",
 "verdict": "safe",
 "axis": "",
 "expect": [],
 "note": "now() is stable, not volatile: PostgreSQL 11+ stores one default, no rewrite (MG412 should stay quiet).",
 "sources": [
  [
   "Lemmy",
   "migrations/*/up.sql@1e2cbf9 (published timestamptz NOT NULL DEFAULT now())",
   "pattern"
  ]
 ]
}
```

### `sh-sync-trigger-new-column` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-sync-trigger-new-column",
 "title": "Add a column and a trigger that copies the old column into it (first step of a rename)",
 "engine": "pg",
 "before": "BASE",
 "seed": "BASE",
 "change": "alter table users add column display_name text;\nupdate users set display_name = name;\ncreate function users_sync_display_name() returns trigger language plpgsql as $$ begin new.display_name := new.name; return new; end $$;\ncreate trigger users_sync_display_name before insert or update on users for each row execute function users_sync_display_name();",
 "verdict": "safe",
 "axis": "",
 "expect": [
  "MG210"
 ],
 "note": "The trigger writes only a column the old app does not know; it cannot reject or alter the old app's writes. A warning from MG503 here is stricter than the practice.",
 "sources": [
  [
   "GitLab",
   "rename_column_concurrently / cleanup_concurrent_column_rename helpers in db/post_migrate@d7b9a61",
   "pattern"
  ]
 ]
}
```

### `sh-view-append-column` (FP probe: a safe shape migate might flag)

```json
{
 "id": "sh-view-append-column",
 "title": "CREATE OR REPLACE VIEW appending a column at the end",
 "engine": "pg",
 "before": "BASE + create view user_names as select id, name from users;\n",
 "seed": "BASE",
 "change": "create or replace view user_names as select id, name, email from users;",
 "verdict": "safe",
 "axis": "B",
 "expect": [],
 "note": "PostgreSQL only allows appending; readers naming columns are unaffected (positional SELECT * readers are add-column-positional's case).",
 "sources": [
  [
   "Lemmy",
   "migrations/*/up.sql@1e2cbf9 (180 view statements)",
   "pattern"
  ]
 ]
}
```

### `sh-rename-column-under-view`

```json
{
 "id": "sh-rename-column-under-view",
 "title": "Rename a column a view selects: the view keeps its old output name",
 "engine": "pg",
 "before": "BASE + create view user_names as select id, name from users;\n",
 "seed": "BASE",
 "change": "alter table users rename column name to display_name;",
 "verdict": "unsafe",
 "axis": "B",
 "expect": [
  "MG201",
  "MG212"
 ],
 "note": "Readers of users.name break; readers of user_names.name do not (the view's column stays 'name'). MG502 should not fire.",
 "sources": [
  [
   "Lemmy",
   "migrations/2021-03-09-171136_split_user_table_2/up.sql@1e2cbf9",
   "pattern"
  ]
 ]
}
```

17 candidates; 8 are FP probes (safe), 9 are unsafe shapes the corpus lacks.

---

## 4. What I could not reach, and what is left on disk

**Could not reach:**

- **The Stack:** Hugging Face login and terms wall. Skipped.
- **BigQuery `github_repos`:** Google Cloud account and billing. Skipped.
- **Curino's UCLA benchmark site:** timed out. I used the Wayback copy.
- **Software Heritage docs:** a bot-check page for the summarising fetcher. The same page answered plain curl.
- **Not opened:**
  - the FSE 2013 `.rar` and `.xlsx` files (sizes only);
  - the IS 2022 and ICDE 2021 papers;
  - Synapse's background updates;
  - Discourse's and Zulip's deploy policies.

**Left on disk** (outside the migate repo; nothing deleted):

- `dl-daintiness/`: 77 MB, the 2019 zip and the method PDF.
- `src-*/`: about 48 MB, single-folder fetches.
- `pg/`: 147 MB, a stopped throwaway PostgreSQL cluster.
- `scripts/`.

The owner can clear the first three when done.
