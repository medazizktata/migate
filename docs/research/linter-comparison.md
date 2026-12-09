# migate beside a linter, on real release histories

Date: 2026-12-09. The question both reviewers of `validation-2.md` proposed: with a free linter already on, what does
migate catch that the linter does not, and what does it cost in false alarms?

## What was run

Two open-source TypeScript apps on PostgreSQL, release by release (`corpus/projects/`, pinned commits): **Documenso**
(Prisma, v1.2 to v2.22) and **LobeChat** (Drizzle, v1.10 to v2.3). 187 pairs of consecutive `x.y.0` releases, 65 of
which changed the schema. For each, migate (at `17aa991`) compared the two schemas on a throwaway database, and Squawk
2.74.0, with its default rules, read the files the release added.

**This is migate's schema diff only, not its primary check.** No app's tests were run, so MG810 had nothing to say.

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
| only what a foreign key does on delete changed, to `CASCADE` or `SET NULL`: nothing the older code writes is refused | Documenso v1.3, v1.5, v2.9 | yes, from the schema: a false alarm to fix |
| dropped, but the older code never used it | Documenso v1.10; LobeChat v1.23, v1.29, v1.143 | with the code (MG212) or tests |
| a default changed | Documenso v1.9 | no: a change of meaning |
| narrowed, and only a long value would fail | LobeChat v1.129, v1.133 | no: depends on the data |
| rows deleted on purpose, then a unique index | LobeChat v1.13 | no: a question for the author |
| the replay ran a leftover file Drizzle's journal does not list | LobeChat v1.147 | a limit of the replay, not of migate |

Squawk flagged 8 of these with a compatibility rule, and one release migate rightly left alone (Documenso v1.8: two
columns added and dropped between the same two releases).

## What this does not show

- **Breaks both tools missed.** Releases neither flagged were not read, so 14 is a floor and no recall is claimed.
- **What the primary check adds.** Whether the older version's tests clear the false alarms, or find breaks no schema
  shows, is the next measurement, and the one the product's case rests on.
- **Blind judgement.** The verdicts were made knowing both tools' output, by one reader. The two breaks run on a
  database are certain; "never used" rests on searching the code.
- **Patch releases** between two `x.y.0` are merged into one step. Two projects are not a sample of all.
- **The yearly rate and the CI minutes** the question also asked about.
