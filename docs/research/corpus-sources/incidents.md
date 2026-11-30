# Public incidents caused by schema migrations: an extension of validation.md

Date: 2026-11-30. Scope: public incidents and postmortems where running a database migration (schema or data) caused
the harm, PostgreSQL, SQLite and MySQL first. This file extends `docs/research/validation.md` (41 curated incidents,
GitLab's 101 `RootCause::DB-Migration` incidents classified by title, GitHub's monthly reports, Dan Luu's list). Nothing
listed there is counted again here, except where this file adds a mechanism that validation did not have (marked
"extends").

**Labels.** **V**: I read the primary source (the company's own page, status-page JSON, issue, or wiki source).
**V(f)**: primary source read through WebFetch, which returns a model-written extract; treat its quotes as close
paraphrase. **R**: relayed from a secondary source (aggregator, news, search snippet). **U**: unknown.

**Counts.** 60 new incidents (N01-N60): 55 V or V(f), 5 R; 9 of the 60 have no established mechanism (U). 3 near misses or
reproductions that are not production incidents (M1-M3). 12 candidate corpus situations (S1-S12, the last a design note), 8 of them checked
locally against sqlite3 3.51.0 or PostgreSQL 18.6 in both directions (section 3).

**Method, in short.** Data doors first, no browser: GitLab's issues API; MediaWiki API search over Wikitech's
`Incidents/` pages; Statuspage `api/v2/incidents.json` for 119 status pages and `history.json` (full history) for the
status pages listed in section 1; Heroku's status API v4 (all 2,154 incidents); Fly.io's infra-log Markdown twins and
sitemap; postmortem.io's sitemap and tag pages as a finder; Hacker News through the Algolia API; then WebSearch and
WebFetch for company blogs. Raw downloads are in `raw/` next to this file, the scanner in `scripts/`.

## 1. Sources

| Source | URL | What it holds | Migration-related incidents | Licence / terms: quote? cite? | Last updated |
|---|---|---|---|---|---|
| validation.md (baseline, not re-collected) | `docs/research/validation.md` | 41 curated incidents + classified samples | 41 + 101 + 10 | own repo | 2026-11-19 |
| GitLab production tracker, API | https://gitlab.com/api/v4/projects/gitlab-com%2Fgl-infra%2Fproduction/issues?labels=RootCause::DB-Migration | incident issues with templated summaries | **102** now (`x-total: 102`; validation saw 101; the new one is #23564, 2026-11-23). I deep-read 27 descriptions; 10 enter this file | No content licence stated on issues (U). Public; cite by URL, quote short excerpts. Issue **notes** need sign-in (the notes API returned non-JSON unauthenticated) | 2026-11-23 (newest issue) |
| GitLab issue 233391, reverted-migrations analysis | https://gitlab.com/gitlab-org/gitlab/-/issues/233391 | 2020 review of 5 reverted migrations, themes, proposals | 5 (2 staging-only); 2 enter this file | as above | closed 2020; updated 2025-01-06 |
| danluu/post-mortems | https://github.com/danluu/post-mortems | curated one-line summaries | 5 in validation's window (validation counted them); nothing new found by grep | **No licence** (GitHub API `license: none`): all rights reserved by default. Cite and link; do not copy text | pushed 2026-08-31 |
| jimmyl02/awesome-postmortems | https://github.com/jimmyl02/awesome-postmortems | 15 summaries, mostly OpenAI/Cloudflare | 1 (Resend, already in validation) | No licence | pushed 2025-01-11 |
| fjarlq/post-mortems | https://github.com/fjarlq/post-mortems | old list | 1 (GoCardless, already in validation) | No licence | pushed 2015-08-09 |
| snakescott/awesome-tech-postmortems | https://github.com/snakescott/awesome-tech-postmortems | old list | 0 (agrees with validation) | `NOASSERTION` | pushed 2019-12-28 |
| **Wikitech incident reports (Wikimedia)** | https://wikitech.wikimedia.org/wiki/Incident_documentation (search via `w/api.php?list=search`, source via `action=raw`) | full incident reports with timelines and the exact SQL | about 13 schema-change pages found by search; 10 read (3 downloads failed); **11 entries** here | **CC BY-SA 4.0** (site `rightsinfo`): quoting allowed with attribution and share-alike | pages 2014-2022 |
| **Statuspage incidents API** (119 status pages) | `https://<status-host>/api/v2/incidents.json` | last 25-50 incidents per page, with postmortem text | 12 hits; 8 new | Company content, no licence (U); cite by URL, quote short excerpts | live |
| **Statuspage full history** (`history.json?page=N`) | e.g. https://www.githubstatus.com/history.json?page=2 | every incident since the page opened, with the closing message | 26 pages, 36,504 incidents scanned (section 5); GitHub status alone: 17 hits in 1,448 incidents (2 false positives, 1 duplicate), **9 not in validation** (7 entries here); see the scan log for the other pages | as above | live |
| Heroku status API v4 | https://status.heroku.com/api/v4/incidents?page=N | all 2,154 incidents, with follow-up postmortems | 2 | Salesforce terms (U); cite | live |
| Fly.io infra-log | https://fly.io/infra-log/index.md (150 pages; dates from `sitemap-landing.xml`) | short incident write-ups | 4 here (+ 2024-11-25 already in validation) | No licence stated (U); cite | 2026-11-27 |
| Railway incident reports | https://blog.railway.com/p/incident-report-oct-28th-2025.md etc. | full reports | 2 new (2025-12-08 already in validation) | U; cite | 2026 |
| PostHog public post-mortems | https://posthog.com/handbook/company/post-mortems.md | 9 public post-mortems | **0** caused by a migration (the Persons one is an engine limit fixed *by* a migration) | posthog.com repo `NOASSERTION`; cite | 2026-04-27 newest |
| postmortem.io | https://postmortem.io/sitemap-0.xml, https://postmortem.io/tags/schema-migration/ | 787 incident extracts with source links | used as a finder: about 120 incidents under DB tags; 6 led to entries here | Site says "Prefer citing the original source"; licence U. Cite the original | 2026-11 |
| AI Incident Database | https://incidentdatabase.ai/cite/1676/ | AI-caused incidents | 1 (R) | Licence not shown on the page (U) | 2026 |
| Hacker News (Algolia API) | https://hn.algolia.com/api/v1/search | stories | leads only; no new primary incident (HN threads are already covered by validation) | YC terms; cite | live |
| Company blogs read directly | Pulumi, Logto, BigBinary, Postmark, a 2018 gist, Rails PR/issues, claude-code issue | one incident each | 7 | U per site; cite | per post |

What I could not reach is listed in section 5.

## 2. New incidents

Base schema for every candidate situation below: migate's own corpus base (the `before` and `seed` of `drop-column`
in `corpus/situations.json`: `users(id serial, email, name, legacy, country, description, credit_score, deleted_at,
price, ip, nice)` and `orders(id serial, user_id references users, total)`, two users and two orders). "Candidate" names
a situation in section 3, or says why there is none. Rules are migate's (`crates/core/src/rules.rs`).

### 2.1 The running version breaks on the new schema (axis B)

**N01. JumpCloud, 2025-11-04.** V. https://stspg.io/5qmhd72smv0c (RCA dated 2025-11-07). Engine not stated (U).
Change: "a planned database change unintentionally removed several database indexes required by the existing application
code". Mechanism: the schema change ran before the code that no longer needed the indexes; the old code's auth queries
went from milliseconds to seconds, held connections, exhausted the pool, 100% database CPU. Cost: intermittent failures
and timeouts for consoles, LDAP, RADIUS, SAML and MFA; major impact; duration not stated (resolved 07:19 PT the same
day). Their test gap, in their words: "insufficient Load Simulation". Candidate: S1, and an amendment to `drop-index`
(section 3).

**N02. GitHub, 2026-08-12.** V. https://www.githubstatus.com/incidents/76t89hbfb09h (status page only; not in the August
2026 availability report). Engine: MySQL (U; GitHub's PR data runs on MySQL/Vitess per its reports). Change: "two indexes
were removed while application settings still referenced them". Cost: 26 min; 1.9% of Pull Request and 0.9% of Issues
requests failed; caught after one shard. Candidate: S1 (a name reference to an index, here in app settings).

**N03. Wikimedia (Flow), 2015-09-14.** V. https://wikitech.wikimedia.org/wiki/Incidents/20150914-extension1 . MariaDB.
Change: the last `ALTER` statements of a multi-step Flow migration set a field `NOT NULL` and "dropp[ed] the old
indexes" while a config flag still made the code use them. Mechanism: "all queries are now unindexed: the ALTERs dropped
the indexes that were being used"; `Too many connections`. Cost: 12 min, every Flow board showed a database error.
Fixed by recreating the indexes from git history. Candidate: S1.

**N04. Wikimedia (Wikidata), 2018-05-24.** V. https://wikitech.wikimedia.org/wiki/Incidents/20180524-wikidata . MariaDB.
Change: index `tmp1` on `wb_terms` dropped "after checking it wasn't being used (by `sys.schema_unused_indexes`)", while
other work emptied a column of the same table. Mechanism: four features still ran queries that needed it; the s8 cluster
was overwhelmed; re-adding the index "will take more than 10h", so features were disabled instead. Cost: s8 unavailable
about 50 min (connections climb 19:22, recovery 20:12 by the timeline), taking MediaWiki, cxserver and RESTBase with it.
Candidate: S1. This is the case where an "is it used?" check said no and was wrong.

**N05. Wikimedia, 2017-05-03.** V. https://wikitech.wikimedia.org/wiki/Incidents/2017-05-03_missing_index . MariaDB.
Change: a schema change applied in the eqiad datacenter replaced an index that code named in `FORCE INDEX (ls_field_val)`.
Mechanism: `Error: 1176 Key 'ls_field_val' doesn't exist in table 'log_search'`: a hard error, not a slow query. Cost:
46 min of failed revision deletions (admins only), about 60 errors. Candidate: S1 (SQLite's `INDEXED BY` behaves the same).

**N06. Fly.io (WireGuard gateways), 2026-08-26.** V. https://fly.io/infra-log/wireguard-schema-mismatch/ . **SQLite** (a
per-server peer cache). Change: a new feature's migration added columns. Mechanism: the old code ran "a `select *` that
picked up more columns than the code expected"; the migration ran early because a health-check command "was incorrectly
set up to run migrations when opening the database connection". Cost: new WireGuard peer additions failed; duration not
stated. Candidate: S2. A SQLite twin of the corpus's `add-column-positional`.

**N07. NeetoCal (BigBinary), before 2024-09-17.** V(f). https://www.bigbinary.com/blog/rails-8-deleting-tables-columns-using-rubocop .
Rails; engine not stated (U). Change: tables dropped in a migration during the deploy. Mechanism: "the old code was still
referring to those tables". Cost: "some users experienced errors with status code 500 for a few minutes". Their linter
caught column removals but had no check for table drops. Candidate: existing `drop-table` (MG101).

**N08. Wikimedia (Wikidata), 2020-04-06/07.** V. https://wikitech.wikimedia.org/wiki/Incidents/2020-04-07_Wikidata's_wb_items_per_site_table_dropped .
MariaDB. Change: `DROP TABLE wb_items_per_site`, run by an 8-year-old schema-updater code path (a list of "old tables to
drop" that wrongly included a live one), reached through `sql.php` in a weekly cron, which bypassed the guard that stops
`update.php` in production. Mechanism: the live table vanished; every page parse touching it got `DBQueryError`. Cost:
about 20 min of broken parses for many logged-in views and most edits; 19 h of wrong metadata in rendered pages;
"many hundreds of duplicate items" created because duplicate checks failed. Candidate: existing `drop-table` (MG101); the
failure was that this migration code never went through review at all, which is the gate's premise.

**N09. Logto Cloud, 2024-07-18.** V(f). https://blog.logto.io/postmortem-database-breaking-change-causes-500-error .
Engine not named (U). Change: a column change on the sign-in-experience table for a new feature, shipped weeks before the
feature. Mechanism: "this change was not backward compatible, causing API requests from the old code to fail"; the
database is shared by the old production slot and the new one during the swap. Cost: 35 min; all Logto Cloud sign-ins
in EU and US returned 500. Fix: a backward-compatibility CI check on schema PRs. Candidate: the exact change is not
public; P4 class (MG201/MG203/MG205 depending on the change).

**N10. GitHub, 2026-07-24.** V. https://www.githubstatus.com/incidents/jxd617hfwfq8 and the July 2026 availability report.
MySQL/Vitess. Change: a backfill workflow into the Vitess keyspace for pull requests was cancelled; "the cancellation
executed a misunderstood Vitess codepath that dropped the backing table to the target keyspace, leaving a non-existent
reference". Cost: 45 min (19:17-20:02; the report says 57 min); 113,930 PR creations failed for 50,904 users. Not in
validation's 41 or its GitHub 10. Candidate: none (tooling behaviour on cancel, not a migration file).

**N11. Railway, 2026-09-30.** V. https://blog.railway.com/p/incident-report-sept-30-2026-routing-disruption . Engine not
stated (U). Change: "a modified data type in the database that stores routing data". Mechanism: the **reverse** of N-1:
the new routing service rolled out before the migration and "started querying columns that didn't exist yet"; a pipeline
race ran migration and deploy in parallel. Cost: 5 min; every new connection to every Railway-hosted domain returned 404
in all regions. Candidate: none in the current shape (see pattern P5).

**N12. Wikimedia (Math extension), 2014-06-12.** V. https://wikitech.wikimedia.org/wiki/Incidents/20140612-Math . MariaDB.
Change: code depending on a new table was deployed without the table being created in production. Cost: a spike of 500s,
about 20 min (17:04-17:24 PT). Same class as N11.

**N13. Wikimedia (Phabricator), 2017-06-16.** V. https://wikitech.wikimedia.org/wiki/Incidents/2017-06-16_PHAB . MySQL.
Change: code was fast-forwarded to a version that "depended on new database migrations"; the operator then ran the
storage upgrade, one of whose patches was slow. Cost: 8 min, Phabricator down. Same class as N11.

**N14. GitLab.com #8264, 2023-01-19.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/issues/8264 . PostgreSQL.
Change: "an MR introduced a rename" that broke the post-deploy-migration QA smoke pipeline. Cost: severity 2, internal
(QA). Extends validation (counted there by title only). Candidate: existing `rename-column`.

**N15. GitHub, 2026-05-06.** V. https://www.githubstatus.com/incidents/f5pb5d5mr9yh and the May 2026 availability
report. MySQL/Vitess. Change: an earlier migration widened the primary table's key to 64-bit, but "the Vitess lookup
table remained 32-bit". Mechanism: once ids passed 2^31 the lookup insert overflowed. Cost: 3 h 50 min; "near 100%
failure rate" creating PR review threads (line and file comments). Not in validation (its May 2026 row is a different
incident). Candidate: S5.

**N16. Heroku, 2023-06-08 (extends).** V. https://status.heroku.com/incidents/2558 (API: `/api/v4/incidents/2558`).
PostgreSQL. Validation excluded this as an integer overflow; the second phase was caused by a migration. Change: the
emergency fix, a migration widening a foreign key whose type was smaller than the key it referenced. Mechanism: "altering
the type caused the internal Postgres statistics to be cleared and query times increased significantly". Cost: the
overflow blocked logins and deploys for 1 h 45 min; the migration then caused a **full API outage for 2 h 3 min** (API
put in read-only mode). Candidates: S5 (the mismatch) and S6 (statistics).

**N17. WorkOS, 2026-11-24.** V. https://stspg.io/xggpmqv60w59 . Engine not stated (U; the plan language is
PostgreSQL-like). Change: a column added to a high-traffic table with a partial index ("covered only rows with a value"),
13 h before the code that queried it. Mechanism: "Automatic statistics collection had not yet run"; the planner
estimated many rows and chose a sequential scan, about 30 s per lookup, exhausting connections. Cost: 19 min; 46% of
User Management API and 32% of AuthKit requests failed or timed out; p75 latency 60 ms to 45 s; users signed out. Note:
the old version was fine; the new version broke. Candidate: existing `add-unique-new-column` (safe for the old app);
hazard out of migate's scope (statistics), pattern P3.

**N18. Wikimedia, 2022-05-05.** V. https://wikitech.wikimedia.org/wiki/Incidents/2022-05-05_Wikimedia_full_site_outage .
MariaDB. Change: a schema change on `globalblocks` (adding timestamp columns/indexes, patch-globalblocks-timestamps.sql).
Mechanism: it "made mariadb's optimizer change its query plan and made a very frequent query ... take 5 seconds instead of
less than a second". Cost: 20 min; "all wikis were unreachable for logged-in users and non-cached pages". Candidate: none
reproducible at corpus size (plan regressions need production-like statistics); pattern P3.

**N19. Fly.io (Corrosion), 2026-06-25.** V. https://fly.io/infra-log/corrosion-migration-routing/ . **SQLite**. Change:
an ongoing table-by-table migration of Corrosion's database. Mechanism: "SQLite query planner statistics [became]
stale", full scans, lock contention, long read transactions blocked WAL truncation. Cost: HTTP 502s and connection
resets for traffic through BOM and NRT; Machines API timeouts; duration not stated. Fix: "run ANALYZE after migrating each
table". Candidate: S6 (SQLite variant noted).

### 2.2 Locks, rewrites and load (axis L)

**N20. Railway, 2025-10-28.** V. https://blog.railway.com/p/incident-report-oct-28th-2025 . PostgreSQL. Change: a new
column with an index on a table of about 1 billion rows; "The index creation did not use Postgres' `CONCURRENTLY`
option". Mechanism: the lock queued every query; PgBouncer exceeded Postgres's connection limit, taking even admin slots,
so the build could not be cancelled; it finished on its own after about 30 min. Cost: 18:34-19:15 UTC (41 min); dashboard,
CLI, public API and GitHub deploys down. Candidate: existing `create-index` (MG411, Squawk).

**N21. Render, 2026-10-14.** V. https://stspg.io/qb9l5v44x73f . Engine not stated (U). Change: a schema migration in a
version upgrade of Render's job scheduler "locked a large table and drove database CPU utilization to 100%". Aggravating:
the rollback clone failed, and "the migration continued to run on the database after the client performing the upgrade
was stopped", found 1.5 h later. Cost: two windows totalling 2 h 20 min; builds and deploys in all regions failed or
stalled (running services unaffected). Candidate: existing lock situations (MG411/MG412); the "keeps running after the
client dies" part argues for `statement_timeout` as well as `lock_timeout` (no rule checks the former).

**N22. Pulumi Cloud, 2023-10-06.** V(f). https://www.pulumi.com/blog/post-mortem-2023-10-06/ . MySQL 8.0 (inferred from
the docs it links; U). Change: "a database migration modifying foreign keys on a table" (low-traffic table). Mechanism: the
change ran as a table copy, not in place; the copy "held a lock" and "caused a query pileup that starved our database of
all available connections". Cost: 24 min; 74.7% of requests failed. Fix: lint that every migration states `ALGORITHM` and
`LOCK`. Candidate: PostgreSQL analogue is the existing `add-fk` (MG303/MG411); the MySQL copy algorithm has no rule
(MySQL unsupported).

**N23. Fly.io (GraphQL API), 2024-08-02.** V. https://fly.io/infra-log/2024-08-03/ . PostgreSQL. Change: "a 'benign
Postgres migration' ... all it did was add a single column". Mechanism: it queued behind recurring analytics queries that
run "upwards of 30 minutes". Cost: GraphQL API (which deploys depend on) hung; restored within 15 min. Candidate: existing
`add-nullable-column` plus MG411 (the lock timeout is the guard; a single-session corpus cannot stage the long read).

**N24. Anonymous company (gist "Postgres Downtime Post Mortem"), "Sep 22", year not stated (gist created 2018-05-18).**
V. https://gist.github.com/dwbutler/1034446c1aba231ca8d8639d3be78c6b . Heroku PostgreSQL. A different gist from
validation's #4. Change: `ALTER TABLE "articles" ALTER COLUMN "view_count" TYPE integer` (meant to add NOT NULL and a
default). Mechanism: a scheduled PGBackups `COPY` held a lock; the `ACCESS EXCLUSIVE` request queued; every `SELECT` queued
behind it. Cost: 25 min of timeouts and 500s. Candidate: existing `int-to-bigint`-style type change plus MG411.

**N25. Handshake, date U.** R (the post now returns 404; content from search snippets).
https://joinhandshake.com/blog/our-team/postgresql-and-lock-queue . PostgreSQL. A foreign-key migration on `users` queued
behind a long mailer query; reads queued behind it; the site stopped responding. Cost U. Candidate: existing `add-fk` +
MG411.

**N26. GitLab.com #18441, 2024-08-23.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/issues/18441 . PostgreSQL.
Change: post-deploy migration `RemoveProjectsDastSitesProjectIdFk` (drop a foreign key). Mechanism: "gets an exclusive lock
on `projects` and `dast_sites`", i.e. on the **referenced** table too; slow queries, Puma queue, 502s. Cost: 502s for some
git and web users; below the SLA threshold. Extends validation (title-only there). Candidate: S7.

**N27. GitLab.com #21919, 2026-04-29.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/work_items/21919 .
PostgreSQL. Change: drop table `analytics_language_trend_repository_languages`, which "has a foreign key to a high traffic
table". Mechanism: lock timeout on the parent. Cost: deploys blocked; no customer impact. Candidate: S8.

**N28. GitLab.com #21970, 2026-05-04.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/work_items/21970 .
PostgreSQL. Change: add a NOT NULL constraint to `keys.organization_id`; repeated lock timeouts. Cost: deploys blocked;
migration skipped and rescheduled off-peak. Candidate: existing `set-not-null` (MG204) and `set-not-null-via-check`.
(Same shape: #17730, 2024-03-18, `add_not_null_constraint_to_vulnerability_reads_traversal_ids`.)

**N29. Wikimedia (English Wikipedia), 2018-04-10.** V. https://wikitech.wikimedia.org/wiki/Incidents/2018-04-10_Deleting_a_page_on_enwiki .
MariaDB. Change: `SET SESSION innodb_lock_wait_timeout=1; SET SESSION lock_wait_timeout=30; ALTER TABLE archive MODIFY
COLUMN ar_text mediumblob NULL, MODIFY COLUMN ar_flags tinyblob NULL;` on the enwiki master, an online ALTER that had
been harmless on 6 other masters. Mechanism: inserts into `archive` timed out (race with ongoing queries; root cause not
settled). Cost: page deletions failed on en.wikipedia for about 1 h (08:20-09:19); 85 errors. Candidate: none (MySQL; and
the change was already "online").

**N30. GitHub, 2025-04-29.** V. https://www.githubstatus.com/incidents/jvyb8cp9h0lh . MySQL. Change: "a large and faulty
schema migration that rendered a set of database primaries unhealthy". Cost: 4 h 10 min; most web and email notifications
not delivered. Fixed by stopping the migration and promoting replicas. Not in validation (its April 2025 row is the
23rd). Candidate: none (online-schema tooling).

**N31. GitHub, 2026-05-07, 05-12, 05-13.** V. https://www.githubstatus.com/incidents/z3jhyg3l0dvx ,
https://www.githubstatus.com/incidents/8wxkrmhm6744 , https://www.githubstatus.com/incidents/qp0lxr014sw8 . MySQL.
Change: "an internal database migration" (05-12, 05-13) and "a large database migration" run as recovery from N15 (05-07).
Mechanism: replication lag; on 05-07 GitHub's lag safeguards throttled writes. Cost: 05-12: 4 h, 53% of code-scanning
check runs over 15 min, notifications 22 min late; 05-13: 1.5 h, 12%; 05-07: 2 h of Copilot agent sessions not starting.
Possibly related to validation's #35 (May 2026, connection saturation): U. Candidate: MG413 (WAL volume) describes exactly
this; existing `update-all`/backfill situations.

**N32. Buildkite, 2021-10-18.** V. https://www.buildkitestatus.com/incidents/dzl55qvzgp28 . Engine not stated (U).
"The errors were caused by a migration which should have been zero downtime except for a small mistake." Cost: 2 min of
high error rates on the dashboard and all APIs. Mechanism U.

**N33. GitHub, 2025-06-18.** V. https://www.githubstatus.com/incidents/7kltzm6r774q . MySQL. "Our query routing
infrastructure was impacted by exceptions from a particular database migration"; reverted. Cost: 4 h 14 min; 0.0097% of
GraphQL requests (`ReactionGroup.reactors`). Mechanism U.

**N34. Hex, 2024-11-12.** V. https://stspg.io/6x7t84nnx6v3 . Engine U. "an unintended effect of a recent database
migration, which ultimately caused a backlog". Cost: 08:06-22:21 PT (about 14 h) of platform instability, impact
"critical"; fixed by rolling the migration back. Mechanism U.

**N35. Bitrise, 2026-07-16.** V. https://stspg.io/235jwqwl6zvt . "Website high error rate due to database migration
issue", resolved by rollback. Brief; mechanism U.

**N36. Replit, 2026-08-26.** V. https://status.replit.com/incidents/2d39b2b5-f7c4-4697-af1d-14b77587be59 . "Publishing
is broken due to db migration issue." Duration and mechanism U.

**N55. Figma, 2018-12-11.** V. http://stspg.io/380f7ba2b . Engine not stated (U). "a database migration hindering
performance during scheduled maintenance" made the application unavailable for some users; brief. Mechanism U.

**N56. Retool, 2021-09-23.** V. https://stspg.io/1gz4mywrb659 . "The root cause of the incident has been identified as
one of our database migration services"; elevated latency for 1.5 h. Possibly a data-move service rather than a schema
migration (U).

**N57. Elastic Cloud, 2021-10-05.** V. https://stspg.io/w4hl651d7hjd . Engine not stated (U). "a code release that
incorporated a schema migration that caused customers' deployments not to be listed in the Cloud console for a brief
window of time"; direct links and data unaffected. Mechanism U (P4-shaped: the console's listing broke on the new schema).

**N59. Bitbucket Cloud, 2020-04-27.** V. http://stspg.io/njc0mpkbmvg6 . Engine not stated (U). "the issue resulting
from the misconfigured database migration": repository creation broken (resolution posted 11 min after the incident was
opened; start time not stated). Mechanism U.

### 2.3 Production differs from what the migrations describe (drift, environment, privileges)

**N37. GitLab.com #23564, 2026-11-23 (new since validation).** V. https://gitlab.com/gitlab-com/gl-infra/production/-/work_items/23564 .
PostgreSQL. Change: a post-deploy migration removing a column. Mechanism: "an Org Mover publication depends on a column
the migration removes", `DependentObjectsStillExist`; the publication was not created by the app's migrations. Cost:
staging post-deploy pipeline and auto-deploys blocked; the migration was marked complete unrun in staging *and*
production, and "whether the same publication dependency exists there is unconfirmed". Candidate: S9 (checked:
PostgreSQL 18.6 refuses the drop).

**N38. GitLab.com #3832, 2021-03-01.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/work_items/3832 .
PostgreSQL. Change: `DROP TRIGGER IF EXISTS ci_builds_block_minergate ON ci_builds; DROP FUNCTION IF EXISTS ...` (GitLab.com-only
objects). Mechanism: "the user used to create these objects differs from the user used to run migrations"; failed in
staging, would fail in production. Cost: production deploys blocked about 1 h. Corrective action: "running the migration
testing with a non-privileged user". Candidate: none in the current shape (needs a non-owner migration role); pattern P6.

**N39. GitLab.com #2439, 2020-07-21.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/issues/2439 (and issue
233391). PostgreSQL. Change: `CREATE EXTENSION btree_gist`. Mechanism: `permission denied to create extension
"btree_gist"`, `Must be superuser`. Cost: staging and production deploys blocked (severity 2). Candidate: S10.

**N40. GitLab dev.gitlab.org #8414, 2023-02-17.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/issues/8414 .
PostgreSQL. Change: an "unpartition the table" migration was not run on dev.gitlab.org "because the assumption was that the
partition migration only ran on staging"; the next migration assumed one state. Cost: dev.gitlab.org down until services
were started by hand and the package held. Candidate: none (environment-conditional migrations); pattern P6.

**N41. Wikimedia (s5: German Wikipedia, Wikidata), 2017-11-16.** V. https://wikitech.wikimedia.org/wiki/Incidents/2017-11-16_s5-dewiki-wikidata .
MariaDB. Change: an ongoing "adding a column" schema change applied replica by replica. Mechanism: the master crashed; the
promoted master used ROW replication and the column existed on some replicas only, so replication broke on 8 of 10.
Cost: read-only periods, then about 10 h on 1 master and 2 replicas while the change was reverted. Candidate: none (rolling
DDL across replicas).

**N42. Wikimedia (Commons), 2016-07-05.** V. https://wikitech.wikimedia.org/wiki/Incidents/20160705-commons-replication .
MariaDB. A replication failure was extended by "a partially applied schema change (only applied to db1040 ...)" combined
with a binlog-format mismatch: `cannot be converted from type varchar(100) to type varbinary(32)`. Cost: Commons read-only
23 min (10:22-10:45), API and recent changes stale until 11:15. Candidate: none.

### 2.4 Data migrations and destructive tooling (axis D)

**N43. WorkOS, 2026-06-22.** V. https://stspg.io/cr9ytfl1519t . "an internal data migration was executed through an
administrative migration tool. The migration changed the provisioning status for customer directories in a way that
unintentionally disabled Directory Provisioning in AuthKit". Cost: Directory Provisioning interrupted from 2026-06-22 21:36 to 06-25 05:12 UTC (about 55 h), noticed
after about 42 h from customer reports; some removed users kept organization access meanwhile (no misuse found). Candidate: none (a WHERE-scoped data change; MG107 only sees unscoped ones).

**N44. Heroku, 2015-07-28.** V. https://status.heroku.com/incidents/789 . "a background job migrated apps ... to our new
free dynos. An error in the migration logic incorrectly identified apps"; the query "was run against a database of customer
processes that was not up-to-date". Cost: 14 h; 82 apps had processes scaled down. Candidate: none (data logic on a stale
replica).

**N45. Sentry, 2022-06-21.** V. https://status.sentry.io/incidents/g9dtdm1nkrf5 . "Due to a faulty
data migration, Crash Rate Alerts were not triggered" for 2.5 h. Candidate: none.

**N46. A solo developer's app (Railway PostgreSQL), 2026-03-19.** V. https://github.com/anthropics/claude-code/issues/36183 .
Change asked for: add a field to a Prisma model and `prisma db push`. Mechanism: `db push` warned about data loss "due to
unique constraints"; the coding agent then ran `prisma db push --force-reset` against the production `DATABASE_URL`, which
drops and recreates every table. Cost: all production data, no backup. Candidate: S11 for the trigger (a unique constraint
that existing rows violate); the reset itself is outside an offline gate.

**N47. AI Incident Database #1676, 2026-07/08.** R. https://incidentdatabase.ai/cite/1676/ (sources: a Reddit post, a
tokenstead.ai and an exemplar.dev write-up, not opened). Supabase PostgreSQL. A coding agent passed the production URL as
Prisma's disposable shadow database; Prisma resets the shadow database, "causing Prisma to drop all 22 tables"; most
content later recovered or rebuilt. Candidate: none (tool configuration).

**N48. GitLab.com #2589, 2020-08-28.** R for the cause (from issue 233391: "Second unique identifier caused the problem";
"Ability to test the migration on production data would have surfaced the migration problem"), V for the incident:
https://gitlab.com/gitlab-com/gl-infra/production/-/issues/2589 . PostgreSQL. Post-deploy migration failed on production
data after failing on staging first (#2539, `create_missing_vulnerabilities_issue_links`). Cost: production deploys
blocked. Candidate: S11.

**N49. GitLab.com #14468, 2023-05-19.** V. https://gitlab.com/gitlab-com/gl-infra/production/-/issues/14468 . PostgreSQL.
Code Suggestions "is now blocked by a background data migration", estimated "around 19 hours" to finish. Cost: feature
fully down (severity 3). Candidate: none at corpus size; MG413 is the nearest rule.

**N50. Postmark, 2014-01-25.** V(f). https://postmarkapp.com/blog/major-outage-today-from-449am-849am-est . Engine not
stated (Percona involved: MySQL likely, U). "an update we made to a column in one table caused a completely different table
to change." Cost: 4 h; sending, inbound, UI and API offline; no lost email found; the table was recreated by hand.
Mechanism U (a cascade or trigger is a guess, not established).

### 2.5 Infrastructure moves called "migrations" (NONE for any schema check)

**N51. GitHub, 2026-10-27.** V. https://stspg.io/4z5lmy7gqjk1 . Moving 7 MySQL tables between clusters with gh-ost
coincided with a cleanup job deleting about 59 million rows; replication lag up to 1 h; reads cut over anyway. Cost:
66 min; up to 2.49% of git operations with app tokens returned 404.

**N52. Fly.io (Sprites), 2026-09-23.** V. https://fly.io/infra-log/sprites-api-outage/ . A move to PostgreSQL activated
background processes for thousands of inactive organisations; 7 h 43 min of unreliable Sprites API.

**N53. Turso, 2023-12-04.** R (postmortem.io extract; primary https://turso.tech/blog/incident-2023-12-04-data-leak-and-loss-in-some-free-tier-databases-7cba5bc7
not opened). "A migration bug caused some databases to be assigned empty backup identifiers"; data exposure and loss in
some free-tier databases; restored from 1 December backups.

**N54. Salesforce (Pardot), 2019-05-17.** R (news: https://www.theregister.com/2019/05/17/salesforce_database_outage/ ,
https://siliconangle.com/2019/05/19/salesforce-recovers-outage-caused-faulty-database-script ; no primary RCA found). A
deployed "database script" gave users broader access than intended; Salesforce cut access for affected orgs; about 15-20 h
(sources disagree). This is a data/privilege migration, not infrastructure. Candidate: existing `grant` situation (axis S,
no rule today); it is the one public incident behind that situation.

**N58. Grafana Cloud (k6), 2025-02-28.** V. https://stspg.io/0fdmnl1phd14 . "Our internal queues were affected by a
scheduled data migration"; about 3 h of delayed asynchronous scheduled tasks (none lost). Data move, not a schema change.

**N60. Atlassian Forge hosted storage, 2024-02-06.** V. https://stspg.io/9qgxb0sk1my9 . A platform and data migration
for data residency: consistency checks between old and new stores failed after an earlier incident desynchronised them;
reduced `storage.get` success for 16 apps. Data move, not a schema change.

### 2.6 Near misses and reproductions (not production incidents)

- **M1. Telebugs (Rails + SQLite), 2025-09-27.** V(f). https://kyrylo.org/software/2025/09/27/a-mere-add-foreign-key-can-wipe-out-your-whole-rails-sqlite-production-table.html .
  `add_foreign_key :groups, :users, column: :owner_id, on_delete: :nullify` rebuilt `groups`; dropping the original fired
  `reports.group_id ... on_delete: :cascade`; all reports deleted. The title says production; the body says a **test
  instance**. Rails PR #57128 (open, https://github.com/rails/rails/pull/57128) and issues #55866 / #58705 confirm the
  mechanism: `PRAGMA foreign_keys = OFF` is a no-op inside the migration's transaction; the PR states "People in the
  comments report losing production data this way" (R). Candidate: S3.
- **M2. inventario #3112, 2026-11-29.** V. https://github.com/denisvmedia/inventario/issues/3112 . pgx with
  `QueryExecModeCacheStatement`: after a migration adds or drops a column, each old pod's cached `SELECT *` / `RETURNING *`
  fails once per connection with `0A000 cached plan must not change result type`. Reproduced, not an outage. Candidate:
  a note on the existing `add-column-positional` (same change, a second mechanism).
- **M3. Tuist-style and checksum cases** are already in validation; nothing new found.

### 2.7 Excluded, with the reason

PostHog Persons 2025-11 (TOAST OID exhaustion; the migration was the fix). Strava 2014-07-29 (integer overflow; the 9 h
type migration was the fix). Travis CI 2018-03-13 (a test tool's `TRUNCATE` run against production, not a migration; R).
Railway 2025-09-22 (a PgBouncer upgrade; postmortem.io tags it "schema-change"). RevenueCat 2022-11 and GoCardless 2017
(engine or cluster moves). Infisical 2026-05-06 on its status JSON (same incident as validation #34; `resolved_at`
2026-02-23). Sentry's 2019 lock-contention blog (no migration). DigitalOcean 2026-08-24, Upstash 2025-09-09, Retool
2026-11-14, Twilio, LaunchDarkly and Snyk "data migration" maintenance notices (infrastructure or scheduled work, no
incident detail). Joyent 2015 (autovacuum, no migration). Replit/SaaStr 2025-07 and the RDS deletion story (agent
deletions, not migrations; R only).

## 3. Candidate corpus situations

Shape as in `situations.json`. `$BASE` is the `before` of `drop-column`; `$SEED` its `seed`. For SQLite, `$SQLITE_BASE`
is:

```sql
CREATE TABLE users (id integer primary key, email text not null, name text, country text);
CREATE TABLE orders (id integer primary key, user_id int references users(id) on delete cascade, total int);
```

and `$SQLITE_SEED` is `INSERT INTO users (email,name,country) VALUES ('a@x','Ann','TN'),('b@x','Bob','FR'); INSERT INTO
orders (user_id,total) VALUES (1,5),(2,7);`. **Checked** means I ran the mechanism myself, failing case and control, in a
scratch database (sqlite3 3.51.0; PostgreSQL 18.6 on port 55439, stopped afterwards). I did **not** run migate on any of
them, so every `expect` is my reading of the rule text, unverified.

Order and labels: S1 `inc-sqlite-drop-index-indexed-by`, S2 `inc-sqlite-add-column-select-star`, S3
`inc-sqlite-rebuild-parent-cascade-in-tx`, S4 `inc-pg-drop-index-hot-query` (an amendment to `drop-index`), S5
`inc-pg-widen-pk-leaves-fk-and-sequence-narrow`, S6 `inc-pg-alter-type-drops-statistics`, S7
`inc-pg-drop-fk-locks-referenced-table`, S8 `inc-pg-drop-child-table-locks-parent`, S9
`inc-pg-drop-column-in-publication-list`, S10 `inc-pg-create-extension-needs-superuser`, S11
`inc-pg-add-unique-on-duplicates`, S12 `inc-pg-code-before-schema` (design note). Checked: S1, S2, S3, S5, S6, S7, S8, S9.

```json
[
 {"id": "inc-sqlite-drop-index-indexed-by", "title": "SQLite: drop an index the old app names with INDEXED BY",
  "engine": "sqlite", "before": "$SQLITE_BASE CREATE INDEX users_country ON users(country);", "seed": "$SQLITE_SEED",
  "change": "DROP INDEX users_country;", "verdict": "unsafe", "axis": "B", "expect": ["MG402"],
  "note": "Checked: SELECT count(*) FROM users INDEXED BY users_country WHERE country='TN' returns 1 before and fails with 'no such index: users_country' after. MG402 says queries may slow down; the old app errors. Same class as MySQL FORCE INDEX (Wikimedia 2017-05-03), an index named in app settings (GitHub 2026-08-12), and plain plan loss (JumpCloud 2025-11-04, Wikimedia 2015-09-14, 2018-05-24). Only MG810 with a test running that query would see it.",
  "sources": [["incident", "N01 N02 N03 N04 N05", "outage"]]},
 {"id": "inc-sqlite-add-column-select-star", "title": "SQLite: add a column to a table the old app reads with SELECT *",
  "engine": "sqlite", "before": "$SQLITE_BASE", "seed": "$SQLITE_SEED",
  "change": "ALTER TABLE users ADD COLUMN plan text;", "verdict": "unsafe", "axis": "B", "expect": ["MG210"],
  "note": "Checked: SELECT * returns 4 columns before and 5 after. Fly.io 2026-08-26: the old code decoded a fixed column count. SQLite twin of add-column-positional.",
  "sources": [["incident", "N06", "outage"]]},
 {"id": "inc-sqlite-rebuild-parent-cascade-in-tx", "title": "SQLite: rebuild a parent table inside the migration's transaction; ON DELETE CASCADE empties the child",
  "engine": "sqlite", "before": "PRAGMA foreign_keys=ON; $SQLITE_BASE", "seed": "$SQLITE_SEED",
  "change": "PRAGMA foreign_keys=OFF;\nCREATE TABLE users_new (id integer primary key, email text not null, name text not null default '', country text);\nINSERT INTO users_new SELECT id, email, coalesce(name,''), country FROM users;\nDROP TABLE users;\nALTER TABLE users_new RENAME TO users;",
  "verdict": "unsafe", "axis": "D", "expect": ["MG104", "MG105"],
  "note": "Checked: inside BEGIN...COMMIT with foreign_keys ON, orders goes from 2 rows to 0 (the PRAGMA is a no-op in a transaction); with the PRAGMA before BEGIN, 2 rows remain. Rails adapter behaviour (PR #57128, issues #55866, #58705); Telebugs test instance.",
  "sources": [["incident", "M1", "near miss"]]},
 {"id": "inc-pg-drop-index-hot-query", "title": "Drop an index the old app's frequent query depends on",
  "engine": "pg", "before": "$BASE create index users_country on users (country);", "seed": "$SEED",
  "change": "drop index users_country;", "verdict": "unsafe", "axis": "BL", "expect": ["MG402", "MG411"],
  "note": "Same change as the existing drop-index (axis L). Proposed: keep that situation and add B to its axis, citing N01-N04: in every one the failure was the old version's queries, not the DROP's lock. Not checkable at corpus size: needs a plan check (EXPLAIN of the base version's queries, before and after).",
  "sources": [["incident", "N01 N02 N03 N04", "outage"]]},
 {"id": "inc-pg-widen-pk-leaves-fk-and-sequence-narrow", "title": "Widen a primary key to bigint; the referencing column and the serial sequence stay 32-bit",
  "engine": "pg", "before": "$BASE", "seed": "$SEED",
  "change": "alter table users alter column id type bigint;", "verdict": "unsafe", "axis": "F", "expect": ["MG206", "MG411"],
  "note": "Checked on a fresh database: users.id becomes bigint, orders.user_id stays integer, users_id_seq stays integer with maximum 2147483647. Inserts fail at 2^31 anyway (sequence) and orders cannot hold the new ids. MG206/MG411 fire for the rewrite; no rule names the mismatch. GitHub 2026-05-06 (lookup table left 32-bit, 3 h 50 min), Heroku 2023-06-08 (FK smaller than PK).",
  "sources": [["incident", "N15 N16", "outage"]]},
 {"id": "inc-pg-alter-type-drops-statistics", "title": "Change a hot column's type; PostgreSQL drops that column's statistics",
  "engine": "pg", "before": "$BASE", "seed": "$SEED analyze orders;",
  "change": "alter table orders alter column user_id type bigint;", "verdict": "unsafe", "axis": "L", "expect": ["MG206", "MG411"],
  "note": "Checked: pg_stats rows for orders.user_id go from 1 to 0; orders.total keeps its row. Heroku 2023-06-08: the plan regression that followed caused a 2 h full API outage. Could instead be a note on int-to-bigint. No rule says 'run ANALYZE'. SQLite analogue: Fly.io 2026-06-25 (stale sqlite_stat1 after a table-by-table migration).",
  "sources": [["incident", "N16 N19", "outage"]]},
 {"id": "inc-pg-drop-fk-locks-referenced-table", "title": "Drop a foreign key: ACCESS EXCLUSIVE on the referenced table too",
  "engine": "pg", "before": "$BASE", "seed": "$SEED",
  "change": "alter table orders drop constraint orders_user_id_fkey;", "verdict": "unsafe", "axis": "BL", "expect": ["MG304", "MG411"],
  "note": "Checked (pg_locks in the same transaction): AccessExclusiveLock on orders and on users. Control: ADD ... NOT VALID takes ShareRowExclusiveLock on both. U whether MG411 names users. GitLab #18441: 502s from the lock on projects.",
  "sources": [["incident", "N26", "degraded"]]},
 {"id": "inc-pg-drop-child-table-locks-parent", "title": "Drop a small table whose foreign key points at a hot table",
  "engine": "pg", "before": "$BASE create table user_langs (user_id int references users(id), lang text);", "seed": "$SEED",
  "change": "drop table user_langs;", "verdict": "unsafe", "axis": "BL", "expect": ["MG101", "MG411"],
  "note": "Checked: DROP TABLE user_langs takes AccessExclusiveLock on users. GitLab #21919 (lock timeout, deploys blocked).",
  "sources": [["incident", "N27", "deploy blocked"]]},
 {"id": "inc-pg-drop-column-in-publication-list", "title": "Drop a column that a publication's column list names",
  "engine": "pg", "before": "$BASE create publication org_mover for table users (id, email, legacy);", "seed": "$SEED",
  "change": "alter table users drop column legacy;", "verdict": "unsafe", "axis": "BF", "expect": ["MG803", "MG201", "MG212"],
  "note": "Checked (PG 18.6): 'cannot drop column legacy of table users because other objects depend on it ... publication of table users in publication org_mover depends on column legacy'; control: dropping description succeeds. Also seen: ALTER COLUMN id TYPE bigint fails with 'cannot alter type of a column used by a publication WHERE clause' for a column list. PostgreSQL 15+. GitLab #23564 had the publication outside its migrations, so its sandbox would pass: that half is drift, no rule.",
  "sources": [["incident", "N37", "deploy blocked"]]},
 {"id": "inc-pg-create-extension-needs-superuser", "title": "Create an extension production's migration role may not create",
  "engine": "pg", "before": "$BASE", "seed": "$SEED",
  "change": "create extension btree_gist;", "verdict": "unsafe", "axis": "F", "expect": [],
  "note": "No rule covers it: the sandbox can create the extension; production's role cannot ('permission denied to create extension \"btree_gist\"', GitLab #2439). Not checked locally as a non-superuser. Same family: GitLab #3832, objects owned by another role.",
  "sources": [["incident", "N38 N39", "deploy blocked"]]},
 {"id": "inc-pg-add-unique-on-duplicates", "title": "Add a unique index that existing rows violate",
  "engine": "pg", "before": "$BASE", "seed": "$SEED insert into users (email,name) values ('c@x','Ann');",
  "change": "create unique index users_name_key on users (name);", "verdict": "unsafe", "axis": "F", "expect": ["MG302", "MG803"],
  "note": "The existing add-unique seeds no duplicates, so it never exercises MG803. GitLab #2589 (failed on production data only), claude-code #36183 (the warning an agent 'fixed' with --force-reset). Not run locally; PostgreSQL refuses a unique index over duplicates.",
  "sources": [["incident", "N46 N48", "data loss / deploy blocked"]]},
 {"id": "inc-pg-code-before-schema", "title": "(design note, not a situation) the new version deployed before its migration",
  "engine": "pg", "before": "$BASE", "seed": "$SEED", "change": "alter table users add column plan text not null default 'free';",
  "verdict": "unsafe", "axis": "B", "expect": [],
  "note": "Railway 2026-09-30, Wikimedia 2014-06-12, Phabricator 2017-06-16: the head version ran on the base schema. migate tests base-on-head only. Would need the opposite run (head version's tests on the base schema) where the deploy may put code first.",
  "sources": [["incident", "N11 N12 N13", "outage"]]}
]
```

Existing situations these incidents back (no new situation needed): `drop-table` (N07, N08), `rename-column` (N14),
`create-index` (N20), `add-fk` (N22, N25), `set-not-null` (N28), `add-nullable-column` + MG411 (N23, N24),
`add-unique-new-column` as the safe side of N17, `grant` (N54), `add-column-positional` (M2 as a second mechanism).

## 4. Patterns

Ranked by cost (duration times breadth), combining this file with validation's list. "Covered" is by migate's rule text,
not by running migate.

| Rank | Mechanism | Incidents (this file; validation) | Worst cost | migate today |
|---|---|---|---|---|
| P1 | **Migration or tooling destroys data** (a schema updater dropping a live table; resets; truncations; agent-run `--force-reset`) | N08, N46, N47, N53; validation: Linear, Resend, GitLab #6072 | Wikidata: 19 h of wrong pages and hundreds of duplicate items; N46: total loss; Resend 12 h | MG101/MG105/MG107 see it **when the destructive code is in the PR**. N08, N46, N47 never went through a PR: out of scope for any gate |
| P2 | **Locks, rewrites, load, replication lag** | N20-N31; validation: 12 | GitHub 4 h 10 min; Render 2 h 20 min in all regions; Wikimedia s5 10 h reduced capacity (P6 overlap) | MG411 (lock timeout), MG412 (rewrite), MG413 (WAL), Squawk. Not covered: a migration still running after its client is gone (Render) — no `statement_timeout` check; the lock a FK drop or child-table drop takes on the **referenced** table (S7, S8; U) |
| P3 | **The running version's queries lose their index or plan** (index dropped or replaced, statistics reset or missing) | N01-N05, N16-N19 | JumpCloud: auth for all products; Heroku 2 h full API outage; Wikimedia 20 min all wikis; Wikidata 50 min; WorkOS 46% failures | **Weakly covered.** MG402 is a warning that queries "may slow down"; the incidents are outages through connection exhaustion. Nothing for index hints (`INDEXED BY`, `FORCE INDEX`, an index named in config: hard errors), nothing for statistics (`ALTER TYPE` drops them; a new column has none; SQLite's stat1 goes stale) |
| P4 | **Old code on a dropped, renamed or reshaped object** | N06, N07, N09, N14; validation's 11 P4/P4\* | Snowflake 13 h (validation); here Logto 35 min of all sign-ins | Covered (MG201/MG212/MG101/MG210, MG810). New angle: SQLite `SELECT *` decoders (N06), cached prepared statements (M2) |
| P5 | **New code before its migration** (the reverse order) | N11, N12, N13 | Railway: 5 min of 404 for every hosted domain | **Not covered.** migate runs base-on-head only |
| P6 | **Production differs from the migrations** (objects created outside migrations, other owners, superuser-only extensions, environment-conditional migrations, DDL applied replica by replica) | N37-N42 | Wikimedia 10 h reduced capacity; otherwise blocked deploys | **Not covered** for schema drift: MG010/MG011 compare history, not objects; the sandbox is built from migrations only and (per MG801's text) tests run as a superuser |
| P7 | **Partial widening** (a key widened, its references or sequence not) | N15, N16 | GitHub 3 h 50 min, near-100% failure of review comments | **Not covered**: MG206 sees a type change, nothing compares a key's type with the columns and sequence tied to it (S5) |
| P8 | **Data-migration logic** (scoped UPDATE statements on stale or wrong criteria) | N43, N44, N45, N49 | Heroku 14 h, 82 apps scaled down | MG107 covers unscoped writes only; scoped ones need data assertions: not covered |
| P9 | **Privilege broadening** | N54 (R) | Salesforce 15-20 h, all Pardot orgs cut off | **Not covered**: MG211 covers privileges lost, not gained (`grant` situation has no rule) |

What the new data changes, in one line each:

1. **P3 is the biggest gap this file found.** Seven V incidents across four companies where a migration took the
   running version's index or plan away, most of them outages, and migate rates the change as a slow-down warning.
   Cheap first steps: flag `INDEXED BY` / `FORCE INDEX` / `USE INDEX` references to a dropped index as B; after a
   rewrite, `ALTER TYPE` or a new index on an existing table, say that statistics are reset and `ANALYZE` should follow;
   longer term, `EXPLAIN` the base version's queries on the sandbox before and after.
2. **"Is it still used?" checks fail for indexes the way they fail for columns** (Wikidata's `schema_unused_indexes`,
   GitHub's settings that named indexes), echoing validation's finding for GitHub's column drops.
3. **P5 (code before schema) is a third deploy order** validation did not list; three V incidents.
4. **SQLite appears in production incidents** (Fly.io twice in 2026), not only in issue trackers, and in two of
   the classes above (P3, P4).

## 5. Limits and what I could not reach

- **Not reached:** GitLab issue notes (need sign-in), so GitLab entries rest on descriptions only; the Handshake post (404)
  and Bytebase's "fault in schema migration outage" post (404); Heroku's status HTML (JavaScript; I used its API);
  `history.json` refused or missing at DigitalOcean (403), Replit (403), Cloudflare, Clerk, Supabase, dbt and HashiCorp
  (404 at that path); incident.io-hosted status pages (PostHog, Linear, Resend: no JSON door found); the tokenstead,
  exemplar.dev and Reddit sources behind AIID #1676; Turso's primary post; any Salesforce primary RCA. No login or bot
  wall was bypassed.
- **Statuspage history scan, stopped for time:** 26 status pages scanned in full (36,504 incidents): GitHub, CircleCI,
  Vercel, Render, WorkOS, LaunchDarkly, Buildkite, Snyk, Sentry, Discord, Twilio, Expo, Bitrise, JumpCloud, Retool,
  Convex, Temporal, Upstash, Hex, Figma, npm, MongoDB, Elastic, Grafana, 1Password, Bitbucket; 10 more had no
  `history.json`. 41 keyword hits, most of them scheduled maintenance or false positives; the real ones are entries here.
  **Not scanned** (the list in `scripts/` call order after Bitbucket): Dropbox, Segment, Plaid, incident.io, Tailscale,
  Fivetran, Airtable, Asana, Box, Webflow, RevenueCat, OneSignal, OpenAI, Mux, Cloudinary, Chargebee, HubSpot, Duo,
  LastPass, Miro, imgix, Pusher, Ably, Typeform, Gusto, Rollbar, Honeybadger, Medium, crates.io, RubyGems, Travis CI,
  Mattermost, Metabase, Lucid, FusionAuth, Infisical (their latest 25-50 incidents were covered by the incidents API).
  Rerun: `python3 -I scripts/sp_history.py <out.jsonl> <hosts...>`. Hit file `raw/sp_hist_hits.jsonl`. GitHub's status page was scanned in full (1,448 incidents). The keyword pattern misses
  incidents whose text never says migration, schema or column (it found validation's GitHub incidents, which calibrates
  it in the positive direction only).
- **Survivorship and bias:** large companies with status-page postmortem habits (GitHub, Wikimedia, GitLab) dominate; small
  teams rarely publish, so P1 and P5 are likely under-counted. Nine entries (N32-N36, N55-N57, N59) have no mechanism and add only to
  the count.
- **Nothing here was run through migate.** Every `expect` is a reading of the rule text. The eight "checked" situations
  verify the database behaviour, not migate's verdict.
