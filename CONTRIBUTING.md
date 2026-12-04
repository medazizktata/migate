# Contributing to migate

The project's rules for commits and verification are in [`AGENTS.md`](AGENTS.md), for people and coding agents alike;
the procedures behind them (the working loop, recipes for a rule, a migration tool or an engine, the traps already met)
in [`docs/agent-guide.md`](docs/agent-guide.md); the architecture in
[`docs/architecture-decisions/0001-hexagonal-core.md`](docs/architecture-decisions/0001-hexagonal-core.md).

## Development

- Rust is pinned in `rust-toolchain.toml` (1.93.1). `scripts/check.sh` and the pre-commit hook run on that toolchain
  whatever the PATH says (`scripts/pinned-toolchain.sh`): they put rustup's tools first and refuse a cargo, clippy or
  rustfmt of another build, since a newer clippy passes what CI's fails. `just doctor` shows what your shell resolves.
- `just` lists the usual commands: `just check`, `just test`, `just lint`, `just fmt`. Run `just hooks` once per clone
  to enable the hooks in `.githooks`: pre-commit (spelling for docs; format and clippy for the packages a change
  touches; CI runs the tests and the full suite on the push) and commit-msg (the message rule in `AGENTS.md`). Skip it
  if your global `core.hooksPath` already calls a repository's `.githooks`.
- The code follows `docs/architecture-decisions/0001-hexagonal-core.md`: a pure core, ports added only when needed.
- `bash scripts/check.sh` runs the checks of CI's main job, on the same pinned toolchain: rustfmt, clippy (lints and
  type checks, `-D warnings`), rustdoc, tests, the core dependency rule, cargo-deny (advisories, licences, sources),
  shellcheck, actionlint and typos. It leaves out CI's other jobs: the minimum Rust version and the engine versions.
  A missing tool fails the run; `MIGATE_ALLOW_MISSING=1` runs what is installed.
- CI (`.github/workflows/ci.yml`) runs that script, checks the minimum Rust version (1.89), and runs one job per
  engine that tests its versions in turn (`scripts/ci-engine.sh`): PostgreSQL 15 to 19 and MySQL 8.0, 8.4 and latest,
  on a pull request the oldest and newest of each. The versions are one table (`scripts/ci-versions.sh`); a new engine
  is one line there and one job. Require only the `ci ok` check: it fails when any job did. The actions are pinned to
  commit SHAs. It runs on GitHub's runners, and a run that fails there runs again on a self-hosted runner
  (`docs/ci-runner.md`). `bash scripts/ci-engine.sh postgres push` runs an engine's job locally (`PG_ROOT` names a
  folder of PostgreSQL versions; nothing is installed off CI).
- Every rule migate enforces gets a case it must fail and one it must pass, and is shown failing by deliberate sabotage
  before it is trusted. So does every condition and every migration tool the rule's documentation names, end to end:
  an audit in December 2026 found the first held and the second did not.
- A sentence in the documents says migate does something only when code does it and a test or a recorded run shows it;
  otherwise it says "planned" or states the limit. Docs-only changes skip CI, so run what you cite.
- A change is done when it meets "Done means" in `AGENTS.md`.

**Known local issue (development Mac):** `/opt/homebrew/bin` comes before rustup's `~/.cargo/bin` on the PATH, so a
plain `cargo clippy` in a shell runs Homebrew's newer clippy. The checks and the hook are not affected (they pin the
toolchain themselves); commands typed by hand are. The fix, still open, is to put `~/.cargo/bin` first on the PATH
or to keep a single Rust install.
