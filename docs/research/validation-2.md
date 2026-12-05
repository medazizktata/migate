# Validation, second round: is migate 0.2.0 worth adopting, and for whom?

Date: 2026-12-06. The owner asked for other agents to judge the product's validity and use cases, now that 0.2.0 ships
on Homebrew, npm and as a GitHub Action.

**How this was made.** Two reviewers ran in parallel, on different model families, with opposite jobs. **Codex (GPT)**
made the strongest case against adoption. **A Claude agent** mapped who would get value, counted public incidents, and
tried 0.2.0 as a first-time user on a Drizzle + SQLite project. Neither could read `docs/research/`, the transcript or
the backlog, so neither saw `validation.md`'s verdict. Both were read-only, used no browser and contacted no one. The
main session then re-checked the claims below that would change a decision.

**Labels.** **V** checked by the main session at the source on 2026-12-06. **R** relayed from a reviewer, who cites
its source. **U** unknown.

## 1. Verdict

**The problem is real; the product's reach and the cost of using it are the open questions, not the idea.**

1. **The two blind reviews reproduce `validation.md`'s core finding independently.** Old code meeting a new schema
   causes costly incidents: GitHub twice in August 2025 (V: "our ORM continued to reference the dropped column"),
   Snowflake in December 2025 (V: "a backwards-incompatible database schema update"), Bitmovin's column rename in July
   2026 (V), Buildkite's LLM-added `safety_assured` in May 2026 (V). Most migration incidents are still locks and
   timeouts: GitLab's `RootCause::DB-Migration` label holds 103 issues (V, API count), of which the reviewer puts at
   most 2-3 in the old-code class by title (R).
2. **How often this hits an ordinary team is unknown** (U). Both reviewers found serious cases and no denominator.
3. **The cost of the distinctive check is the main adoption barrier.** It needs tests that hit the database, seeds,
   a ledger committed after each deploy, and CI minutes (3.5-6 min on one app, the project's own figure). Free framework
   linters (strong_migrations 2.8.0, django-migration-linter 7.0.0, Squawk 2.74.0) already stop the common dangerous
   operations statically (R, versions from registries).
4. **The fit today is narrow:** JS/TS teams on Drizzle, Prisma, Payload or D1, with SQLite, D1 or PostgreSQL, rolling
   or gradual deploys, and database-touching tests. Rails and Django teams gain less over their linters. Flyway,
   Liquibase, Alembic, goose, golang-migrate, Laravel, .NET, Knex/TypeORM, MariaDB and SQL Server teams cannot use it
   (V: eight migrators, compiled in).
5. **No free tool found runs the live version's code against the migrated schema.** The closest is DbProof (hosted,
   sign-in, beta), which predicts from production's schema and statistics (R). Atlas 1.4 tells the user to "verify that
   no deployed application version still references" a dropped column (R) rather than checking it.
6. **The better question, which both reviewers proposed independently:** for a team with overlapping deploys and its
   framework's linter already on, how many breaking migrations a year does migate catch that the linter and normal CI
   miss, at what cost in markers, ledger commits, CI minutes and false blocks? (Task: measure it on real repos.)

## 2. Defects and wrong statements the review found

| Found | State |
|---|---|
| `docs/product.md` said Atlas "replaces your migration tool"; Atlas works on Flyway, Liquibase, golang-migrate, goose and dbmate directories (V, atlasgo.io) | Fixed, 2026-12-06 |
| `docs/product.md` listed Flyway as supported and a pip package as available; neither exists (V: PyPI 404, no migrator file). It said no npm package; there is one | Fixed, 2026-12-06 |
| `init` writes `npx --yes pnpm@<v> install`, and Drizzle's migrate is `npx --no drizzle-kit migrate`; npm 11 refuses both when `package.json` names pnpm under `devEngines` (V: `EBADDEVENGINES`, npm 11.19.1). A first check then exits 3 | Open task |
| `--strict` promotes only "not checked" findings; lock, index and result-shape warnings still exit 0 (V: `check.rs`, `fn strict`) | Open task, owner's decision |
| A correct expand/contract drop exits 2 on MG201 and the output does not mention the contract marker (R, reviewer's run) | Open task, reproduce first |

## 3. What first contact looked like (R, the reviewer's run)

`migate init` took 0.17 s and found the tool, engine and test command. Three setup failures, each correctly exit 3,
came before the first real check; two were the `npx` defect above. After that, a code-only change passed in 7.9 s and
a dropped column the deployed code still wrote failed in 6.8 s with MG201, MG212 (naming `src/schema.ts:5`) and MG810
(the failing INSERT), which the reviewer called excellent output. Estimated human time to a first green run: 15-30
minutes (U, an estimate). Not exercised: interactive `init`, PostgreSQL, MySQL, Rails, Django, Prisma, the Action.

## 4. Where it does not fit (R unless marked)

Teams without database-touching tests (MG810 is "not checked", every drop needs a marker); several services sharing one
database (one repository's code and one live version are checked, V: `docs/product.md`); desktop, mobile and embedded
SQLite apps; slow integration suites (up to three runs per check, V: docs); risk-averse adopters of a 16-day-old,
one-maintainer project with no stars yet.

## 5. What would change this verdict

An independent incident census across status pages 2023-2026; a run on real mid-size Prisma or Drizzle PostgreSQL
repositories counting catches against false blocks; evidence that teams will commit the ledger after each deploy;
migrators loadable from the project (Flyway, Alembic, goose).

## 6. What the briefs pushed toward

Codex: "toward redundancy, coverage limits and operating costs; it discouraged adoption optimism." Claude: "toward
named incidents and hands-on first contact"; the GitLab counts are recounted independently and match `validation.md`'s
direction (101 then, 103 now).
