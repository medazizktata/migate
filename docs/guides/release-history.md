# Checking production's history at release

`migate history` runs at release, before migrating. It needs read access to production's migration history table and
nothing else.

At release, before migrating, `migate history` compares what production's history table records with the repository
and the ledger: a migration production ran that the repository lacks (MG010), one no release recorded (MG011), and one
the ledger records that production lacks (MG012). The release job reads production with its own read-only
credentials; migate only runs the command and reads one migration per line, and hides the credentials in any URL it
prints. Any client that prints the migrator's history query one row per line works (`psql`, `sqlite3`, or
`wrangler d1 execute --remote` with its JSON reduced to names); for PostgreSQL and Payload:

```sh
migate history --history-command 'psql "$PROD_URL" -XAtc "SELECT name FROM payload_migrations WHERE batch <> -1"'
# Cloudflare D1, through Wrangler's own client (tested with --local; not yet run against a production database):
migate history --history-command 'npx wrangler d1 execute DB --remote --json \
  --command "SELECT name FROM payload_migrations WHERE batch <> -1" \
  | jq -r "if type == \"array\" then .[0].results[].name else error(.error.text) end"'
```

Wrangler reports a failure as a JSON object rather than rows, so the filter turns it into Wrangler's own message.
D1's `database_id` must be the real one: a committed placeholder reaches no database (Cloudflare error 7404).

Exit codes are those of `migate check`: 0 clean, 2 errors found, 3 could not check.
