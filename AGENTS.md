# migate: rules for agents

migate is an offline release gate for database migrations (Rust, Apache-2.0). Its exit code decides whether a deploy
goes ahead, so the worst bug it can have is a pass it did not earn. This file holds the rules and the commands. The
how and the why, with recipes and the traps already met, are in [`docs/agent-guide.md`](docs/agent-guide.md).

## Commands

```sh
bash scripts/check.sh            # every check, as CI's main job runs it (or: just check). Run before reporting done.
cargo test -p migate --test cli <test_name> -- --exact     # one end-to-end test
cargo test -p migate-core <test_name>                      # one core test
cargo run -q -p migate -- rules [MG105]                    # every rule, or one, with what it risks and means
just fmt && just lint            # format; clippy with -D warnings
just hooks                       # once per clone: pre-commit, commit-msg and pre-push checks
just doctor                      # the Rust tools this shell really uses; all must match rust-toolchain.toml
just mutants migate-core --file crates/core/src/<file>.rs  # mutation testing of one file (minutes)
```

Use `~/.cargo/bin/cargo` when a newer cargo comes first on `PATH`; `scripts/check.sh` pins the toolchain itself.

## Read first

Read `README.md` first. Before proposing a change of design, scope or direction, also read `docs/research/README.md`
(and the reports it links) and `docs/transcript.md`; a routine fix starts from this file and the guide. They hold the
research, the design and the owner's direction (any database and any host; D1 is one host of
the SQLite engine and may be an early plug-in, never the product's identity; PostgreSQL early).

## Decided: do not reopen, and ask when something is not listed

- Decided (2026-11-19, `docs/research/README.md` §6): name `migate` (pip package `migate-cli`), Rust, Apache-2.0, no
  revenue, SQLite then PostgreSQL in the first release, independent of any vendor. The primary check is a mixed-version
  test (the live version's tests or queries against the migrated database); the schema diff is the fast first pass and
  fallback. Anything not listed there: ask the owner, give a recommendation, do not assume.
- Work directly on `main`; no feature branches while the project is early.
- Code structure follows `docs/architecture-decisions/0001-hexagonal-core.md`: no I/O in `migate-core`, ports only when a
  task needs them, migration tools as TOML data.

## Rules

Each rule links to its reason and procedure in the guide.

**Verdicts** ([guide: exit codes](docs/agent-guide.md#exit-codes-and-not-checked))
1. Exit codes are a contract: 0 clean, 2 errors found, 3 could not check. Do not add a path where a check that did
   not run, or had nothing to look at, exits 0 without a finding that says so.
2. A reader that does not understand its input takes the stricter result: an edit it cannot classify is MG001, not
   MG007; a use it cannot rule out counts as a use; an object it cannot model is MG801 "not checked".
3. Do not change a rule's severity, a rule's meaning or an exit code without a `CHANGELOG.md` entry that names it.

**Tests** ([guide: the working loop](docs/agent-guide.md#the-working-loop))
4. Every rule the tool enforces gets a known-bad fixture it fails on and a known-good one it passes (calibrate both
   ways).
5. Every condition and every migration tool that a rule's documentation names gets its own failing case, run end to
   end in `crates/cli/tests/cli.rs`. A test of the rule ID alone does not cover them.
6. Reproduce a defect as a failing test before fixing it.
7. Before trusting a new check, break the code it guards, see the check fail, restore the file with git, `touch` it,
   rebuild, and confirm `git status --short` is empty.
8. Do not weaken or delete a test to make a change pass. If a test is wrong, say why in the commit.

**Documents** ([guide: docs discipline](docs/agent-guide.md#docs-discipline))
9. Do not write that migate does something unless code does it and a test or a recorded run shows it. Otherwise mark
   it planned, or state the limit in the same sentence.
10. Run every command and example before committing the document that cites it. Docs-only changes skip CI.
11. After a change to what migate reports, rerun the corpus, read every situation whose class, severity or exit code
    moved, and update `corpus/baseline.tsv` in the same commit.

**Safety** ([guide: safety rules](docs/agent-guide.md#safety-rules-and-their-reasons))
12. migate stands alone; it has branched off from the project it started in. Files and commit messages never name or
    describe the owner's other projects: no names, paths, schemas, test names or internal documents. Evidence gathered
    on one is written generically ("a Payload app on D1"). Known limits of the approach it started from: a text-based
    breaking-change check misses triggers, constraints, views and runtime SQL, and a schema diff alone misses breaking
    additions (`docs/research/blind-review.md`).
13. Do not push or publish anything without the owner's say-so.
14. Do not delete files through the shell (`rm`, `git clean`). Undo an edit with `git checkout -- <file>`.
15. Do not commit a real address, credential, database file or private name. `scripts/check-sensitive.sh` refuses
    them at commit and at push; do not skip it.
16. Do not print a credential. Output that can carry a connection URL or a command's own output goes through the
    redaction, with a test that asserts the secret is absent from text, JSON and SARIF.

## Done means

- The defect or feature has a test that failed before the change and passes after it.
- `bash scripts/check.sh` exits 0: its summary counts all nine checks as passed and has no `FAILED` or `MISSING` line.
- Documents touched say only what the code now does; `CHANGELOG.md` is updated when users would notice.
- The report says what was run, what was only read, and what was not verified.

## Commit messages: short

Follows the widely used seven rules (cbea.ms/git-commit) and Git's own SubmittingPatches. `.githooks/commit-msg`
enforces what a script can check.
- **Subject:** what the commit does, in the imperative ("Add", "Fix", "Move", not "Added"), capitalised, no full stop,
  50 characters or fewer (72 at most).
- **Body, only if the subject is not enough:** a blank line, then at most about 6 lines wrapped at 72. Say **why**, and
  what a reviewer cannot see in the diff: a trade-off, a risk, a deliberate limit.
- **Verification, one line at most:** `Tested: ...` and, when something is not, `Not tested: ...`. Never claim a check
  that did not pass in this commit's state.
- **Leave out:** file lists, test counts, sabotage runs, a recap of the diff, the session's story. Those go in the task
  or the docs.
- One logical change per commit. A message stands alone: a tracker ID is never the only reference.

```
Clean up cancelled and killed sandbox runs

Drop never runs on a signal, so a cancelled CI job left worktrees
behind. A signal now stops the running command and removes the run,
and each run removes what dead runs left.

Not tested: that another user's folders are left alone.
```

## Changing these rules

Add a rule only when it is not obvious from the code, has gone wrong here before, and can be checked. Prefer a hook,
a test or a lint to a sentence: what a script enforces is not forgotten. Propose the change to the owner; do not edit
this file as a side effect of other work.

## Ask the owner

Stop and ask, with a recommendation, before any of these: a change to something under "Decided"; a new rule ID or a
changed severity; a new dependency in `migate-core`; a push, a release or a published package; a break in an exit
code or in the JSON or SARIF shape; anything this file and the guide do not settle.
