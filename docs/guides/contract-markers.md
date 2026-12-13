# Accepting an intended change

Some breaking changes are deliberate: the contract step of expand/contract drops what the running app stopped using.
A marker in the migration accepts one finding, with the reason a reviewer reads.

An intended breaking change (the contract step of expand/contract) is accepted by a comment in the new migration, naming
one rule and one object, with a reason:

```sql
-- migate: contract drop-column users.legacy -- the app stopped using it in v42
ALTER TABLE users DROP COLUMN legacy;
```

The finding stays in the report as a note. A marker with no reason, or only a placeholder such as `<reason>` copied
as it was printed, one that matches nothing, or one that matches several objects (`users.legacy` when two schemas each drop one: write `public.users.legacy`) is an error (MG901), and
nothing accepts a failing old-version test.

Under `--strict`, the same marker accepts a lock, a table rewrite or a dropped index you reviewed; the object is the
one the finding names:

```sql
-- migate: contract MG414 public.users -- 200 rows, built in a moment
create index users_email on users (email);
```

## Removing a check

A change that removes the `[sandbox]` section from `migate.toml`, or its `test`, is an error (MG801). When that is
meant, the same change adds a line with the reason to that file; a marker an earlier change left there does not count:

```toml
# migate: contract not-checked sandbox -- the database moved to another repository
```

For `test` alone, the object is `sandbox.test`.

## Triggers

Triggers a migration adds or changes, disabling one included and, on PostgreSQL, a new body for the function one
executes, are always errors (MG503, MG504): nothing migate can see proves the running app never writes what a new
trigger refuses. Not the rows the database already holds, either: a migration that fills a new column and then requires
it passes every stored row and refuses every insert from the old app. When stored rows would already be refused, the
error says how many. Each trigger error prints the marker that accepts it, ready to copy; the reason is the reviewer's
answer to the one question that matters, and the printed `<why ...>` left in place is MG901:

```sql
-- migate: contract add-trigger users.need_tenant -- the old app has sent a tenant on every insert since v41
```

The marker is read in any comment style, so a TypeScript migration (Payload, Drizzle) uses `//`.

## A project's own record and markers

A project that already keeps its own record of deployed migrations, as `{name: sha256 of the file}`, can have migate
read and extend that record instead of keeping a second ledger. That format holds no code-only hash, so any edit to a
recorded migration is MG001, a comment-only one included. A project that already marks its contract steps its own way
can have migate take that marker too: a migration holding `// CONTRACT: <why>` accepts its findings at known lines, as
one `migate: contract` marker per finding would; a reason that is only `<...>` accepts nothing. A failing old-version test, a failed run and the migration record are
never accepted.

```toml
ledger = "db/deployed.json"
ledger_format = "sha256"
[sandbox]
contract_marker = "CONTRACT"
```
