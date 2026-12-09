//! `migate init`: a first `migate.toml`, from what the repository shows. At a terminal it asks for each value, with
//! what it found as the default; in CI, for a coding agent, with `--yes` or with no terminal it asks nothing and takes
//! the flags and what it found. Every question has a flag, so nothing needs a person.

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use clap::{Args, ValueEnum};
use migate_migrators::Migrator;

use crate::Outcome;
use crate::git::git;
use crate::project;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Agent {
    Auto,
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InitFormat {
    Text,
    Json,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Project directory
    #[arg(long, default_value = ".")]
    pub root: PathBuf,
    /// Migration tool [found from the repository's files]
    #[arg(long)]
    pub migrator: Option<String>,
    /// The branch pull requests merge into [found: origin's default branch]
    #[arg(long)]
    pub base: Option<String>,
    /// The sandbox's engine: sqlite, postgres, mysql, or none for the checks that need no database [found when the
    /// tool's configuration names one]
    #[arg(long)]
    pub engine: Option<String>,
    /// Run in each checkout before migrating, `-` for none [found from the lockfile]
    #[arg(long)]
    pub setup: Option<String>,
    /// The project's tests, run against the migrated database, `-` for none [found from package.json, Rails, Django]
    #[arg(long)]
    pub test: Option<String>,
    /// The variable the project reads its database's URL from [default: DATABASE_URL]
    #[arg(long)]
    pub database_env: Option<String>,
    /// Wrangler D1: the database's name in the wrangler configuration [found there]
    #[arg(long)]
    pub database_name: Option<String>,
    /// Ask for every value even without a terminal, reading the answers from standard input, one per line
    #[arg(long, conflicts_with = "yes")]
    pub interactive: bool,
    /// Ask nothing: take the flags and what was found
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Replace an existing migate.toml
    #[arg(long)]
    pub force: bool,
    /// Whether a coding agent runs migate. `auto` looks for one in the environment (AI_AGENT, CLAUDECODE,
    /// CURSOR_AGENT, GEMINI_CLI, CODEX_SANDBOX, ...); an agent is asked nothing and gets JSON
    #[arg(long, value_enum, default_value = "auto")]
    pub agent: Agent,
    /// Output: text, or json (an agent's default)
    #[arg(long, value_enum)]
    pub format: Option<InitFormat>,
}

/// Variables coding agents set in the commands they run (the list `@vercel/detect-agent` 1.2 checks). `AI_AGENT` is
/// the vendor-neutral one.
const AGENT_VARS: &[&str] = &[
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE",
    "CURSOR_AGENT",
    "CURSOR_TRACE_ID",
    "GEMINI_CLI",
    "CODEX_SANDBOX",
    "CODEX_CI",
    "CODEX_THREAD_ID",
    "OPENCODE_CLIENT",
    "AUGMENT_AGENT",
    "ANTIGRAVITY_AGENT",
    "REPL_ID",
    "COPILOT_MODEL",
];

/// A lockfile at the root, and the install that keeps to it.
const SETUPS: &[(&str, &str)] = &[
    ("pnpm-lock.yaml", "pnpm install --frozen-lockfile"),
    ("bun.lock", "bun install --frozen-lockfile"),
    ("bun.lockb", "bun install --frozen-lockfile"),
    ("yarn.lock", "yarn install --frozen-lockfile"),
    ("package-lock.json", "npm ci"),
    ("Gemfile.lock", "bundle install"),
    ("uv.lock", "uv sync --frozen"),
    ("poetry.lock", "poetry install"),
    ("requirements.txt", "pip install -r requirements.txt"),
];

const ENGINES: &[&str] = &["sqlite", "postgres", "mysql", "none"];

/// One bundled tool whose migration files are here.
struct Found {
    id: String,
    migrations: usize,
    marker: Option<String>,
}

struct Answers {
    path: PathBuf,
    migrator: String,
    base: Option<String>,
    engine: Option<String>,
    found: Vec<Found>,
    next: Vec<String>,
}

pub fn init(args: &InitArgs) -> Outcome {
    let agent = match args.agent {
        Agent::Yes => true,
        Agent::No => false,
        Agent::Auto => AGENT_VARS
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty())),
    };
    let format = args.format.unwrap_or(if agent {
        InitFormat::Json
    } else {
        InitFormat::Text
    });
    // Prompts only where a person can answer: never for an agent, in CI, with --yes, or without a terminal.
    let interactive = args.interactive
        || (!args.yes
            && !agent
            && std::env::var_os("CI").is_none()
            && std::io::stdin().is_terminal()
            && std::io::stderr().is_terminal());
    let mut ask = Ask {
        on: interactive,
        lines: std::io::stdin().lock().lines(),
    };
    let result = run(args, &mut ask);
    let mut out = std::io::stdout().lock();
    match (result, format) {
        (Ok(a), InitFormat::Json) => {
            let doc = serde_json::json!({
                "written": a.path.display().to_string(),
                "migrator": a.migrator,
                "base": a.base,
                "engine": a.engine,
                "found": a.found.iter().map(|f| serde_json::json!({
                    "migrator": f.id, "migrations": f.migrations, "marker": f.marker,
                })).collect::<Vec<_>>(),
                "next": a.next,
            });
            let _ = writeln!(out, "{doc:#}");
            Outcome::Clean
        }
        (Ok(a), InitFormat::Text) => {
            let _ = writeln!(out, "migate: wrote {}", a.path.display());
            let _ = writeln!(out, "  migrator  {}", a.migrator);
            let _ = writeln!(
                out,
                "  base      {}",
                a.base.as_deref().unwrap_or("(not set)")
            );
            let _ = writeln!(
                out,
                "  sandbox   {}",
                a.engine
                    .as_deref()
                    .unwrap_or("none: only the checks that need no database")
            );
            let _ = writeln!(out, "Next:");
            for (n, step) in a.next.iter().enumerate() {
                let _ = writeln!(out, "  {}. {step}", n + 1);
            }
            Outcome::Clean
        }
        (Err(e), InitFormat::Json) => {
            let _ = writeln!(out, "{:#}", serde_json::json!({ "error": e }));
            Outcome::CouldNotCheck
        }
        (Err(e), InitFormat::Text) => {
            eprintln!("migate: could not init: {e}");
            Outcome::CouldNotCheck
        }
    }
}

/// The questions, or their defaults when nobody is there to answer.
struct Ask {
    on: bool,
    lines: std::io::Lines<std::io::StdinLock<'static>>,
}

impl Ask {
    /// `flag` if given, else the answer (Enter takes `default`), else `default`; `-` means none.
    fn value(
        &mut self,
        flag: Option<&String>,
        question: &str,
        default: Option<&str>,
    ) -> Result<Option<String>, String> {
        let chosen = match flag {
            Some(v) => v.clone(),
            None if !self.on => return Ok(default.map(str::to_string)),
            None => {
                let shown = default.map(|d| format!(" [{d}]")).unwrap_or_default();
                eprint!("{question}{shown}: ");
                let _ = std::io::stderr().flush();
                match self.lines.next() {
                    None => return Ok(default.map(str::to_string)),
                    Some(line) => {
                        let line = line.map_err(|e| format!("reading the answer: {e}"))?;
                        let line = line.trim();
                        if line.is_empty() {
                            return Ok(default.map(str::to_string));
                        }
                        line.to_string()
                    }
                }
            }
        };
        Ok((chosen != "-").then_some(chosen))
    }
}

fn run(args: &InitArgs, ask: &mut Ask) -> Result<Answers, String> {
    let root = &args.root;
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    if !top.status.success() {
        return Err(format!(
            "{} is not in a git repository; migate compares branches, so it needs one (git init)",
            root.display()
        ));
    }
    let path = root.join("migate.toml");
    if path.exists() && !args.force {
        let replace = ask.on
            && ask
                .value(None, "migate.toml exists; replace it? (y/N)", Some("n"))?
                .is_some_and(|a| a.eq_ignore_ascii_case("y") || a.eq_ignore_ascii_case("yes"));
        if !replace {
            return Err(format!(
                "{} exists; pass --force to replace it",
                path.display()
            ));
        }
    }
    let files = project::git_files(root)?;
    let found = tools(root, &files)?;

    // The migration tool: the one whose files are here, a marker file deciding between tools whose files match. A tool whose marker
    // is here but none of whose migrations migate reads is named, never chosen.
    let readable: Vec<&Found> = found.iter().filter(|f| f.migrations > 0).collect();
    let ranked = |f: &Found| (f.marker.is_some(), f.migrations);
    let unique = match readable.as_slice() {
        [] => None,
        [one] => Some(*one),
        [a, b, ..] => (ranked(a) != ranked(b)).then_some(*a),
    };
    let listed = found
        .iter()
        .map(|f| match (&f.marker, f.migrations) {
            (Some(m), 0) => format!(
                "{} ({m}, but no migration in the file layout migate reads)",
                f.id
            ),
            (Some(m), n) => format!("{} ({n} migrations, {m})", f.id),
            (None, n) => format!("{} ({n} migrations)", f.id),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let known = migate_migrators::bundled()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|m| m.id)
        .collect::<Vec<_>>()
        .join(", ");
    if ask.on && !listed.is_empty() {
        eprintln!("migate: migration files here match: {listed}");
    }
    let question = format!("Migration tool ({known})");
    let id = ask
        .value(args.migrator.as_ref(), &question, unique.map(|f| f.id.as_str()))?
        .ok_or_else(|| {
            if found.is_empty() {
                format!("no migrations of any bundled tool were found; pass --migrator (one of {known})")
            } else {
                format!("could not tell which migration tool this project uses ({listed}); pass --migrator")
            }
        })?;
    let migrator: Migrator = migate_migrators::get(&id)
        .ok_or_else(|| format!("unknown migration tool `{id}`; one of {known}"))?
        .map_err(|e| e.to_string())?;

    let base_found = default_base(root);
    let base = ask.value(
        args.base.as_ref(),
        "The branch pull requests merge into",
        base_found.as_deref(),
    )?;

    let engine_found = engine_of(&migrator, root, &files);
    let engine = ask
        .value(
            args.engine.as_ref(),
            "The sandbox's database engine (sqlite, postgres, mysql, none)",
            Some(engine_found.unwrap_or("none")),
        )?
        .filter(|e| e != "none");
    if let Some(e) = &engine
        && !ENGINES.contains(&e.as_str())
    {
        return Err(format!(
            "unknown engine `{e}`; one of {}",
            ENGINES.join(", ")
        ));
    }

    let mut text = String::from(
        "# migate's settings, first written by `migate init`. Every setting:\n\
         # https://github.com/medazizktata/migate/blob/main/docs/guides/sandbox.md\n",
    );
    // Pinned to this migate or newer, so an older one in CI refuses instead of judging by older rules.
    text += &format!(
        "required_version = {}\n",
        quoted(&format!(">={}", env!("CARGO_PKG_VERSION")))
    );
    text += &format!("migrator = {}\n", quoted(&migrator.id));
    if let Some(b) = &base {
        text += &format!("base = {}\n", quoted(b));
    }
    let mut next = Vec::new();
    if let Some(engine) = &engine {
        text += &format!("\n[sandbox]\nengine = {}\n", quoted(engine));
        let command = &migrator.migrate.command;
        if command.contains("{database}") {
            let name = ask.value(
                args.database_name.as_ref(),
                "The database's name in the wrangler configuration",
                database_name(root, &files).as_deref(),
            )?;
            match name {
                Some(n) => text += &format!("database_name = {}\n", quoted(&n)),
                None => next.push(
                    "set database_name under [sandbox]: the database's name in your wrangler configuration".into(),
                ),
            }
        } else if !command.contains("{url}") && !command.contains("{db}") {
            let var = ask
                .value(
                    args.database_env.as_ref(),
                    "The variable your project reads its database's URL from",
                    Some("DATABASE_URL"),
                )?
                .unwrap_or_else(|| "DATABASE_URL".into());
            if var.is_empty()
                || var.starts_with(|c: char| c.is_ascii_digit())
                || !var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Err(format!("`{var}` is not a variable name"));
            }
            let value = if engine == "sqlite" {
                "file:{db}"
            } else {
                "{url}"
            };
            text += &format!(
                "env = {{ {var} = {} }}   # {{{}}} is the throwaway database's {}; use the form your project reads\n",
                quoted(value),
                if engine == "sqlite" { "db" } else { "url" },
                if engine == "sqlite" { "path" } else { "URL" },
            );
            next.push(format!(
                "make sure {var} is how your project finds its database, in the form it reads"
            ));
        }
        let setup = ask.value(
            args.setup.as_ref(),
            "Run in each checkout first (- for none)",
            setup_of(root, &files).as_deref(),
        )?;
        if let Some(s) = &setup {
            text += &format!("setup = {}\n", quoted(s));
        }
        let test_found = test_of(root, &files);
        let test = ask.value(
            args.test.as_ref(),
            "Your tests, run against the migrated database (- for none)",
            test_found.as_deref(),
        )?;
        match &test {
            Some(t) => text += &format!("test = {}\n", quoted(t)),
            None => next.push(
                "add test under [sandbox]: the old version's tests against the migrated database are migate's main check"
                    .into(),
            ),
        }
        next.push("check the [sandbox] values against your project: https://github.com/medazizktata/migate/blob/main/docs/guides/sandbox.md".into());
    } else {
        next.push(
            "add a [sandbox] section to run the migrations and your tests on a throwaway database: \
             https://github.com/medazizktata/migate/blob/main/docs/guides/sandbox.md (or run migate init again \
             with --engine)"
                .into(),
        );
    }
    if base.is_none() {
        next.push("set base: the branch pull requests merge into (origin/main)".into());
    }
    next.push(
        "if production has run every migration here, record them: migate ledger record --all, and commit the ledger"
            .into(),
    );
    next.push("migate check".into());

    // What is written must load as migate reads it.
    toml::from_str::<crate::config::Config>(&text).map_err(|e| {
        format!("the settings made an invalid migate.toml ({e}); please report this")
    })?;
    std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Answers {
        path,
        migrator: migrator.id,
        base,
        engine,
        found,
        next,
    })
}

/// A TOML string, escaped.
fn quoted(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// Each bundled tool with migrations or a marker file here, most likely first: migrations, a marker, then the most.
fn tools(root: &std::path::Path, files: &[String]) -> Result<Vec<Found>, String> {
    let mut found: Vec<Found> = migate_migrators::bundled()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|m| {
            let migrations = project::read(root, &m).ok()?.migrations.len();
            let marker = m
                .markers
                .iter()
                .find_map(|mk| files.iter().find(|f| is(f, mk)).cloned());
            (migrations > 0 || marker.is_some()).then_some(Found {
                id: m.id,
                migrations,
                marker,
            })
        })
        .collect();
    found.sort_by(|a, b| {
        (b.migrations > 0, b.marker.is_some(), b.migrations).cmp(&(
            a.migrations > 0,
            a.marker.is_some(),
            a.migrations,
        ))
    });
    Ok(found)
}

/// `file` is `name`, at the root or in any folder.
fn is(file: &str, name: &str) -> bool {
    file == name || file.ends_with(&format!("/{name}"))
}

/// origin's default branch, else the first of the usual names that exists.
fn default_base(root: &std::path::Path) -> Option<String> {
    let head = git(
        root,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .ok()?;
    if head.status.success() {
        let name = String::from_utf8_lossy(&head.stdout).trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    ["origin/main", "origin/master", "main", "master"]
        .into_iter()
        .find(|b| {
            git(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{b}^{{commit}}"),
                ],
            )
            .is_ok_and(|o| o.status.success())
        })
        .map(str::to_string)
}

/// The engine the tool runs on, or the one its configuration files name when they name exactly one.
fn engine_of(m: &Migrator, root: &std::path::Path, files: &[String]) -> Option<&'static str> {
    if let Some(e) = &m.engine {
        return ENGINES.iter().copied().find(|k| k == e);
    }
    let mut named = BTreeSet::new();
    for f in files
        .iter()
        .filter(|f| m.markers.iter().any(|mk| is(f, mk)))
    {
        let text = std::fs::read_to_string(root.join(f))
            .unwrap_or_default()
            .to_ascii_lowercase();
        for (word, engine) in [
            ("postgres", "postgres"),
            ("mysql", "mysql"),
            ("sqlite", "sqlite"),
        ] {
            if text.contains(word) {
                named.insert(engine);
            }
        }
    }
    // Two engines named (SQLite in development, PostgreSQL in production) is not an answer.
    (named.len() == 1)
        .then(|| named.into_iter().next())
        .flatten()
}

/// The install the root's lockfile keeps to, with the package manager's version when the project pins one or the
/// lockfile is older than today's pnpm reads (pnpm 9 and later refuse lockfile 6.0 as broken).
fn setup_of(root: &std::path::Path, files: &[String]) -> Option<String> {
    let (lock, command) = SETUPS
        .iter()
        .find(|(lock, _)| files.iter().any(|f| f == lock))?;
    let tool = command.split(' ').next().unwrap_or_default();
    let pinned = std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|p| p["packageManager"].as_str().map(str::to_string))
        .and_then(|pm| {
            // Corepack's form: `pnpm@8.15.9+sha512...`.
            let (name, version) = pm.split_once('@')?;
            let version = version.split('+').next()?;
            (name == tool && !version.is_empty()).then(|| version.to_string())
        });
    let from_lockfile = || {
        if *lock != "pnpm-lock.yaml" {
            return None;
        }
        let first = std::fs::read_to_string(root.join(lock)).ok()?;
        let version = first.lines().next()?.strip_prefix("lockfileVersion:")?;
        let version = version.trim().trim_matches(['\'', '"']);
        match version.split('.').next()? {
            "5" => Some("7".to_string()),
            "6" => Some("8".to_string()),
            _ => None,
        }
    };
    Some(match pinned.or_else(from_lockfile) {
        Some(v) => format!("npx --yes --force {tool}@{v}{}", &command[tool.len()..]),
        None => (*command).to_string(),
    })
}

/// The project's own test command: package.json's test script, RSpec, Rails' or Django's runner.
fn test_of(root: &std::path::Path, files: &[String]) -> Option<String> {
    let has = |name: &str| files.iter().any(|f| f == name);
    if has("package.json") {
        let package: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("package.json")).ok()?).ok()?;
        let script = package["scripts"]["test"].as_str()?;
        if script.contains("no test specified") {
            return None;
        }
        let runner = if has("pnpm-lock.yaml") {
            "pnpm test"
        } else if has("bun.lock") || has("bun.lockb") {
            "bun run test"
        } else if has("yarn.lock") {
            "yarn test"
        } else {
            "npm test"
        };
        return Some(runner.into());
    }
    if has(".rspec") {
        return Some("bundle exec rspec".into());
    }
    if has("bin/rails") {
        return Some("bin/rails test".into());
    }
    if has("manage.py") {
        return Some("python manage.py test".into());
    }
    None
}

/// The D1 database's name in the wrangler configuration, when it names exactly one.
fn database_name(root: &std::path::Path, files: &[String]) -> Option<String> {
    let mut names = BTreeSet::new();
    for f in files.iter().filter(|f| {
        ["wrangler.toml", "wrangler.json", "wrangler.jsonc"]
            .iter()
            .any(|n| is(f, n))
    }) {
        let text = std::fs::read_to_string(root.join(f)).unwrap_or_default();
        for line in text.lines() {
            let line = line.trim().trim_start_matches('"');
            if let Some(rest) = line.strip_prefix("database_name") {
                let value = rest.trim_start_matches(['"', ' ', '=', ':']);
                if let Some(name) = value.strip_prefix('"').and_then(|v| v.split('"').next()) {
                    names.insert(name.to_string());
                }
            }
        }
    }
    (names.len() == 1)
        .then(|| names.into_iter().next())
        .flatten()
}
