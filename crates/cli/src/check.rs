//! `migate check` and `migate ledger record`: wiring the file system and git to the core's rules.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use clap::Args;
use migate_core::ledger::{self, Ledger};
use migate_core::order::OutOfOrder;
use migate_core::rules::rule;
use migate_core::{Finding, Severity, order};
use migate_migrators::Migrator;

use crate::Outcome;
use crate::git::{AtBase, file_at_base};
use crate::output::{self, Context, Format};
use crate::{config, ledger_file, project};

#[derive(Debug, Args)]
pub struct Common {
    /// Migration tool: payload, prisma, drizzle, wrangler-d1, rails, django, supabase, dbmate (or `migrator` in migate.toml)
    #[arg(long)]
    pub migrator: Option<String>,
    /// Project directory
    #[arg(long, default_value = ".")]
    pub root: PathBuf,
    /// Ledger file, relative to the project directory [default: migate-ledger.json]
    #[arg(long)]
    pub ledger: Option<String>,
    /// Settings file (default: `<root>/migate.toml`, if present)
    #[arg(long)]
    pub config: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    #[command(flatten)]
    pub common: Common,
    /// The branch the pull request merges into; its ledger is the append-only reference [default: origin/main]
    #[arg(long)]
    pub base: Option<String>,
    /// Fail (exit 2) on anything not checked (no `[sandbox]`, no ledger, tests not run, no rows, another engine version
    /// than production's) and on lock, table-rewrite and dropped-index warnings (or `strict = true` in migate.toml)
    #[arg(long)]
    pub strict: bool,
    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[command(flatten)]
    pub common: Common,
    /// A command that prints production's applied migrations, one per line, as its history table stores them (run
    /// by the release job, with its own read-only credentials; for example `psql "$PROD_URL" -XAtc "<history query>"`)
    #[arg(long)]
    pub history_command: String,
    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
}

#[derive(Debug, Args)]
pub struct RehearseArgs {
    #[command(flatten)]
    pub common: Common,
    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
}

#[derive(Debug, Args)]
pub struct RecordArgs {
    #[command(flatten)]
    pub common: Common,
    /// Migration ids production has just run (as `migate check` names them)
    #[arg(required_unless_present = "all")]
    pub ids: Vec<String>,
    /// Record every migration in the repository. Only when adopting migate right after production has run all of them.
    #[arg(long, conflicts_with = "ids")]
    pub all: bool,
}

/// Flags, then migate.toml, then defaults.
#[derive(Debug)]
struct Settings {
    migrator: Migrator,
    root: PathBuf,
    ledger: String,
    ledger_format: ledger_file::Format,
    base: String,
    /// `base` came from the settings file, which the change itself can edit, not from `--base`.
    base_from_file: bool,
    sandbox: Option<config::Sandbox>,
    rehearsal: Option<config::Rehearsal>,
    strict: bool,
    /// The ledger path came from `--ledger`, so it applies to the base branch too.
    ledger_flag: bool,
    /// Where the settings came from, when not the default `migate.toml`.
    config: Option<PathBuf>,
}

fn settings(c: &Common, base_flag: Option<&String>) -> Result<Settings, String> {
    let file = config::load(&c.root, c.config.as_deref())?;
    let id = c
        .migrator
        .clone()
        .or(file.migrator)
        .ok_or("no migrator: pass --migrator or set `migrator` in migate.toml")?;
    Ok(Settings {
        migrator: {
            let mut m = migrator(&id)?;
            if let Some(level) = &file.out_of_order {
                m.set_out_of_order(match level.as_str() {
                    "block" => OutOfOrder::Block,
                    "warn" => OutOfOrder::Warn,
                    "allow" => OutOfOrder::Allow,
                    other => {
                        return Err(format!(
                            "out_of_order must be block, warn or allow, not {other:?}"
                        ));
                    }
                });
            }
            if let Some(dir) = &file.migrations_dir {
                m.set_migrations_dir(dir);
            }
            if let Some(query) = &file.history_query {
                m.history.query = query.clone();
                m.history.postgres = None;
                m.history.mysql = None;
            }
            m
        },
        root: c.root.clone(),
        ledger: c
            .ledger
            .clone()
            .or(file.ledger)
            .unwrap_or_else(|| "migate-ledger.json".into()),
        ledger_format: ledger_file::Format::from_config(file.ledger_format.as_deref())?,
        base_from_file: base_flag.is_none() && file.base.is_some(),
        base: base_flag
            .cloned()
            .or(file.base)
            .unwrap_or_else(|| "origin/main".into()),
        sandbox: file.sandbox,
        rehearsal: file.rehearsal,
        strict: file.strict.unwrap_or(false),
        ledger_flag: c.ledger.is_some(),
        config: c.config.clone(),
    })
}

fn migrator(id: &str) -> Result<Migrator, String> {
    match migate_migrators::get(id) {
        Some(Ok(m)) => Ok(m),
        Some(Err(e)) => Err(e.to_string()),
        None => {
            let known: Vec<String> = migate_migrators::bundled()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|m| m.id)
                .collect();
            Err(format!(
                "unknown migrator `{id}` (known: {})",
                known.join(", ")
            ))
        }
    }
}

pub fn check(args: &CheckArgs) -> Outcome {
    let format = args.format;
    crate::sandbox::on_abort(move |why| {
        if let Some(report) = output::render_failure(format, why) {
            emit(&report);
        }
    });
    let result =
        settings(&args.common, args.base.as_ref()).and_then(|s| run_check(&s).map(|r| (s, r)));
    match result {
        Ok((s, mut c)) => {
            if args.strict || s.strict {
                strict(&mut c.findings, s.sandbox.is_none());
            }
            let cx = Context {
                migrator: &s.migrator.id,
                base: &s.base,
                checked: c.checked,
                sandbox: c.sandbox.as_deref(),
                not_checked: c.not_checked.as_deref(),
                files: &c.files,
                ledger: &s.ledger,
            };
            if let Some(e) = &c.not_checked {
                eprintln!("migate: could not check: {e}");
            }
            emit(&output::render(args.format, &c.findings, &cx));
            // An error found is a failure whatever else happened; only then does "could not check" decide.
            if c.findings.iter().any(|f| f.severity == Severity::Error) {
                Outcome::Errors
            } else if c.not_checked.is_some() {
                Outcome::CouldNotCheck
            } else {
                Outcome::Clean
            }
        }
        Err(e) => {
            let e = redact(&e);
            eprintln!("migate: could not check: {e}");
            if let Some(report) = output::render_failure(args.format, &e) {
                emit(&report);
            }
            Outcome::CouldNotCheck
        }
    }
}

/// What a check found.
#[derive(Debug)]
struct Checked {
    findings: Vec<Finding>,
    /// Migration id -> its file.
    files: BTreeMap<String, String>,
    /// How many migrations were read, so an empty pass shows as one.
    checked: usize,
    /// The sandbox's engine and version, when one ran (`postgres 18.6`).
    sandbox: Option<String>,
    /// Why the sandbox could not check, when it could not. The other findings still stand.
    not_checked: Option<String>,
}

/// The findings, each migration's file, and how many migrations were read (so an empty pass is visible as one).
fn run_check(s: &Settings) -> Result<Checked, String> {
    let project = project::read(&s.root, &s.migrator)?;
    let head = ledger_file::read(&s.root.join(&s.ledger), s.ledger_format)?;
    // Where the base branch keeps its ledger, by its own migate.toml: a change that moves the ledger must carry every
    // entry, or a new empty file would freeze nothing.
    let base_path = base_ledger_path(s, &s.base)?;
    let base = match file_at_base(&s.root, &s.base, &base_path)? {
        AtBase::Found(text) => {
            ledger_file::parse(&text, &format!("{}:{base_path}", s.base), s.ledger_format)?
        }
        AtBase::Absent => Ledger::new(),
    };
    // None left is a removal the ledger can report (MG002 for each recorded one) when it records migrations and the base
    // had some under this migrator. Otherwise nothing is checked: usually the wrong migrator, or no ledger to say what
    // production ran.
    if project.migrations.is_empty()
        && (base.is_empty() && head.is_empty()
            || project::migrations_at(&s.root, &s.base, &s.migrator)?.is_empty())
    {
        found_any(&project, s)?;
    }

    // The ledger where this change branched off is what it may not rewrite: entries the base branch recorded since
    // (a release shipped meanwhile) are no removal of this change's, and merging keeps them.
    let at_fork = match crate::git::fork_point(&s.root, &s.base) {
        Some(fork) => match file_at_base(&s.root, &fork, &base_ledger_path(s, &fork)?)? {
            AtBase::Found(text) => {
                ledger_file::parse(&text, &format!("{fork}:ledger"), s.ledger_format)?
            }
            AtBase::Absent => Ledger::new(),
        },
        None => base.clone(),
    };
    let mut findings = ledger::check(&at_fork, &head, &project.files, s.migrator.checksum());
    if base_path != s.ledger {
        findings.push(Finding::new(
            "MG801",
            Severity::Note,
            s.ledger.clone(),
            format!(
                "the ledger moved from {base_path}: its entries on {} are checked against this file",
                s.base
            ),
        ));
    }
    // No ledger here or on the base: nothing is frozen, which is a fact to state, not a pass.
    if base.is_empty() && !s.root.join(&s.ledger).exists() && !project.migrations.is_empty() {
        findings.push(Finding::new(
            "MG801",
            Severity::Note,
            s.ledger.clone(),
            format!(
                "not checked: no ledger at {}, so no migration is frozen yet (MG001-MG003); after a deploy, `migate \
                 ledger record` writes it",
                s.ledger
            ),
        ));
    }
    findings.extend(itself_as_base(s)?);
    findings.extend(checks_removed(s)?);
    // Those later entries still say what production runs: this change's copy of such a migration must match them.
    let since: Ledger = base
        .iter()
        .filter(|(id, _)| !at_fork.contains_key(*id) && project.files.iter().any(|f| &f.id == *id))
        .map(|(id, e)| (id.clone(), e.clone()))
        .collect();
    for f in ledger::check(&since, &since, &project.files, s.migrator.checksum()) {
        if !findings
            .iter()
            .any(|g| g.rule == f.rule && g.object == f.object)
        {
            findings.push(f);
        }
    }

    // An entry this change adds for a migration the base branch already holds must be that copy: production runs the
    // base's, so an edited copy recorded here would freeze a version that never ran.
    for (id, entry) in head
        .iter()
        .filter(|(id, _)| !at_fork.contains_key(*id) && !base.contains_key(*id))
    {
        let Some(file) = project.files.iter().find(|f| &f.id == id) else {
            continue;
        };
        let AtBase::Found(text) = file_at_base(&s.root, &s.base, &file.path)? else {
            continue;
        };
        let held = ledger::MigrationFile {
            id: id.clone(),
            path: file.path.clone(),
            bytes: text.into_bytes(),
        };
        let held = if entry.code_sha256.is_empty() {
            held.raw_entry()
        } else {
            held.entry()
        };
        if held.sha256 != entry.sha256 {
            findings.push(Finding::new(
                "MG003",
                Severity::Error,
                id,
                format!(
                    "recorded with this change's copy, but {} holds another version, which production runs: record \
                     that one, and make the change a new migration",
                    s.base
                ),
            ));
        }
    }

    // What production ran, as versions the order models compare (the ledger stores ids).
    let version_of: BTreeMap<&str, &str> = project
        .migrations
        .iter()
        .map(|m| (m.id.as_str(), m.version.as_str()))
        .collect();
    // Production has run what the ledger records, and will have run what the base branch holds by the time this change
    // ships; without a ledger the base branch alone still shows a migration merged from an old branch.
    let at_base = project::migrations_at(&s.root, &s.base, &s.migrator)?;
    // A migration production ran keeps the version it ran under: the base's, not one this change moved it to (a
    // Drizzle journal time moved later would otherwise hide that Drizzle runs it again).
    let base_version: BTreeMap<&str, &str> = at_base
        .iter()
        .map(|m| (m.id.as_str(), m.version.as_str()))
        .collect();
    let applied: Vec<order::Ran> = base
        .keys()
        .chain(head.keys())
        .map(|id| {
            let version = base_version
                .get(id.as_str())
                .or_else(|| version_of.get(id.as_str()))
                .map_or(id.clone(), |v| (*v).to_string());
            (id.clone(), version)
        })
        .chain(at_base.iter().map(|m| (m.id.clone(), m.version.clone())))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|(id, version)| order::Ran {
            id: Some(id),
            version,
        })
        .collect();
    findings.extend(order::check(
        s.migrator.policy(),
        &project.migrations,
        &applied,
    ));
    // What each SQL migration touches, so one out of order that touches nothing run after it is a note.
    let objects = project
        .files
        .iter()
        .filter(|f| f.path.ends_with(".sql"))
        .filter_map(|f| {
            let sql = std::fs::read_to_string(s.root.join(&f.path)).ok()?;
            Some((f.id.clone(), migate_core::emptied::objects(&sql)?))
        })
        .collect();
    order::independent(
        &mut findings,
        s.migrator.policy(),
        &project.migrations,
        &applied,
        &objects,
    );

    let (mut sandbox, mut not_checked) = (None, None);
    if let Some(cfg) = &s.sandbox {
        // A sandbox that cannot check must not hide what the ledger and the order rules found without it.
        let (live, warning) = live_version(s, &base)?;
        findings.extend(warning);
        // Commands' own output reaches findings and the reason a run could not check: it can print a URL's password.
        match crate::sandbox::run(cfg, &s.migrator, &s.root, &live) {
            Ok((found, engine, untested)) => {
                findings.extend(found.into_iter().map(|mut f| {
                    f.object = redact(&f.object);
                    f.message = redact(&f.message);
                    f
                }));
                sandbox = Some(engine);
                not_checked = untested.map(|e| redact(&e));
            }
            Err(e) => not_checked = Some(redact(&e)),
        }
    }
    let files = project
        .files
        .iter()
        .map(|f| (f.id.clone(), f.path.clone()))
        .collect();
    Ok(Checked {
        findings,
        files,
        checked: project.migrations.len(),
        sandbox,
        not_checked,
    })
}

/// A `base` in the settings file that names the change itself (`HEAD`, `@`, `HEAD~0`): every check then compares the
/// change with itself and passes. `HEAD~1` is another commit, and a branch at HEAD is a push to that branch.
fn itself_as_base(s: &Settings) -> Result<Option<Finding>, String> {
    let name = s.base.split(['~', '^', '@']).next().unwrap_or_default();
    if !s.base_from_file || !(name.is_empty() || name.eq_ignore_ascii_case("HEAD")) {
        return Ok(None);
    }
    let commit = |rev: &str| -> Result<Vec<u8>, String> {
        let rev = format!("{rev}^{{commit}}");
        Ok(crate::git::git(&s.root, &["rev-parse", "--verify", "--quiet", &rev])?.stdout)
    };
    Ok((commit(&s.base)? == commit("HEAD")?).then(|| {
        Finding::new(
            "MG801",
            Severity::Error,
            "base",
            format!(
                "not checked: base = {:?} in the settings is the change itself, so it was compared with itself; name \
                 the branch it merges into",
                s.base
            ),
        )
        .at(settings_file(s), 1)
    }))
}

/// The settings file as the project names it, for a finding to point at.
fn settings_file(s: &Settings) -> String {
    s.config
        .as_ref()
        .map_or("migate.toml".into(), |p| p.display().to_string())
}

/// The checks this change takes out of its own settings: the `[sandbox]` section, or the old version's tests in it.
/// Compared with the settings where the change branched off, as the ledger is. A marker on a line the change adds to
/// the settings file accepts it, with a reason; one already there was for an earlier change.
fn checks_removed(s: &Settings) -> Result<Vec<Finding>, String> {
    let (test, path) = match &s.sandbox {
        Some(sandbox) if sandbox.test.is_some() => return Ok(Vec::new()),
        sandbox => (sandbox.is_some(), s.config.clone()),
    };
    let path = path.unwrap_or_else(|| s.root.join("migate.toml"));
    let Some((top, rel)) = in_repository(&s.root, &path) else {
        return Ok(Vec::new()); // a settings file outside the repository is not the change's to edit
    };
    let fork = crate::git::fork_point(&s.root, &s.base).unwrap_or_else(|| s.base.clone());
    let AtBase::Found(before) = file_at_base(&top, &fork, &rel)? else {
        return Ok(Vec::new());
    };
    // Read as plain TOML: a key this version of migate does not know is no reason to skip the comparison.
    let was: toml::Table = toml::from_str(&before).map_err(|e| format!("{fork}:{rel}: {e}"))?;
    let Some(sandbox) = was.get("sandbox") else {
        return Ok(Vec::new());
    };
    let (object, what, left) = if !test {
        (
            "sandbox",
            "[sandbox]",
            "neither the live version's tests nor the schema comparison judged its migrations",
        )
    } else if sandbox.get("test").is_some() {
        (
            "sandbox.test",
            "`test` under [sandbox]",
            "the live version's tests did not judge its migrations",
        )
    } else {
        return Ok(Vec::new());
    };
    let file = settings_file(s);
    let finding = Finding::new(
        "MG801",
        Severity::Error,
        object,
        format!(
            "not checked: this change removes {what} from {file}, so {left}. Put it back, or accept it on a line of \
             that file: `# migate: contract not-checked {object} -- <reason>`"
        ),
    );
    let now = std::fs::read_to_string(&path).unwrap_or_default();
    let old: BTreeSet<&str> = before.lines().map(str::trim).collect();
    let added: String = now
        .lines()
        .map(|l| if old.contains(l.trim()) { "" } else { l })
        .flat_map(|l| [l, "\n"])
        .collect();
    let (markers, malformed) = migate_core::contract::parse(&file, &added);
    let mut out = migate_core::contract::apply(vec![finding], &markers);
    out.extend(malformed);
    let at = |f: Finding| f.at(file.clone(), 1);
    Ok(out.into_iter().map(at).collect())
}

/// `path` as its repository's top folder and the path below it, or `None` outside the repository. The file itself may
/// be gone.
fn in_repository(root: &std::path::Path, path: &std::path::Path) -> Option<(PathBuf, String)> {
    let out = crate::git::git(root, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
        .canonicalize()
        .ok()?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    let full = parent.canonicalize().ok()?.join(path.file_name()?);
    let rel = full.strip_prefix(&top).ok()?.to_str()?.to_string();
    Some((top, rel))
}

/// No migration found means nothing was checked: usually the wrong migrator, so name the ones whose layout matches.
fn found_any(project: &project::Project, s: &Settings) -> Result<(), String> {
    if !project.migrations.is_empty() {
        return Ok(());
    }
    let dirs = project::migration_dirs(&s.root, &s.migrator)?;
    if !dirs.is_empty() {
        return Err(format!(
            "no {} migrations found in {}, so nothing was checked; this migrator's files are in {}: set migrations_dir \
             in migate.toml to the one this check is for",
            s.migrator.id,
            s.root.display(),
            dirs.join(", ")
        ));
    }
    let fitting: Vec<String> = migate_migrators::bundled()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|m| project::read(&s.root, m).is_ok_and(|p| !p.migrations.is_empty()))
        .map(|m| m.id)
        .collect();
    let hint = if fitting.is_empty() {
        "no bundled migrator matches any file here either".to_string()
    } else {
        format!("files here match: {}", fitting.join(", "))
    };
    Err(format!(
        "no {} migrations found in {}, so nothing was checked; {hint}",
        s.migrator.id,
        s.root.display()
    ))
}

/// `migate history`: production's history against the repository and the ledger (MG010-MG012), at release.
pub fn history(args: &HistoryArgs) -> Outcome {
    match settings(&args.common, None).and_then(|s| run_history(args, &s).map(|r| (s, r))) {
        Ok((s, (mut findings, files, applied))) => {
            // Each line the history command printed is a migration id to migate, a connection banner included.
            for f in &mut findings {
                f.object = redact(&f.object);
                f.message = redact(&f.message);
            }
            let cx = Context {
                migrator: &s.migrator.id,
                base: "production",
                checked: applied,
                sandbox: None,
                not_checked: None,
                files: &files,
                ledger: &s.ledger,
            };
            emit(&output::render(args.format, &findings, &cx));
            if findings.iter().any(|f| f.severity == Severity::Error) {
                Outcome::Errors
            } else {
                Outcome::Clean
            }
        }
        Err(e) => {
            let e = redact(&e);
            eprintln!("migate: could not check: {e}");
            if let Some(report) = output::render_failure(args.format, &e) {
                emit(&report);
            }
            Outcome::CouldNotCheck
        }
    }
}

type History = (Vec<Finding>, BTreeMap<String, String>, usize);

fn run_history(args: &HistoryArgs, s: &Settings) -> Result<History, String> {
    let project = project::read(&s.root, &s.migrator)?;
    let ledger = ledger_file::read(&s.root.join(&s.ledger), s.ledger_format)?;
    let out = std::process::Command::new("sh")
        .args(["-c", &args.history_command])
        .current_dir(&s.root)
        .output()
        .map_err(|e| format!("the history command could not start: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "the history command failed ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim_end()
        ));
    }
    let applied: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if applied.is_empty() {
        return Err(
            "the history command printed no migration, so production's history could not be compared (a wrong \
             query or database reads as empty)"
                .into(),
        );
    }
    let findings = migate_core::history::compare(&applied, &project.migrations, &ledger);
    let files = project
        .files
        .iter()
        .map(|f| (f.id.clone(), f.path.clone()))
        .collect();
    Ok((findings, files, applied.len()))
}

/// `migate rehearse`, in the release job: the pending migrations on a copy of production, timed, with the copy's own
/// history compared with the repository and the ledger. Credentials in any message are hidden.
pub fn rehearse(args: &RehearseArgs) -> Outcome {
    let format = args.format;
    crate::sandbox::on_abort(move |why| {
        if let Some(report) = output::render_failure(format, why) {
            emit(&report);
        }
    });
    match settings(&args.common, None).and_then(|s| run_rehearse(&s).map(|r| (s, r))) {
        Ok((s, (mut findings, files, r))) => {
            let not_checked = r.not_checked.as_deref().map(redact);
            for f in &mut findings {
                f.object = redact(&f.object);
                f.message = redact(&f.message);
            }
            let sandbox = format!(
                "{}, migrations took {:.1} s",
                r.engine,
                r.took.as_secs_f64()
            );
            eprintln!(
                "migate: the migrations took {:.1} s on the copy",
                r.took.as_secs_f64()
            );
            let cx = Context {
                migrator: &s.migrator.id,
                base: "production (a copy)",
                checked: r.applied.len(),
                sandbox: Some(&sandbox),
                not_checked: not_checked.as_deref(),
                files: &files,
                ledger: &s.ledger,
            };
            if let Some(e) = &not_checked {
                eprintln!("migate: could not rehearse: {e}");
            }
            emit(&output::render(args.format, &findings, &cx));
            if findings.iter().any(|f| f.severity == Severity::Error) {
                Outcome::Errors
            } else if not_checked.is_some() {
                Outcome::CouldNotCheck
            } else {
                Outcome::Clean
            }
        }
        Err(e) => {
            let e = redact(&e);
            eprintln!("migate: could not rehearse: {e}");
            if let Some(report) = output::render_failure(args.format, &e) {
                emit(&report);
            }
            Outcome::CouldNotCheck
        }
    }
}

type Rehearsal = (
    Vec<Finding>,
    BTreeMap<String, String>,
    crate::sandbox::Rehearsed,
);

fn run_rehearse(s: &Settings) -> Result<Rehearsal, String> {
    let cfg = s.sandbox.as_ref().ok_or(
        "a rehearsal runs the project's migrate command as a check would: add a [sandbox] section",
    )?;
    let r = s
        .rehearsal
        .as_ref()
        .ok_or("no [rehearsal] section in migate.toml: it says how to make a copy of production")?;
    let project = project::read(&s.root, &s.migrator)?;
    let ledger = ledger_file::read(&s.root.join(&s.ledger), s.ledger_format)?;
    let ran: BTreeSet<String> = ledger.keys().cloned().collect();
    let rehearsed = crate::sandbox::rehearse(cfg, r, &s.migrator, &s.root, &ran)?;
    let mut findings = if rehearsed.applied.is_empty() {
        vec![Finding::new(
            "MG801",
            Severity::Warning,
            "history",
            "not checked: the copy's migration history is empty, so it was not compared with the repository (is it \
             a copy of production?)"
                .to_string(),
        )]
    } else {
        migate_core::history::compare(&rehearsed.applied, &project.migrations, &ledger)
    };
    findings.extend(rehearsed.findings.iter().cloned());
    let files = project
        .files
        .iter()
        .map(|f| (f.id.clone(), f.path.clone()))
        .collect();
    Ok((findings, files, rehearsed))
}

/// `text` with credentials hidden: those of any URL (`postgres://user:secret@host` becomes `postgres://***@host`), and
/// the value of any `password=`, `token=` and the like, as a URL's parameter, a connection string or a variable.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c == '?' || c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***");
                rest = &tail[at..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    redact_values(&out)
}

fn redact_values(text: &str) -> String {
    const SECRET: [&str; 6] = ["password", "passwd", "pwd", "pass", "secret", "token"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('=') {
        let (head, tail) = rest.split_at(i + 1);
        out.push_str(head);
        rest = tail;
        let key = head[..i]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !SECRET.iter().any(|s| key.ends_with(s)) {
            continue;
        }
        let end = match tail.chars().next() {
            // A quoted value ends at its quote, not at one a backslash escapes.
            Some(quote @ ('\'' | '"')) => {
                let mut escaped = false;
                tail.char_indices()
                    .skip(1)
                    .find(|(_, c)| {
                        let closes = *c == quote && !escaped;
                        escaped = *c == '\\' && !escaped;
                        closes
                    })
                    .map_or(tail.len(), |(at, _)| at + 1)
            }
            _ => tail
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | '\''))
                .unwrap_or(tail.len()),
        };
        if end > 0 {
            out.push_str("***");
            rest = &tail[end..];
        }
    }
    out.push_str(rest);
    out
}

pub fn record(args: &RecordArgs) -> Outcome {
    match settings(&args.common, None).and_then(|s| run_record(args, &s)) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("migate: could not record: {e}");
            Outcome::CouldNotCheck
        }
    }
}

/// The ledger's path at `rev`: the `--ledger` flag when given, else what `rev`'s own migate.toml names, else the
/// default. Only the default settings file is read at `rev`; an explicit `--config` applies to both.
fn base_ledger_path(s: &Settings, rev: &str) -> Result<String, String> {
    if s.ledger_flag || s.config.is_some() {
        return Ok(s.ledger.clone());
    }
    Ok(match file_at_base(&s.root, rev, "migate.toml")? {
        AtBase::Found(text) => toml::from_str::<config::Config>(&text)
            .map_err(|e| format!("{rev}:migate.toml: {e}"))?
            .ledger
            .unwrap_or_else(|| "migate-ledger.json".into()),
        AtBase::Absent => "migate-ledger.json".into(),
    })
}

/// `--strict`: whatever was not checked fails the gate, since exit 0 must mean "checked and safe". The not-checked
/// findings (MG801, MG806, the tests not run) become errors, and a check with no `[sandbox]` gets one. So do the
/// warnings of a lock, a rewrite or a dropped index, unless a contract marker accepted them (a note by then).
fn strict(findings: &mut Vec<Finding>, no_sandbox: bool) {
    for f in findings.iter_mut() {
        let unchecked = matches!(f.rule, "MG801" | "MG806")
            || (f.rule == "MG810" && f.severity == Severity::Note);
        let locks = f.severity == Severity::Warning
            && (f.rule == "MG402" || rule(f.rule).is_some_and(|r| r.axes == "L"));
        if (unchecked || locks) && f.severity != Severity::Error {
            f.severity = Severity::Error;
            f.message = format!("{} (--strict)", f.message);
        }
    }
    // Said already when the change itself removed it.
    if no_sandbox && !findings.iter().any(|f| f.object == "sandbox") {
        findings.push(Finding::new(
            "MG801",
            Severity::Error,
            "sandbox",
            "not checked: no [sandbox] in migate.toml, so the primary check (the live version's tests on the migrated \
             database) did not run (--strict)",
        ));
    }
}

/// The file beside the ledger that names the commit production runs, as `migate ledger record` last saw it.
fn deployed_file(ledger: &str) -> String {
    format!("{ledger}.deployed")
}

/// The version still serving traffic, for the sandbox: the commit `<ledger>.deployed` names on the base branch, when
/// it is there and in this clone; else the base branch's tip, with a warning when production plainly runs an older
/// version (the base holds migrations its ledger does not record).
fn live_version(s: &Settings, base_ledger: &Ledger) -> Result<(String, Option<Finding>), String> {
    let record = deployed_file(&base_ledger_path(s, &s.base)?);
    if let AtBase::Found(text) = file_at_base(&s.root, &s.base, &record)? {
        let commit = text.trim().to_string();
        let known = crate::git::git(
            &s.root,
            &["cat-file", "-e", &format!("{commit}^{{commit}}")],
        )
        .is_ok_and(|o| o.status.success());
        if known {
            eprintln!(
                "migate: the live version is {commit} ({record} on {}), not the branch's tip",
                s.base
            );
            return Ok((commit, None));
        }
        return Ok((
            s.base.clone(),
            Some(Finding::new(
                "MG801",
                Severity::Warning,
                record,
                format!(
                    "not checked against the live version: the deployed commit {commit} is not in this clone (fetch \
                     its history, `fetch-depth: 0`), so the sandbox ran {}'s tip",
                    s.base
                ),
            )),
        ));
    }
    if base_ledger.is_empty() {
        return Ok((s.base.clone(), None));
    }
    let unrecorded = project::migrations_at(&s.root, &s.base, &s.migrator)?
        .into_iter()
        .filter(|m| !base_ledger.contains_key(&m.id))
        .count();
    let warning = (unrecorded > 0).then(|| {
        Finding::new(
            "MG801",
            Severity::Warning,
            s.ledger.clone(),
            format!(
                "not checked against the live version: {unrecorded} migration(s) on {} are not in its ledger, so \
                 production still runs an older version than the sandbox tested; `migate ledger record` after each \
                 deploy also writes {record}, naming the version to test",
                s.base
            ),
        )
    });
    Ok((s.base.clone(), warning))
}

fn run_record(args: &RecordArgs, s: &Settings) -> Result<Outcome, String> {
    let project = project::read(&s.root, &s.migrator)?;
    let path = s.root.join(&s.ledger);
    let _held = ledger_file::lock(&path)?;
    let mut ledger = ledger_file::read(&path, s.ledger_format)?;
    if args.all {
        found_any(&project, s)?;
    }
    let ids: Vec<String> = if args.all {
        project.files.iter().map(|f| f.id.clone()).collect()
    } else {
        args.ids.clone()
    };
    let (mut refused, mut said) = (false, String::new());
    for id in &ids {
        let Some(file) = project.files.iter().find(|f| &f.id == id) else {
            let known: Vec<&str> = project.files.iter().map(|f| f.id.as_str()).collect();
            let shown = known
                .iter()
                .take(10)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            let more = known.len().saturating_sub(10);
            return Err(format!(
                "no migration file for `{id}`; the {} ids here are: {shown}{}",
                s.migrator.id,
                if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                }
            ));
        };
        let entry = match s.ledger_format {
            ledger_file::Format::Sha256 => file.raw_entry(),
            ledger_file::Format::Migate => file.entry(),
        };
        match ledger.get(id) {
            Some(existing) if *existing == entry => {
                said.push_str(&format!("already recorded: {id}\n"))
            }
            Some(_) => {
                eprintln!(
                    "error: `{id}` is already in the ledger with other hashes; the ledger is append-only"
                );
                refused = true;
            }
            None => {
                ledger.insert(id.clone(), entry);
                said.push_str(&format!("recorded: {id}\n"));
            }
        }
    }
    if refused {
        emit(&said);
        return Ok(Outcome::Errors);
    }
    // Written before anything is said, so a reader that leaves early (`| head`) cannot cost the ledger.
    ledger_file::write(&path, &ledger, s.ledger_format)?;
    // The commit production now runs, beside the ledger: `migate check` tests that version, not the base branch's tip.
    if let Some(commit) = crate::git::git(&s.root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    {
        let deployed = s.root.join(deployed_file(&s.ledger));
        std::fs::write(&deployed, format!("{commit}\n"))
            .map_err(|e| format!("{}: {e}", deployed.display()))?;
        said.push_str(&format!("deployed: {commit}\n"));
    }
    emit(&said);
    Ok(Outcome::Clean)
}

/// Standard output that tolerates a reader leaving early (`migate ... | head`): what is left is dropped, not a panic.
fn emit(text: &str) {
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_promotes_lock_and_index_warnings_and_nothing_else_checked() {
        let after = |rule, severity| {
            let mut f = vec![Finding::new(rule, severity, "public.users", "x")];
            strict(&mut f, false);
            f[0].severity
        };
        for rule in [
            "MG206", "MG208", "MG402", "MG411", "MG412", "MG413", "MG414",
        ] {
            assert_eq!(after(rule, Severity::Warning), Severity::Error, "{rule}");
            // A note is a finding a marker accepted, or one with no cost.
            assert_eq!(after(rule, Severity::Note), Severity::Note, "{rule}");
        }
        for rule in ["MG004", "MG216", "MG701", "MG814", "MG820"] {
            assert_eq!(after(rule, Severity::Warning), Severity::Warning, "{rule}");
        }
    }
}
