# Rehearsing on a copy of production

`migate rehearse` runs the migrations production has not run yet on a copy of production, in the release job. Unlike
`migate check`, whose throwaway database holds only seeded and test rows, it meets production's real rows and sizes:
a migration that would fail on them fails here (MG803), rows and values it would lose are counted (MG105, MG106), a
table it empties or a column it overwrites with one literal is read from its SQL (MG107), and it says how long the
migrations took. The base version's tests do not run on the copy (they would write into production's rows); they
stay in `migate check`.

It is opt-in, PostgreSQL only, and needs the release job's access to make a copy. Pull-request CI should never hold
that access.

## Configuration

`migate rehearse` reads `[sandbox]` for the project's migrate command, its environment and `setup`, as `migate check`
does, and `[rehearsal]` for the copy:

```toml
[rehearsal]
copy = "./make-copy.sh"        # makes the copy; its last line of output is the copy's URL (postgres://...)
set_aside = "./save.sh"        # optional, with put_back: save the copy's state before the migrations
put_back = "./restore.sh"      # optional: return the copy to that state afterwards
destroy = "./drop-copy.sh"     # removes the copy, also when the run fails or is interrupted
data = "masked"                # or "unmasked", which needs unmasked_reason
```

- The four commands run in the project's root (as given to `--root`), with migate's own environment (your provider's
  credentials) and `MIGATE_URL` set to the copy's URL. The project's migrate command gets the `[sandbox]` environment, with `{url}` the copy's URL.
- The copy must be complete and of one moment: a restored backup, a database branch, a snapshot's clone. A copy that
  reads from production as it goes cannot run the migrations' DDL, and mixes moments.
- It should run production's PostgreSQL major and extensions; the roles live in the server, so a copy of one
  database brings none.
- `destroy` is recorded once `copy` has printed the URL, before the migrations run, so an interrupted rehearsal, or the
  next migate run after a killed one, still removes the copy. If `destroy` fails, the rehearsal exits 3 and says so,
  and a killed run's record is kept for the next run to try again. A run killed while `copy` itself runs leaves a copy
  with no record: remove it yourself. Without `destroy`, the copy is left for you.

## The data rule

A copy of production holds personal data, and every command and tool that reads it sees that data: a coding agent
reading rows sends them to its model provider. `data = "masked"` says the copy's personal data is replaced. A copy of
real rows needs `data = "unmasked"` and an `unmasked_reason`, which migate prints at every run; without a reason it
refuses to make the copy.

## A recipe: a restored backup on a server you control

With production's backup restored once into a database named `migate` on a server of your own, each rehearsal takes
a template copy of it. Replace `<admin>` with a superuser URL to `template1` on that server and `<server>` with the
same URL without a database (`postgresql://user:password@host:5432`):

```toml
[rehearsal]
copy = "psql -XAtq '<admin>' -c 'create database rehearsal_copy template migate' && echo '<server>/rehearsal_copy'"
destroy = "psql -XAtq '<admin>' -c 'drop database rehearsal_copy with (force)'"
data = "masked"
```

These are the commands migate's own end-to-end tests run.

A platform that offers database branches or snapshots works the same way: its command that makes a branch goes in
`copy`, its delete in `destroy`, and its save and restore, if any, in `set_aside` and `put_back`.

## What it reports

The copy's migration history is compared with the repository and the ledger (MG010-MG012), then the pending
migrations' findings follow, with their duration on the copy in the summary line. Exit codes are those of
`migate check`: 0 clean, 2 errors found, 3 could not rehearse.
