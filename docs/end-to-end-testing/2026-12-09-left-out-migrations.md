# A migration the tool leaves out, and what real tools record (2026-12-09)

Run 18. migate now compares the tool's history with the migration files after each migrate run (MG804). The risk of
that check is a false refusal: a real tool that records its migrations another way than migate reads them would make
every run of it exit 3. So each case has two migrations at the base and one on the branch, run by the real tool: Supabase
CLI 2.121.0, Wrangler 4.172.1, dbmate 2.39.0, Prisma 6.19.3, Drizzle Kit 0.31.11, Django 5.2.20; macOS.

| Tool | Case | History accepted | Exit |
|---|---|---|---|
| Supabase, PostgreSQL | add a column | yes | 0 |
| Wrangler, SQLite (local D1) | add a column | yes | 0 |
| dbmate, PostgreSQL | add a column | yes | 0 |
| Prisma, PostgreSQL | add a column | yes | 0 |
| Drizzle, PostgreSQL and SQLite | add a column | yes | 0 |
| Drizzle, SQLite | a journal time older than the last one run, with `out_of_order = "allow"` | **no: Drizzle exits 0 and never runs it** | 2 (MG004; MG804 names it too) |
| Django, SQLite | add a column | yes | 0 |
| Django | the app's label is not its folder's name | yes | 2 (MG005, below) |
| Django | a migration added to an app that is not installed | said: MG801 warning | 0 |
| Django | a squashed migration added, or already at the base | yes | 2 (MG005, below) |

**Found on the way, not fixed here:** MG005 reports "several heads" for a Django squash whose replaced files are still
there, and for an app whose label is not its folder's name. migate reads neither `replaces` nor the label.

Not covered: Rails and Payload (their history tables matched the files in run 10, `2026-11-21-history-on-real-tools.md`),
the real tools on MySQL (the test suite's stand-ins run there), Linux.
