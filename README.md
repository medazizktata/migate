# migate

**Catch the migration that would break production, before you merge it.**

![migate check failing a pull request that drops a column the running version still uses](docs/demo/demo.gif)

migate is a free, offline release gate for database migrations. It runs your migrations on a throwaway database,
then runs the version of your app that is still live against it, so a migration that would break the running app is
stopped before it ships. It also stops a migration from changing after production ran it, from being silently skipped,
and from disagreeing with production's own history. A migration that runs out of order is an error where the tool would
skip it or where `out_of_order = "block"` is set, and a warning otherwise (the tool still runs it, late); Drizzle 1.0
runs late migrations by design, so there it is not reported. It works with eight migration tools (Drizzle, Prisma,
Payload, Rails, Django, Supabase, dbmate, Wrangler D1) on SQLite, PostgreSQL and MySQL. For Drizzle,
`drizzle` reads 0.x's `meta/_journal.json` and `drizzle-v1` reads 1.0's `<timestamp>_<name>/migration.sql` folders.

```sh
brew tap medazizktata/migate && brew install migate
migate init     # a first migate.toml from what the repository shows
migate check    # on every pull request; in GitHub Actions: uses: medazizktata/migate@v0.2.0
```

Offline means migate itself needs no network and sends nothing anywhere; the commands you give it keep your machine's
network, so an install in `setup` still downloads what your lockfile names, and a framework's telemetry still reports
home (Payload's does on every `payload migrate`, unless its config sets `telemetry: false`). They do not keep your
shell's variables: only the system's (`PATH`, `HOME`, locale) and language managers' pass, plus those `pass_env`
names, since an inherited connection URL could point at production.

**Status: early.** The latest release, 0.2.0, was published on GitHub on 2026-12-05 ([`CHANGELOG.md`](CHANGELOG.md)).
It works on SQLite projects (Cloudflare D1's local mode included), on PostgreSQL projects, with a throwaway local
server, and on MySQL projects, with a throwaway server in a container. [`docs/product.md`](docs/product.md) marks
what is built and what is planned.

**Using migate? [Tell us](https://github.com/medazizktata/migate/issues/new?title=Using%20migate%3A%20%3Cyour%20team%20or%20project%3E&body=Everything%20here%20is%20public%20and%20optional.%0A%0A-%20Migration%20tool%20and%20database%3A%0A-%20Where%20it%20runs%20%28CI%2C%20locally%29%3A%0A-%20What%20it%20caught%2C%20missed%20or%20got%20wrong%3A%0A).** migate
reports nothing back, so a public GitHub issue is the only way we learn who uses it and what it caught or got wrong.

## Install

With Homebrew, on macOS or Linux (the tap once per machine; `brew install medazizktata/migate/migate` does both):

```sh
brew tap medazizktata/migate
brew install migate
```

In GitHub Actions, on every pull request (it runs `migate check`; `args` passes other commands and flags):

```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0
- uses: medazizktata/migate@v0.2.0
```

With npm, in a JavaScript project (no install script; the binary comes from the package for your platform):

```sh
npm install --save-dev @medazizktata/migate
npx migate check
```

With pnpm: `pnpm add --save-dev @medazizktata/migate`, then `pnpm exec migate check`.

Each [release](https://github.com/medazizktata/migate/releases) carries binaries for macOS (Apple silicon, Intel) and
Linux (x86_64, arm64; static), each with its checksum. From a clone, with Rust 1.89 or newer,
`cargo install --locked --path crates/cli` puts `migate` in `~/.cargo/bin`.

## Usage

```sh
migate init                                          # once: a first migate.toml from what the repository shows
migate check --migrator drizzle --base origin/main   # in CI, on every pull request
migate ledger record <migration-id>                  # after production ran it; also names the deployed commit
migate history --history-command "<cmd>"             # at release: production's history against the repo
```

`migate init` finds the migration tool from the repository's migration files (a file such as `supabase/config.toml`
decides between tools whose files look alike), the base branch, the engine when the tool's configuration names one,
and the install and test commands from the lockfile and `package.json`, Rails or Django. At a terminal it asks for
each value with what it found as the default; in CI, for a coding agent (found from variables such as `AI_AGENT` or
`CLAUDECODE`), with `--yes` or without a terminal it asks nothing, takes the flags (`--migrator`, `--engine`,
`--test`, ...) and, for an agent, answers in JSON. It never replaces a `migate.toml` without `--force`.

Without configuration, `migate check` checks the migration files against the ledger and the order rules, with no
database. To run the primary check, add a `[sandbox]` section to `migate.toml`:

```toml
required_version = ">=0.1"                 # another migate refuses to run (exit 3), so CI cannot judge by older rules
migrator = "drizzle"
base = "origin/main"

[sandbox]
env = { DATABASE_URL = "file:{db}" }       # the variable your project reads; {db} is the throwaway database
setup = "pnpm install --frozen-lockfile"   # run in each checkout first
seed = "pnpm run seed"                     # rows to protect, beside those the tests leave
test = "pnpm test"                         # the base version's tests, run against the migrated database
```

Exit codes: 0 clean, 2 errors found, 3 could not check. Exit 0 allows warnings and "not checked" notes; `--strict`
makes anything not checked exit 2, and the warnings about locks, table rewrites and dropped indexes too. `--format json` or `--format sarif` for machines.

## Documentation

| Read | For |
|---|---|
| [Setting up the sandbox](docs/guides/sandbox.md) | `[sandbox]` for SQLite, D1, PostgreSQL, Supabase and container images; test frameworks; production's engine version |
| [Accepting an intended change](docs/guides/contract-markers.md) | the markers that accept the contract step of expand/contract |
| [Checking production's history at release](docs/guides/release-history.md) | `migate history` with `psql`, `sqlite3` or Wrangler |
| [Rehearsing on a copy of production](docs/guides/rehearsal.md) | `migate rehearse`: the migrations on production's real rows, timed |
| [What migate checks](docs/checks.md) | every check and what its findings mean |
| [The documentation index](docs/README.md) | the product, the research behind it, the architecture, test records |

## Direction

The owner's, 2026-11-19:

- Any database and any host, reached through the architecture: the ledger and production-history checks work for every
  engine; breaking-change detection is a plug-in per engine (a throwaway database and a schema reader), and reaching
  production a plug-in per host. D1 is one host of the SQLite engine, as RDS is one of PostgreSQL.
- Independent and pluggable into any system: no vendor is a dependency of the core.
- Rust, Apache-2.0, pure open source, no revenue.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md): the toolchain, the checks to run, and how every rule is tested.

## License

Apache-2.0 ([`LICENSE`](LICENSE)). Earlier documents call the project `migration-guard`, its working name.
