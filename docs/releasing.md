# Releasing

The repository is public, so GitHub's standard runners cost nothing; CI was arranged when it was private (about 2,000
Linux minutes a month), so that pushing costs almost nothing and the full suite runs once per release. A
workflow that fails on GitHub's runners, or that GitHub does not start, runs again on a self-hosted runner
(`ci-runner.md`).

## What runs when

| Trigger | Workflow | Runs | Runner minutes (measured 2026-11-20) |
|---|---|---|---|
| every push, every pull request | `guard.yml` | nothing sensitive in the history | about 1 |
| a tag `v*` | `release.yml` | the full suite (`ci.yml`), binaries for Linux (x86_64, arm64; static) and macOS (Apple silicon, Intel), the GitHub release | about 13, build included |
| every push to main, every pull request, or by hand | `ci.yml` | the full suite: all checks, minimum Rust, PostgreSQL 15-19 (on a pull request 15 and 19 in jobs of their own, and the runner image's, 18 today, in the checks) | about 13; a pull request about 7 less |
| by hand | `release.yml` | a dry run: the suite and the build, no release | about 13 |
| the 1st of each month, or by hand | `mutants.yml` | mutation testing of `migate-core`, and of the SQL scanner | about 19, plus about 7 (the scanner, measured locally) |
| Mondays, or by hand | `runner-cleanup.yml` | old Rust toolchains and runner logs on the self-hosted runner | under 1 |
| a run of `ci`, `guard` or `mutants` failing | `fallback.yml` | the same workflow again, on the self-hosted runner | none on GitHub |

Every commit runs the quick checks locally (`.githooks/pre-commit`: spelling for docs, formatting and clippy for the
packages a change touches), and every push
runs the sensitive-content check locally (`.githooks/pre-push`). The full suite, with the sandbox tests against real
databases on every PostgreSQL version, runs in CI on the push.

## When a release is worth making

A release is for someone to use, not to exercise the pipeline. Cut one when all of these hold:

- the work since the last release was tried on a real project (a dogfood run, not only the test suite; every run is in `end-to-end-testing/`), and nothing
  it found that blocks a team is left open;
- no known false alarm or missed break is left open without a task and a decision;
- there is a binary, or an install path, for the people who will use it.

The first release, `0.1.0`, met them and was published on 2026-11-25, with a Linux binary and its checksum.

## The cycle

1. Work on `main`, committing as usual. Push whenever a backup is wanted: it costs the one-minute guard.
2. When a batch of work is done (a milestone task, or every week or two), prepare the release:

   ```
   just release 0.2.0
   ```

   It refuses unless the tree is clean, on `main`, and the version is new and newer. It runs every check, sets the
   version in `Cargo.toml` and `Cargo.lock`, adds a `CHANGELOG.md` section listing the commit subjects since the last
   release, commits `Release v0.2.0` and makes the annotated tag `v0.2.0`. Nothing is pushed.
3. Read the new `CHANGELOG.md` section; edit it (and amend the commit, moving the tag) if it needs words.
4. Publish:

   ```
   just publish
   ```

   The pre-push hook checks the commits; the tag starts `release.yml`, which runs the full suite, builds
   `migate-v0.2.0-<target>.tar.gz` with its `.sha256` for `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`,
   `aarch64-apple-darwin` and `x86_64-apple-darwin`, and publishes the GitHub release with the changelog section as
   its notes. The release job alone can write to the repository, and it runs no build. Then run `action.yml` by
   hand with the tag (`gh workflow run action.yml -f version=v0.2.0`): it runs the GitHub Action on a sample
   repository on Linux x86_64 and arm64 and on macOS. A release the workflow's own token publishes starts no other
   workflow, so its `release` trigger fires only for one published by a person.
5. Update Homebrew: in a clone of the tap, `medazizktata/homebrew-migate`, write the formula from the release's own
   checksums and push it (by hand until the release job gets a token for the tap):

   ```
   bash scripts/homebrew-formula.sh v0.2.0 > Formula/migate.rb
   ```

6. Publish to npm: build the five packages from the release's own archives (checksums verified), then publish the
   four platform packages before the launcher (folder `migate`), whose optional dependencies name them:

   ```
   bash scripts/npm-packages.sh v0.2.0 /tmp/npm
   for p in migate-darwin-arm64 migate-darwin-x64 migate-linux-arm64 migate-linux-x64 migate; do
     (cd /tmp/npm/$p && npm publish --access public)
   done
   ```

   The launcher is published as `@medazizktata/migate` (npm refused the plain name `migate` as too close to an
   existing package); its command is still `migate`. It (`npm/migate/bin/migate.js`) runs the binary from the
   platform package npm installed for the machine; nothing runs at install, so `npm install --ignore-scripts` works. The first publish of each
   package is by hand, logged in to npm; after it, each package can trust this repository's release workflow
   (npm's trusted publishing), and a release job can publish with provenance and no stored token.

## Versions

`0.y.z` until the first public release. While at 0: the minor number for new checks, rules or configuration, the
patch number for fixes only.

## Not yet

The pip package is not built yet, and the release job neither updates the Homebrew tap (step 5) nor publishes to
npm (step 6) on its own.
