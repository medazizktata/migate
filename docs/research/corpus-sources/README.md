# Sources for a better corpus

Date: 2026-11-30. The corpus (`../../../corpus/`) started from seven tools' test suites: what other tools believe,
not what breaks. These reports look for situations and incidents elsewhere, one kind of source each, written by
research agents and reviewed by the main session. Each claim is labelled **V** (the agent read the primary source or
ran it), **R** (relayed from a secondary source) or **U** (unknown).

| File | Source | Candidates |
|---|---|---|
| `incidents.md` | 60 public incidents and postmortems caused by migrations, beyond the 41 in `../validation.md`; Statuspage histories, Wikitech, GitLab's tracker | `candidates/incidents.json` (12) |
| `schema-histories.md` | Datasets of real schema histories and migration folders, for a false-positive run | `candidates/schema-histories.json` (17) |
| `practitioner-rules.md` | Rule sets and guides beyond the seven harvested tools: GitLab, pg_ha_migrations, safe-pg-migrations, pgroll, gh-ost and others; a hazard matrix against migate's rules | `candidates/practitioner-rules.json` (26) |
| `engine-docs.md` | PostgreSQL 11-19 and SQLite documentation and release notes: lock levels, rewrites, behaviour that differs by version | `candidates/engine-docs.json` (30) |
| `papers-books.md` | Papers and books: schema-change taxonomies (Refactoring Databases, PRISM++, Qiu/Li/Su), F1's online schema change, upgrade-failure studies; a coverage check | `candidates/papers-books.json` (20) |

**The candidates are not in the corpus yet.** They share its shape (`situations.json`) and no id with it. How far
each was checked differs: `papers-books.json` was run through migate (at fc62c5e, PostgreSQL 18.6, without Squawk);
`practitioner-rules.json` and `schema-histories.json` were applied to PostgreSQL 18.6 or SQLite 3.51.0, with their
old-app tests passing before the change and failing after, but not run through migate; `incidents.json` checked
each mechanism on a scratch PostgreSQL 18.6 or SQLite 3.51.0 but not through migate; `engine-docs.json` comes from
the documentation alone, and adds `pg_versions` and `by_version` because the corpus has no version axis. Their
expected rules are each agent's reading of `crates/core/src/rules.rs`. Adopting one means running it with
`corpus/run.py`, reading the result, and committing it with the baseline.

## Checked by the main session

- Mattermost's migrations README says they "must ALWAYS be backwards compatible until the last ESR" (read it).
- The Rails "column still used" pattern, `ignored_columns.*\b{column}\b` in `crates/migrators/migrators/rails.toml`,
  does not match GitLab's `ignore_column :x, remove_with:` form (read the code).
- The PostgreSQL reader skips internal triggers (`not tgisinternal`), so a `DISABLE TRIGGER ALL` that turns off
  foreign-key enforcement goes unseen (read the code).
- The corpus classifier dropped every MG810, so a failing old-app test never counted (confirmed and fixed in
  `corpus/run.py`).
- GitLab's production tracker holds 102 issues labelled `RootCause::DB-Migration` (`x-total: 102` from its API), and
  #23564 (2026-11-23) is a post-deploy migration that failed with DependentObjectsStillExist.

Everything else in these files is the agents' work, relayed.
