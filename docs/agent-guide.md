# Working on migate: a guide for agents

The rules are in [`AGENTS.md`](../AGENTS.md). This guide is the how and the why: where things are, the loop to follow,
recipes for the usual tasks, and the traps this project has already fallen into, each with the check that catches it.
About ten minutes to read. Sources are at the end; `[n]` points to them. "The audit" is the independent audit of
commit `0633db7` in December 2026, whose findings are in the tracker (`backlog search audit-2026-12`).

## Orientation

Read in this order:

1. `AGENTS.md`: the rules, the commands, what is decided.
2. `README.md`, then `docs/product.md`: what migate promises, what is built, planned or limited.
3. `docs/checks.md` and `cargo run -q -p migate -- rules`: every rule and what it means.
4. `docs/architecture-decisions/0001-hexagonal-core.md`: where code may live.
5. `docs/research/README.md` (and the reports it links) and `docs/transcript.md`: the research and the owner's
   direction. `AGENTS.md` asks for these before a change of design, scope or direction; a routine fix can skip them.

Where things are:

| To find | Look in |
|---|---|
| a rule's text and risk | `crates/core/src/rules.rs` (`RULES`); printed by `migate rules MG105` |
| where a rule is raised and tested | `rg -n '"MG212"' crates` |
| the schema diff and its classifier | `crates/core/src/diff.rs` (`diff`, `classify`, `EMITTED`, the `cases()` table) |
| the ledger, order and history rules | `crates/core/src/{ledger,order,history,hash}.rs`, wired in `crates/cli/src/check.rs` |
| the sandbox run (migrate, tests, the emptied-database step) | `crates/cli/src/sandbox.rs` |
| an engine | `crates/engine/<name>/src/lib.rs`, behind the port in `crates/core/src/engine.rs`; chosen in `crates/cli/src/engines.rs` |
| a migration tool | `crates/migrators/migrators/<tool>.toml`, listed in `BUNDLED` in `crates/migrators/src/lib.rs` |
| what migate knows about other tools | `crates/migrators/tools.toml` |
| end-to-end tests (they run the built binary) | `crates/cli/tests/cli.rs` |
| other tools' cases and real projects' histories | `corpus/` (`README.md`, `projects/README.md`) |
| runs on real projects, by date | `docs/end-to-end-testing/` |

When a document and the code disagree, the code is the fact. Fix the document in the same change and say so in your
report. *Why: in a controlled study, agents followed a stale instruction file in 90% of choices unless told that code
wins [5].*

## The working loop

1. **Search before you write.** Someone may have fixed it already, or decided against it.
   ```sh
   backlog search "<symptom>"                              # the tracker; try the symptom, the component, the cause
   gh pr list --state all --search "<keywords>"            # open and closed pull requests
   git log --all --oneline -i -E --grep '<keywords>'       # every branch, local ones included
   ```
   If something exists, finish it. Report what you found, with IDs, before writing code.
2. **Reproduce it as a failing test.** A defect gets a test that fails for the stated reason; a feature gets the
   known-bad and known-good pair first. Run only that test:
   `cargo test -p migate --test cli <test_name> -- --exact`. *Why: Git requires tests that show a feature "triggers
   the new behavior when it should" and "does not trigger when it shouldn't" [9]; Semgrep refuses a rule without one
   true positive and one true negative [10].*
3. **Make the smallest change** that turns the test green. No new option, layer or dependency the task did not ask
   for.
4. **Calibrate the check both ways.** A test you have never seen fail proves nothing.
   ```sh
   # with the fix in place and the new test green:
   git diff -- <file> > /tmp/fix.diff       # the fix alone, kept outside the tree; never git stash mid-probe
   git checkout -- <file>                   # back to the broken code; the new test stays
   touch <file> && cargo test -p migate --test cli <test_name> -- --exact    # must FAIL, for the stated reason
   git apply /tmp/fix.diff && touch <file>  # the fix again
   cargo test -p migate --test cli <test_name> -- --exact                    # must PASS
   git status --short                       # only the files you meant to change
   ```
   For a rule that already exists, sabotage runs the other way: disable the condition, see a test fail, restore with
   `git checkout -- <file>`, `touch` it, rebuild. If no test fails, you have found a gap: add the test first.
   *Why: at Google, mutants were coupled with 70% of high-priority bugs in code that tests already covered [13];
   the audit disabled the Rails path of MG212 and the whole suite stayed green.*
5. **Run everything:** `bash scripts/check.sh`. It must exit 0 with nothing `FAILED` or `MISSING`. A failure is
   yours until the same test fails on the unchanged tree: a PostgreSQL test that times out on a busy machine is
   rerun alone, on both, before you blame or excuse the change. *Why: mature projects tell agents never to assume a
   failure was there already [19].*
6. **Commit** by the rule in `AGENTS.md`: one logical change, a `Tested:` line that is true of this commit.

## Recipes

### Add or change a rule

1. **Ask first** if it is a new rule ID or a changed severity (`AGENTS.md`, "Ask the owner"). IDs are never reused.
2. **Catalogue:** add or edit the entry in `RULES` (`crates/core/src/rules.rs`). The `axes` letters set the level:
   `B` or `D` an error, `L` or `F` a warning, none a note.
3. **Raise it:** a schema rule goes in `classify` (`crates/core/src/diff.rs`) and in `EMITTED`; a rule raised
   elsewhere in the core is added to the list in `every_rule_the_core_emits_is_catalogued`; one that needs the
   sandbox's measurements is judged in the core and wired in `crates/cli/src/sandbox.rs`.
4. **Core case:** a schema rule gets a `Case` in `cases()` (`diff.rs`): a base, a `bad` head that must raise it, a
   nearby `good` head that must not. The table checks rule IDs only, so the level is asserted in step 5.
5. **End to end:** a test in `crates/cli/tests/cli.rs` that builds a repository, runs the binary and asserts the exit
   code, the finding and its level. One per condition and per migration tool the rule's text names.
6. **Calibrate** (loop step 4), then mutate the file: `just mutants migate-core --file crates/core/src/<file>.rs`.
   A missed mutant is a question, not a target: add a test of behaviour, not one shaped like the mutant [12].
7. **Documents:** the paragraph in `docs/checks.md`; `docs/product.md` if a capability's state changes;
   `CHANGELOG.md`. `migate rules` prints the catalogue, so it needs nothing.
8. **Corpus:** rerun it (below) and update `corpus/baseline.tsv` in the same commit.

*Why per condition: the claim "every rule has a failing case" held per rule ID in the audit and failed per
condition and per tool. Why severity: a rule demoted from error to warning changes the exit code, and tests that
assert only the ID stay green.*

### Add a migration tool

A tool is data: a new `crates/migrators/migrators/<tool>.toml` (copy the nearest one and read its comments) and one
line in `BUNDLED`. Code changes only for a new order model or file layout. Then: fixture tests beside the others in
`crates/migrators/src/lib.rs`; one end-to-end sandbox test with a stand-in migrate command, covering how the tool's
code names a column (the `[references]` section), since that decides MG212; the tool's row in the MG212 table of
`docs/checks.md` with what it cannot see; its history query in `docs/guides/release-history.md`. Match the tool's own
file-name rule exactly, from its source, not from its usual file names. *Why: the audit found a tool whose own
pattern accepts files that migate's pattern skipped, so they were never checked.*

### Add an engine

A new crate under `crates/engine/` that depends on `migate-core` alone and implements `engine::Sandbox` and
`engine::Database` (`crates/core/src/engine.rs`). Name it in `crates/cli/src/engines.rs` and in the `Engine` enum of
`crates/cli/src/config.rs`, nowhere else. Give the reader its own `tests/reader.rs`, as the two engines have. Nothing
is added to `migate-core`'s dependencies: `scripts/check-core-deps.sh` fails if it is. That script sees crates only,
so do not add file, process, network, environment or clock access to the core through `std` either.

### Change a sentence in the documents

1. Find the code or test behind the sentence. If there is none, the sentence says "planned" or states the limit.
2. Run every command and configuration example in it, as written, on a fresh fixture.
3. `typos <file>`; then `bash scripts/check.sh` (the spelling check covers documents).
4. Say in the commit which claims you ran and which you only read.

Docs-only changes skip CI (`paths-ignore` in `.github/workflows/ci.yml`; `scripts/affected.sh` names no package for
them, so the pre-commit hook checks spelling only). Your local run is the only check they get.

### Rerun the corpus and the replays

```sh
cargo build -p migate --locked && cp "${CARGO_TARGET_DIR:-target}/debug/migate" /some/dir/migate   # a copy no build can replace
python3 -I corpus/run.py /some/dir/migate /some/new/dir [id ...]      # all 149: ten minutes idle, far more under load
python3 -I corpus/projects/replay.py run <project> /some/dir/migate /some/cache /some/new/dir [pair ...]
```

`run.py` prints the situations whose class moved. It does not compare severities or exit codes, so compare them
yourself: `diff <(cut -f1,3 corpus/baseline.tsv) <(cut -f1,3 /some/new/dir/classified.tsv)`, and read
`/some/new/dir/<id>.code` for any situation you touched. Record the conditions with the result: the PostgreSQL
major (`MIGATE_PG_BIN`), whether Squawk was on `PATH`. The replays' fixtures have no ledger, no seed and no tests, so
they measure the schema diff only. *Why: mature linters diff behaviour on real code before and after every change
[11]; the audit found 45 of 123 "unsafe" situations exit 0 while classed as flagged.*

## Exit codes and "not checked"

| Code | Means | Never use it for |
|---|---|---|
| 0 | every configured check ran and found no error (warnings and notes allowed) | a check that could not run |
| 2 | at least one error finding | a tool failure |
| 3 | could not check: bad configuration, a failed command, a run that never used the database, an interrupt | a finding |

- A new failure path exits 3 and prints a JSON or SARIF document that says why, not an empty output.
- A check that ran but had nothing to judge (no rows, an object the reader cannot model, another engine version than
  production's) raises a finding that says "not checked". Today several such paths are silent
  (`docs/product.md`, "Known limits"); do not add another.
- Changing what exits 0, 2 or 3, or a rule's level, is a user-visible break: `CHANGELOG.md` and the owner.

*Why: pytest gives "no tests were collected" its own exit code, and ShellCheck separates "files could not be
processed" from "issues found" [7][8]. Linters differ on whether fixing a missed case is a breaking change (one
calls it a minor release that "might break your lint build", another ships it in a patch [14][15]); for a gate,
tell the user either way.*

## Verification traps met in this project

| Trap | What happened | The check that catches it |
|---|---|---|
| A stale binary | a restore kept the file's mtime, so the build reported success and the old binary ran | `touch` after every restore; rebuild; assert a behaviour, not a hash (the audit got three hashes from identical source) |
| A shared target directory | the end-to-end tests run `target/debug/migate`; another build replaced it mid-run | one build at a time per target directory; copy the binary before a long run (`corpus/run.py` stops if it changes) |
| Tests that never used the database | a suite passed on any schema | migate's own emptied-database step (MG813); in your tests, assert the finding and the exit code, and run the control that must fail |
| A reader failing towards "harmless" | an edit after a PostgreSQL `E''` string was read as a comment change | for every construct a reader handles, a twin test where the same edit follows an ordinary construct; when unsure, the stricter result (`AGENTS.md` rule 2) |
| Exit 0 hiding "not checked" | no `[sandbox]`, no ledger, no rows (only an MG801 note): "0 error(s)", exit 0 | assert on what ran: the summary names the sandbox, JSON `sandbox` is not null, the finding you expect is present |
| Truncated output | a conclusion about a set drawn from `head` or `tail` | count first (`wc -l`, `grep -c`); never pipe evidence through `head` |
| A guard that never fires | a harness scored a stub that printed nothing wrong as "quiet" | point it at `/usr/bin/true` and at a stub printing `{"findings": []}`; both must be reported as failed runs |
| A filter that hides the test | a subset run stayed green because the filter missed the test's name | list what a filter matched (`cargo test ... -- --list`) before trusting a green subset |
| A busy machine | PostgreSQL tests timed out, or `initdb` failed with "could not create shared memory segment": each test server needs a segment and killed runs leave theirs behind (`ipcs -m` lists them; macOS allows 32) | rerun the failing test alone; run the suite with fewer servers at once, `RUST_TEST_THREADS=4 bash scripts/check.sh`; never report a suite as green from a run with unexplained failures |
| A precondition that never occurs | a unit test built a state the command line cannot produce | build the state through the binary in an end-to-end test |

## Docs discipline

- Three states only: **built** (code and a test or a recorded run), **planned**, **limited** (built, with the limit in
  the same sentence). `docs/product.md` uses them; keep them true. *Why: mature projects make each maturity label
  carry a promise, and define support by what CI proves [16][17]; the audit found present-tense sentences for
  features that did not exist.*
- Reference text describes and only describes [18]. `migate rules` is generated from the catalogue; prefer adding
  to the catalogue over restating it in prose.
- A document that cites a commit, a test or a run cites one a reader can open.
- Records in `docs/end-to-end-testing/` are history: add a new dated record, do not rewrite an old one.

## Working with subagents and audits

Use one when the work is independent, large, and you need only its conclusion; do it yourself when it is a handful
of commands or needs what you already know.

- **Give:** the goal, the object (path, commit, binary and its checksum), the environment, the constraints, the
  deliverable and its format.
- **Withhold:** your own conclusions and suspicions, and other agents' findings. An agent handed a hypothesis tends
  to return it confirmed. Two agents who never compared notes and report the same defect are strong evidence.
- **Record:** for each agent, the exact brief, its final message, its transcript, and the checksums of all three, in
  one folder outside the repository. A finding in your report names the agent and its finding ID.
- **Re-check before acting:** rerun the command yourself on a fresh copy of the fixture, or open the cited line.
  Mark each finding "re-checked" or "relayed". Agents' severity is a proposal.
- **Mind the machine:** many agents starting database servers at once exhaust it; results taken under that load are
  marked as such.

## Safety rules and their reasons

- **No deletes through the shell.** A wrong path in `rm` or `git clean` is not recoverable; `git checkout -- <file>`
  is. Leave generated files and list them.
- **No push or publish without the owner's say-so.** The repository is public and a tag triggers a release.
- **The sensitive-content scan.** `scripts/check-sensitive.sh` runs at commit and at push (`just hooks`); before a
  push you can run it yourself: `bash scripts/check-sensitive.sh range origin/main..HEAD`. Fixtures use invented
  names and `example.invalid` addresses.
- **Standalone naming.** Nothing in a file or a commit message names or describes the owner's other projects.
  Evidence from one is written generically.
- **No credential in any output.** A connection URL can reach a finding, an error, JSON or SARIF. The audit found a
  password in a URL's query string printed in all three. A change near such output adds a test that the secret is
  absent. *Why: a database project in the survey requires exactly that test [19].*
- **The sandbox runs the project's own commands.** A test fixture's command writes only inside its temporary
  folder; a hostile-input test aims at a canary inside that folder, never at a real path.

## Reporting

- Say what you **ran** and what you only **read** or **relayed**. Give the command, the exit code and the decisive
  line.
- Label a claim that does not hold: **wrong** (evidence contradicts it), **unsupported** (no evidence either way),
  **imprecise** (true, but narrower than it sounds).
- State what is not verified as plainly as what is. When an earlier statement of yours was wrong, correct it in one
  line and go on.

## When to stop and ask the owner

Ask, with a recommendation, when the question is one of these; otherwise decide, act and report.

- Anything under "Decided" in `AGENTS.md`: the name, the language, the licence, the engines' order, the primary check.
- A new rule ID, a changed severity, or a change to what exits 0, 2 or 3.
- A new dependency in `migate-core`, a new crate, or a port with one implementation.
- A push, a tag, a release, a published package.
- A change to the JSON or SARIF shape, or to `migate.toml` keys that removes or renames one.
- A sentence in the documents that promises more than the code does and that you cannot make true by narrowing it.

## Sources

Measured (a study with numbers), policy (a project documents that it does this), guidance (a tool's own advice).

1. Claude Code, memory: <https://docs.claude.com/en/docs/claude-code/memory.md>. Guidance: keep an instruction file under about 200
   lines, concrete enough to verify; `@AGENTS.md` imports one file into another.
2. Claude Code, best practices: <https://code.claude.com/docs/en/best-practices.md>. Guidance: write only what the
   code does not show; what must happen every time belongs in a hook, not in prose.
3. The AGENTS.md convention: <https://agents.md>.
4. Gloaguen et al., arXiv 2602.11988: <https://arxiv.org/abs/2602.11988>. Measured, 138 tasks in 12 Python
   repositories: commands named in a context file are run; repository overviews did not help; cost rose over 20%.
5. arXiv 2610.30571: <https://arxiv.org/abs/2610.30571>. Measured, 40 purpose-built projects: agents follow a stale
   file unless told that code wins.
6. arXiv 2611.13709: <https://arxiv.org/abs/2611.13709>. Measured, 268 repositories: an instruction is followed
   always (54%) or never (37%), rarely in between.
7. pytest exit codes: <https://raw.githubusercontent.com/pytest-dev/pytest/main/doc/en/reference/exit-codes.rst>. Policy.
8. ShellCheck manual: <https://raw.githubusercontent.com/koalaman/shellcheck/master/shellcheck.1.md>. Policy.
9. Git, SubmittingPatches: <https://raw.githubusercontent.com/git/git/master/Documentation/SubmittingPatches>. Policy.
10. Semgrep, contributing rules: <https://semgrep.dev/docs/contributing/contributing-to-semgrep-rules-repository>. Policy.
11. Ruff, CONTRIBUTING: <https://raw.githubusercontent.com/astral-sh/ruff/main/CONTRIBUTING.md>. Policy.
12. cargo-mutants, using the results: <https://raw.githubusercontent.com/sourcefrog/cargo-mutants/main/book/src/using-results.md>. Policy.
13. Petrović et al., arXiv 2103.07189: <https://arxiv.org/abs/2103.07189>. Measured at one company, about 15
    million mutants.
14. ESLint, semantic versioning policy: <https://raw.githubusercontent.com/eslint/eslint/main/README.md>. Policy.
15. Ruff, versioning: <https://raw.githubusercontent.com/astral-sh/ruff/main/docs/versioning.md>. Policy.
16. Rust, platform support tiers: <https://raw.githubusercontent.com/rust-lang/rust/master/src/doc/rustc/src/platform-support.md>. Policy.
17. PostgreSQL, supported platforms: <https://www.postgresql.org/docs/current/supported-platforms.html>. Policy.
18. Diátaxis, reference: <https://diataxis.fr/reference/>. Guidance.
19. A survey of 74 well-known repositories on 2026-12-02 (46 database tools, 28 Rust CLIs and infrastructure
    projects): 42 have an agent instruction file, 38 of them substantive; 30 give exact commands, 26 a "before you
    finish" list, 34 point to longer documents; 5 require a test first seen failing. Counted by one reader, on famous
    projects only. Examples cited here: <https://raw.githubusercontent.com/astral-sh/uv/HEAD/AGENTS.md>,
    <https://raw.githubusercontent.com/pingcap/tidb/HEAD/AGENTS.md>,
    <https://raw.githubusercontent.com/zed-industries/zed/HEAD/AGENTS.md>. Policy.
