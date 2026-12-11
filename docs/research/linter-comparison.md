# migate beside a linter, on real release histories

Date: 2026-12-09. The question both reviewers of `validation-2.md` proposed: with a free linter already on, what does
migate catch that the linter does not, and what does it cost in false alarms?

## What was run

Two open-source TypeScript apps on PostgreSQL, release by release (`corpus/projects/`, pinned commits): **Documenso**
(Prisma, v1.2 to v2.22) and **LobeChat** (Drizzle, v1.10 to v2.3). 187 pairs of consecutive `x.y.0` releases, 65 of
which changed the schema. For each, migate (at `17aa991`) compared the two schemas on a throwaway database, and Squawk
2.74.0, with its default rules, read the files the release added.

**This first part is migate's schema diff only, not its primary check.** No app's tests were run, so MG810 had nothing
to say. The primary check was then run on LobeChat's releases and on some of Documenso's: see the two sections on it
below.

A release counts as a **break** when the older release's own code runs a query the newer schema refuses, as it would
while both versions serve traffic. An install that stops the app to upgrade is not affected. Neither project was found
to promise otherwise, so these are not bugs in them. The main session read the older code for each flagged release; for
two of them it ran the older query on both schemas.

## Result, by release

| | migate (errors) | Squawk (its 12 compatibility rules) | Squawk (any rule) |
|---|---|---|---|
| Releases flagged, of 65 | 26 | 23 | 62 |
| Of the 14 breaks found, flagged | 14 | 14 | 14 |
| Flagged, no break found | 12 | 9 | 48 |
| Findings | 208 | 217 | 5,686 |

1. **At the level of "look at this release", the linter does as well.** migate's schema diff flagged no broken release
   that Squawk's compatibility rules left alone. A team that reads those rules closely gains little from the diff alone.
2. **The linter often flags the right line for another reason.** In 5 of the 14, Squawk's words for the statement that
   breaks the older app are about locking, or general. Four make a column required (Documenso v1.6, v2.0, v2.22;
   LobeChat v1.72), where it says that `NOT NULL` "blocks reads while the table is scanned"; migate says that the
   running app's inserts fail (MG203). In the fifth (LobeChat v2.3), a replaced primary key breaks an
   `ON CONFLICT`, and Squawk's finding on it is `ban-drop-constraint`, one of 2,661 findings in that release.
3. **Breaks like these ship.** 14 of 65 releases with a schema change, in two projects. The commonest shape is
   a new required column whose default is absent or dropped.

Run on both schemas, the older release's query passes before and fails after:

| Release | Older version's action | Error |
|---|---|---|
| Documenso v2.21 to v2.22 | create an organisation | `null value in column "envelopeContentCount"` |
| LobeChat v2.2 to v2.3 | save an AI provider's settings | `no unique or exclusion constraint matching the ON CONFLICT specification` |

## The releases

**Breaks (14).** Documenso: v1.3 to v1.4, v1.5 to v1.6, v1.11 to v1.12, v1.12 to v1.13, v1.13 to v2.0, v2.11 to v2.12,
v2.12 to v2.13, v2.21 to v2.22. LobeChat: v1.11 to v1.12, v1.71 to v1.72, v1.143 to v1.144, v1.145 to v1.146, v2.1 to
v2.2, v2.2 to v2.3.

**migate flagged, no break found (12).**

| Why | Releases | migate could tell? |
|---|---|---|
| only what a foreign key does on delete changed, to `CASCADE` or `SET NULL`: nothing the older code writes is refused | Documenso v1.3, v1.5, v2.9 | yes for v1.3 and v2.9, now warnings; v1.5 no, see below |
| dropped, but the older code never used it | Documenso v1.10; LobeChat v1.23, v1.29, v1.143 | with the code (MG212) or tests |
| a default changed | Documenso v1.9 | no: a change of meaning |
| narrowed, and only a long value would fail | LobeChat v1.129, v1.133 | no: depends on the data |
| rows deleted on purpose, then a unique index | LobeChat v1.13 | no: a question for the author |
| the replay ran a leftover file Drizzle's journal does not list | LobeChat v1.147 | a limit of the replay, not of migate |

Since 2026-12-11 a changed `ON DELETE` alone is a warning, unless the schema holds something that can refuse a delete
the old action let through. Replayed on Documenso's releases, v1.3 and v2.9 exit 0 and its eight breaks still exit 2.
v1.5 stays an error: deleting a recipient now deletes their fields, and `Signature_fieldId_fkey` (`RESTRICT`) refuses
that for a signed field. Run on its schema, the delete passes when the signature belongs to the same recipient, whose
own cascade removes it; only the rows can say so, not the schema.

Squawk flagged 8 of these with a compatibility rule, and one release migate rightly left alone (Documenso v1.8: two
columns added and dropped between the same two releases).

## The primary check, on LobeChat

Date: 2026-12-10, migate at `bb2b784`. For each of LobeChat's 35 releases with a schema change: the older release's
own database tests (146 to 2,339 of them, real queries through its data models), run by migate against the newer
release's schema. Real Drizzle, PostgreSQL 18 with pgvector. Tests that fail on the older release's own database were
left out first, most of them for needing the `pg_search` extension.

| | Releases | The older tests |
|---|---|---|
| Breaks found by reading | 6 | fail on all 6 |
| Flagged, no break found by reading | 6 | pass on 5, fail on 1 |
| Flagged by neither tool | 22 | pass on all 22 |
| Flagged by migate for a leftover file (a limit of the first replay) | 1 | pass; migate is clean with the real journal |

1. **The primary check found no break that the linter had left alone.** On this project migate's schema errors and
   Squawk's compatibility rules point at the same 12 releases, and the tests added none. A team that reads
   those rules closely would have looked at every broken release.
2. **What it adds is proof and fewer false alarms.** For each real break it names the query that fails: in v1.72 the older
   version can no longer create a user. The tests passed on 5 of the 6 alarms with no break behind them. migate still
   exits 2 on those, by design: passing tests do not soften a schema error.
3. **It has false alarms of its own.** In v1.29 the 26 failures all come from the tests' clean-up of a table the app never
   uses. In 3 more releases (v1.119, v1.143, v1.145) a flaky test failed once on the new schema and MG810 blamed the
   migration; run again alone, all three passed. In v1.119 that test had failed on the old schema too. migate now
   repeats a failed run itself (`861027d`). Rerun with that, the 6 breaks fail both times with the same counts, and
   v1.119 flaked again for real: a warning and exit 0, where it was exit 2.
4. **It is cheap here:** 41 s to 5 min a release, median 100 s, with the dependencies already installed.

## The primary check, on Documenso

Date: 2026-12-10, migate at `b93e401` with the repeat above, on a Linux box: each older release's own app, started on
the sandbox, and those of its API tests that pass on its own schema. Its browser tests were not run, and releases
before v1.11 have almost only those.

| Release | Read as | The older tests | What broke |
|---|---|---|---|
| v1.11 to v1.12 | break | never ran: the migration itself failed (MG803) | rows the older app writes, see below |
| v1.12 to v1.13 | break | fail twice | the older version cannot create an organisation |
| v1.13 to v2.0 | break | fail twice, all 124 | the same |
| v2.8 to v2.9 | false alarm | pass, all 317 (3 after Playwright's own retry) | nothing: the one error was a changed `ON DELETE` (MG303), since made a warning |
| v2.11 to v2.12 | break | fail twice, 337 of 341 | the older version cannot create an organisation |
| v2.21 to v2.22 | break | fail twice | the same |

The runs agree with the reading on all six. In four of the five breaks the older version fails on the same mistake: a
required column with no default, on a table it writes when it creates an organisation (`OrganisationClaim` three times,
`OrganisationGlobalSettings` in v1.13). The schema diff reports those too (MG203).

**v1.12 is a bug no linter could have found.** Its migration gives a team an organisation only if the team is personal or
a subscription covers it. With billing off, as on a self-hosted install, the app creates teams without one, and the
migration stops on `null value in column "organisationId" of relation "OrganisationGroup"`. The rows that show it came
from Documenso's own tests. Users met the same error in the same migration from the day after the release:
[documenso#1880](https://github.com/documenso/documenso/issues/1880), 31 comments. Squawk flags the release, but reads
only the file: nothing it says is about rows. migate's schema diff alone missed it too, since that replay had no rows.

The runs also found a false alarm in migate, fixed in `8fa00e2`: an insert with over 100 values was an MG814 error.

## Should passing tests soften a schema error?

Asked because the tests passed on 5 of LobeChat's 6 alarms with no break behind them. **No:**

1. **The tests cannot answer what most of those alarms ask.** v1.13 deletes every row of a table. v1.129 and v1.133 narrow
   text columns, which fails on long values only production has. v1.23 and v1.143 drop tables and columns with their
   data. Old tests passing says the older code still runs, not that the data may go.
2. **A pass can hide a real break.** A required column was added to `api_keys` in LobeChat v1.132, a table the app
   writes and its tests do not. All 504 tests passed, though the app could no longer create an API key. MG203 was the
   only error.
3. **That gap is ordinary.** Of the tables LobeChat's code inserts into, its tests left out 0 to 42% (median 20%, 14
   releases). Documenso's API tests left out 17 of 44 (v2.11), 19 of 40 (v1.12) and 24 of 50 (v2.21).

What removes false alarms without that risk is the schema itself: 3 of the 12 are a changed `ON DELETE` action, and 2 of
them are provably harmless to the older code's writes and deletes. Those are now warnings.

## What this does not show

- **Breaks both tools missed.** Documenso's releases that neither flagged were not read or tested, so 14 is a floor.
- **What the primary check adds elsewhere.** LobeChat's runs cover its database layer only: not its pages, jobs or raw
  SQL outside the models. On Documenso six releases were run here, and v2.13's break was caught earlier
  (`docs/end-to-end-testing/2026-11-24-documenso-own-tests.md`); the rest were not.
- **Breaks no schema shows** (a trigger, a rewritten value, a permission): none turned up in these 35 releases, so this
  says nothing about how well either tool finds them.
- **Blind judgement.** The verdicts were made knowing both tools' output, by one reader. The two breaks run on a
  database are certain; "never used" rests on searching the code.
- **Patch releases** between two `x.y.0` are merged into one step. Two projects are not a sample of all.
- **The yearly rate and the CI minutes** the question also asked about.
