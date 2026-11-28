//! The throwaway-database run (`[sandbox]` in migate.toml), SQLite for now.
//!
//! Two git worktrees, one database: migrate it at the base commit, read the schema, migrate it at HEAD, read it again;
//! diff and classify; then run the base version's tests against the migrated database, which is what the version still
//! serving traffic meets after the deploy (`docs/research/spike-7.md`, `spike-31.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use migate_core::contract;
use migate_core::diff::{Change, classify_with, diff};
use migate_core::engine::{Database, TriggerProbe};
use migate_core::schema::{Detail, Kind, Snapshot};
use migate_core::{Finding, Severity};
use migate_migrators::Migrator;

use crate::config::{Engine, Sandbox};
use crate::{engines, project};
use migate_migrators::tools;

/// Variables passed from migate's own environment without being asked for: the operating system's. A toolchain's
/// own (language managers) are listed in the bundled tools.toml.
const PASSED: [&str; 10] = [
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "TMPDIR", "TEMP", "TMP", "LANG",
];
const PASSED_PREFIXES: [&str; 2] = ["LC_", "XDG_"];

/// The findings, and which engine and version the throwaway database ran (`postgres 18.6`).
pub fn run(
    cfg: &Sandbox,
    migrator: &Migrator,
    root: &Path,
    base: &str,
) -> Result<(Vec<Finding>, String), String> {
    on_signals();
    let limit = match &cfg.timeout {
        Some(t) => crate::config::duration(t).map_err(|e| format!("[sandbox] timeout: {e}"))?,
        None => Duration::from_secs(3600),
    };
    // Dropped when the run returns, which ends the watch.
    let (_running, finished) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if finished.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            abort(&format!(
                "migate: the sandbox run passed its time limit of {}s ([sandbox] timeout); it was stopped and removed. \
                 Nothing was checked",
                limit.as_secs()
            ));
        }
    });
    let tmp = TempDir::create()?;
    // Which repository this run's worktrees belong to, for a later run's sweep should this one be killed.
    // Absolute: the root is often `.`, which a later run elsewhere would read as its own repository.
    let repo = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let _ = std::fs::write(tmp.0.join("repo"), repo.as_os_str().as_encoded_bytes());
    sweep(root, &tmp.0);
    let dir = tmp.0.join("db");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = cfg.database_name.clone().unwrap_or_default();
    // Where the migrator records what ran, on this engine.
    let history = match cfg.engine {
        Engine::Postgres => migrator
            .history
            .postgres
            .as_deref()
            .unwrap_or(&migrator.history.query),
        Engine::Sqlite => &migrator.history.query,
    };
    // The migrator's location goes with its own command; a project that replaces the command says where it writes.
    let tool_location = migrator
        .migrate
        .database
        .as_deref()
        .filter(|_| cfg.migrate.is_none());
    let in_dir = |s: &str| s.replace("{dir}", &dir.to_string_lossy());
    // A server is started and recorded under the lock, as `sh` does: an interrupt either stops it or comes first.
    // One started again (its port was taken) replaces the one that exited, whose pid may be reused.
    let mut started = None;
    let sandbox = engines::start(
        cfg,
        &dir,
        cfg.database.as_deref().or(tool_location).map(in_dir),
        &mut |command| {
            let mut l = live();
            let child = command.spawn()?;
            l.servers.retain(|s| Some(*s) != started);
            started = Some(child.id());
            l.servers.push(child.id());
            Ok(child)
        },
    )?;
    let mut placeholders = sandbox.placeholders();
    if let Some(bundle) = migrator.migrate.files.as_deref() {
        let folder = tmp.0.join("files");
        for (rel, content) in migate_migrators::files(bundle) {
            let path = folder.join(rel);
            std::fs::create_dir_all(path.parent().unwrap_or(&folder))
                .and_then(|()| std::fs::write(&path, content))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        placeholders.push(("files", folder.to_string_lossy().into_owned()));
    }
    let vars = |s: &str| {
        let mut s = in_dir(s).replace("{database}", &name);
        for (key, value) in &placeholders {
            s = s.replace(&format!("{{{key}}}"), value);
        }
        s
    };

    let command = cfg.migrate.as_deref().unwrap_or(&migrator.migrate.command);
    if command.contains("{database}") && cfg.database_name.is_none() {
        return Err(format!(
            "the {} migrate command needs the database's name: set `database_name` under [sandbox] in migate.toml \
             (the name or binding in the project's own configuration)",
            migrator.id
        ));
    }
    let migrate = vars(command);
    let mut env: BTreeMap<String, String> = std::env::vars()
        .filter(|(k, _)| {
            PASSED.contains(&k.as_str())
                || PASSED_PREFIXES.iter().any(|p| k.starts_with(p))
                || tools().pass_env.contains(k)
                || tools()
                    .pass_env_prefixes
                    .iter()
                    .any(|p| k.starts_with(p.as_str()))
                || cfg.pass_env.contains(k)
        })
        .collect();
    env.extend(
        migrator
            .migrate
            .env
            .iter()
            .chain(&cfg.env)
            .map(|(k, v)| (k.clone(), vars(v))),
    );
    // The migrate command also gets the migrator's run mode; the config's own values still win.
    // The project's own temp files (test runners, Wrangler) go in the run's folder, so its cleanup takes them too.
    let scratch = tmp.0.join("tmp");
    std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    for var in ["TMPDIR", "TEMP", "TMP"] {
        env.insert(var.into(), scratch.to_string_lossy().into_owned());
    }
    // Tools that would write under HOME are pointed into the run (tools.toml); a value the configuration sets wins.
    for (var, value) in &tools().env {
        env.entry(var.clone()).or_insert_with(|| vars(value));
    }
    let kept = Kept::new(cfg.keep_output.as_deref().map(|p| root.join(p)))?;
    let mut migrate_env = env.clone();
    migrate_env.extend(
        migrator
            .migrate
            .migrate_env
            .iter()
            .chain(&cfg.env)
            .map(|(k, v)| (k.clone(), vars(v))),
    );

    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    if !git(root, &["status", "--porcelain", "--", "."])?.is_empty() {
        eprintln!(
            "migate: note: uncommitted changes are not part of the sandbox run, which uses HEAD"
        );
    }
    let checkouts = Checkouts(
        Checkout::add(root, base, &tmp.0.join("base"))?,
        Checkout::add(root, "HEAD", &tmp.0.join("head"))?,
    );
    let (base_dir, head_dir) = (
        checkouts.0.0.join(prefix.trim()),
        checkouts.1.0.join(prefix.trim()),
    );
    // What the migrator's deploy sets up outside the migrations (Supabase's roles.sql), and production therefore
    // already has: once, before any migration, from head, whose deploy runs it. A project's own command does its own.
    let prepare = || -> Result<(), String> {
        let Some(command) = migrator
            .migrate
            .before
            .as_deref()
            .filter(|_| cfg.migrate.is_none())
        else {
            return Ok(());
        };
        let out = kept.save("head-before", sh(&vars(command), &head_dir, &env)?)?;
        if out.status.success() {
            return Ok(());
        }
        Err(format!(
            "the {} migrator's set-up before the migrations failed in the head checkout (`{}`):\n{}",
            migrator.id,
            vars(command),
            tail(&out)
        ))
    };

    // The migrations this change adds: where findings point, and the only place contract markers count (an old marker
    // would otherwise accept future changes).
    let at_base: BTreeSet<String> = project::read(&base_dir, migrator)?
        .files
        .into_iter()
        .map(|f| f.path)
        .collect();
    let added: Vec<(String, String)> = project::read(&head_dir, migrator)?
        .files
        .into_iter()
        .filter(|f| !at_base.contains(&f.path))
        .map(|f| (f.path, String::from_utf8_lossy(&f.bytes).into_owned()))
        .collect();
    // Syntax production's engine version lacks, in the SQL migrations this change adds. Any other migration, on an
    // engine that reads rather than runs production's version, is checked through the schema it leaves (below), and
    // what that cannot see is said to be unchecked instead of passing silently.
    let (mut too_new, mut unread) = (Vec::new(), false);
    if let Some(target) = &cfg.target_version {
        for (path, text) in &added {
            if !path.ends_with(".sql") {
                if sandbox.newer_syntax("", target)?.is_some() {
                    too_new.push(
                        Finding::new(
                            "MG801",
                            Severity::Warning,
                            "target_version",
                            format!(
                                "not a SQL file, so only the schema it leaves was checked for syntax newer than \
                                 production's {target} (MG701); a statement that leaves no trace in the schema, \
                                 such as ALTER TABLE ... DROP COLUMN, was not"
                            ),
                        )
                        .at(path.clone(), 0),
                    );
                    unread = true;
                }
                continue;
            }
            for (line, feature, since) in sandbox.newer_syntax(text, target)?.unwrap_or_default() {
                too_new.push(
                    Finding::new(
                        "MG701",
                        Severity::Error,
                        feature,
                        format!("needs version {since}; production runs {target} (target_version), so it fails at deploy"),
                    )
                    .at(path.clone(), line),
                );
            }
        }
    }
    // Squawk, where installed, on the PostgreSQL migrations this change adds (MG820).
    if matches!(cfg.engine, Engine::Postgres) {
        too_new.extend(crate::linters::squawk(
            &head_dir,
            &added,
            cfg.target_version.as_deref(),
        ));
    }
    // Rows a SQL migration deletes outright, read from its text: MG105 counts rows, and a table the seed left empty
    // loses none.
    for (path, text) in added.iter().filter(|(p, _)| p.ends_with(".sql")) {
        for (line, table) in migate_core::emptied::emptied_tables(text)
            .into_iter()
            .filter(|(_, t)| !host_table(t.rsplit('.').next().unwrap_or(t)))
        {
            too_new.push(
                Finding::new(
                    "MG107",
                    Severity::Error,
                    table,
                    "every row deleted (a DELETE without WHERE, or a TRUNCATE): production loses them, whatever the \
                     sandbox's database held",
                )
                .at(path.clone(), line),
            );
        }
    }
    let (mut markers, mut bad_markers) = (Vec::new(), Vec::new());
    for (path, text) in &added {
        let (m, bad) = contract::parse(path, text);
        markers.extend(m);
        bad_markers.extend(bad);
    }
    let marked_files = cfg
        .contract_marker
        .as_deref()
        .map_or_else(Vec::new, |word| project_markers(&added, word));

    // No migrations at base: the version still serving traffic predates this migration set, so it uses nothing they
    // create, and there is no database to start from (Wrangler, for one, refuses a migrations folder that does not
    // exist yet). The checks of the migrations' text above still apply.
    if at_base.is_empty() {
        // The first migrations still run, on an empty database: one that fails would fail at deploy (MG803).
        if let Some(rel) = &cfg.shared {
            share(rel, &dir.join("shared"), &[&head_dir])?;
        }
        if let Some(setup) = &cfg.setup {
            let out = kept.save("head-setup", sh(&vars(setup), &head_dir, &env)?)?;
            if !out.status.success() {
                return Err(format!(
                    "the setup command failed in the head checkout:\n{}",
                    tail(&out)
                ));
            }
        }
        prepare()?;
        eprintln!("migate: no migrations at {base}; running the first ones on an empty database");
        let out = kept.save("head-migrate", sh(&migrate, &head_dir, &migrate_env)?)?;
        let mut findings = too_new;
        if !out.status.success() {
            findings.push(Finding::new(
                "MG803",
                Severity::Error,
                "head migrations",
                format!(
                    "the first migrations fail on an empty database:\n{}",
                    tail(&out)
                ),
            ));
        }
        findings.push(Finding::new(
            "MG810",
            Severity::Note,
            "base tests",
            format!(
                "not run: the version at {base} has no migrations here, so it uses nothing they create (if they moved \
                 rather than started, set migrations_dir)"
            ),
        ));
        let findings = finish(findings, &added, &marked_files, markers, bad_markers);
        return Ok((findings, "not started: no migrations at base".into()));
    }

    if let Some(rel) = &cfg.shared {
        share(rel, &dir.join("shared"), &[&base_dir, &head_dir])?;
    }

    if let Some(setup) = &cfg.setup {
        for (name, d) in [("base", &base_dir), ("head", &head_dir)] {
            let out = kept.save(&format!("{name}-setup"), sh(&vars(setup), d, &env)?)?;
            if !out.status.success() {
                return Err(format!(
                    "the setup command failed in the {name} checkout:\n{}",
                    tail(&out)
                ));
            }
        }
    }

    prepare()?;
    eprintln!("migate: migrating a throwaway database to {base}");
    let mut out = kept.save("base-migrate", sh(&migrate, &base_dir, &migrate_env)?)?;
    if !out.status.success() {
        // One retry, for set-up only: a dropped connection should not cost the verdict. The head migrations get none,
        // since their failure is a finding (MG803).
        eprintln!(
            "migate: the migrate command failed at {base}; running it once again:\n{}",
            tail(&out)
        );
        out = kept.save("base-migrate-again", sh(&migrate, &base_dir, &migrate_env)?)?;
    }
    if !out.status.success() {
        // Its own output says why: a migration failing on an empty database, or a command that cannot run here (a tool
        // not installed where it runs, the wrong folder). Naming one cause would mislead on the other.
        return Err(format!(
            "the migrate command failed at {base}, before anything could be checked (`{migrate}`, run at the \
             repository root):\n{}",
            tail(&out)
        ));
    }
    let not_migrated = |why: String| {
        format!(
            "MG804 sandbox-not-migrated: {why}. The migrate command probably wrote somewhere else: check that it is \
             told where the database is ({{db}} in a variable under [sandbox] env, or {{dir}} in a flag such as \
             --persist-to), and that [sandbox] database names the file it writes"
        )
    };
    let db = sandbox.open(history).map_err(not_migrated)?;
    let ran = project::read(&base_dir, migrator)?.migrations.len();
    if ran > 0 {
        let rows = db
            .count_rows(history)
            .map_err(|e| not_migrated(format!("its migration history cannot be read ({e})")))?;
        if rows == 0 {
            return Err(not_migrated(format!(
                "its migration history is empty after {ran} base migrations"
            )));
        }
    }
    let before = without_host_tables(db.snapshot()?);
    let invalid =
        |why: String| format!("MG813 old-version-run-invalid: {why}. Nothing was checked");

    if let Some(seed) = &cfg.seed {
        let out = kept.save("seed", sh(&vars(seed), &base_dir, &env)?)?;
        if !out.status.success() {
            return Err(format!("the seed command failed:\n{}", tail(&out)));
        }
    }
    // Calibration, before the check: the tests must pass on their own version's database.
    if let Some(test) = &cfg.test {
        eprintln!("migate: running the base version's tests on its own database first");
        let mut out = kept.save("base-test", sh(&vars(test), &base_dir, &env)?)?;
        if !out.status.success() {
            // One retry: a one-off flake (a busy database while a runtime starts) should not cost the verdict.
            eprintln!(
                "migate: the base version's tests failed on their own database; running them once again:\n{}",
                tail(&out)
            );
            out = kept.save("base-test-again", sh(&vars(test), &base_dir, &env)?)?;
        }
        if !out.status.success() {
            return Err(invalid(format!(
                "the base version's tests fail on the database at {base}, before any new migration, so their \
                 result after one would mean nothing:\n{}",
                tail(&out)
            )));
        }
    }
    let rows_before = project_keys(db.row_counts()?);
    let unmodelled_before = db.unmodelled()?;
    let privileges_before = db.privileges()?;
    let behind_before = db.sequences_behind()?;
    let replication_before = db.replication()?;
    let storage_before = db.table_storage()?;
    let values_before = project_keys(db.value_counts()?);
    let schema_before = if unread {
        db.schema_sql()?
    } else {
        BTreeMap::new()
    };
    let identities_before = db.table_identities()?;

    db.watch_locks()?;
    eprintln!("migate: migrating it to HEAD");
    let out = kept.save("head-migrate", sh(&migrate, &head_dir, &migrate_env)?)?;
    let locks = db.locks_taken()?;
    let after = without_host_tables(db.snapshot()?);
    // Read now: migate's own calibration writes to the file later, which would record migate's version instead.
    let newer_writer = db.newer_writer();
    let target_gap = match &cfg.target_version {
        Some(target) => db.target_gap(target)?,
        None => None,
    };
    let mut findings = too_new;
    findings.extend(migate_core::lock::unguarded(&locks));
    // Values an UPDATE replaces in every row with one literal, read from its text: a count of values cannot see them
    // change. Only a column there at base holds anything; filling a column the change adds is a backfill.
    let at_base = |table: &str, column: &str| {
        let (ns, name) = table
            .rsplit_once('.')
            .map_or((None, table), |(n, t)| (Some(n), t));
        before.objects().iter().any(|o| {
            o.kind() == Kind::Column
                && o.name.eq_ignore_ascii_case(column)
                && o.parent
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(name))
                && ns.is_none_or(|n| o.namespace.eq_ignore_ascii_case(n))
        })
    };
    for (path, text) in added.iter().filter(|(p, _)| p.ends_with(".sql")) {
        for (line, table, column) in migate_core::emptied::overwritten(text) {
            if at_base(&table, &column) {
                findings.push(
                    Finding::new(
                        "MG107",
                        Severity::Error,
                        format!("{table}.{column}"),
                        "every row's value replaced by one literal (an UPDATE without WHERE): production loses \
                         what each row held",
                    )
                    .at(path.clone(), line),
                );
            }
        }
    }
    // A parent rebuilt in place takes its cascading children with it when it is dropped (drizzle-orm#4938).
    let identities_after = db.table_identities()?;
    let rebuilt: BTreeSet<&String> = identities_before
        .iter()
        .filter(|(table, page)| identities_after.get(*table).is_some_and(|now| now != *page))
        .map(|(table, _)| table)
        .collect();
    for o in before.objects() {
        let Detail::ForeignKey(fk) = &o.detail else {
            continue;
        };
        let parent = format!("{}.{}", fk.ref_namespace, fk.ref_table);
        let what = match fk.on_delete.to_ascii_uppercase().as_str() {
            "CASCADE" => "deletes",
            "SET NULL" | "SET DEFAULT" => "blanks the reference in",
            _ => continue,
        };
        // A child the same change drops has no rows left to lose (its drop is MG101).
        let child_stays = o.parent.as_deref().is_some_and(|child| {
            after
                .objects()
                .iter()
                .any(|t| t.kind() == Kind::Table && t.namespace == o.namespace && t.name == child)
        });
        if rebuilt.contains(&parent) && child_stays && !migrator.foreign_keys_off_for_rebuilds {
            let child = format!("{}.{}", o.namespace, o.parent.as_deref().unwrap_or("?"));
            findings.push(Finding::new(
                "MG104",
                Severity::Error,
                parent.clone(),
                format!(
                    "rebuilt (dropped, then a copy renamed into its place); with foreign keys enforced during the \
                     migration, as D1 always does, dropping it {what} every row of {child} (ON DELETE {})",
                    fk.on_delete
                ),
            ));
        }
    }
    // The definitions the head migrations added or changed, as the engine stores them: what a migration that is not
    // a SQL file wrote, whatever language built it.
    if let (true, Some(target)) = (unread, &cfg.target_version) {
        for (key, sql) in db.schema_sql()? {
            if schema_before.get(&key) == Some(&sql) {
                continue;
            }
            let (kind, object) = key.split_once(' ').unwrap_or(("object", key.as_str()));
            for (_, feature, since) in sandbox.newer_syntax(&sql, target)?.unwrap_or_default() {
                findings.push(Finding::new(
                    "MG701",
                    Severity::Error,
                    object.to_string(),
                    format!(
                        "{feature} in the {kind} this change leaves: needs version {since}; production runs {target} \
                         (target_version), so it fails at deploy"
                    ),
                ));
            }
        }
    }
    findings.extend(target_gap);
    if let Some(why) = newer_writer {
        findings.push(Finding::new(
            "MG805",
            Severity::Warning,
            "sandbox",
            format!("{why}: a feature newer than migate's SQLite may be misread or unreadable; update migate"),
        ));
    }
    let migrated = out.status.success();
    if !migrated {
        findings.push(Finding::new(
            "MG803",
            Severity::Error,
            "head migrations",
            format!(
                "the migrations fail on a database at {base}; any schema change they made before failing is a finding \
                 of its own.{}\n{}",
                held_rows(&rows_before),
                tail(&out)
            ),
        ));
    }
    let values_after = project_keys(db.value_counts()?);
    let filled = values_after
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(k, _)| k.clone())
        .collect();
    let changes = diff(&before, &after);
    findings.extend(classify_with(&changes, &filled));
    // A dropped column the base version's code still uses, by its ORM's rule (MG212); no marker accepts it.
    let dropped: Vec<&migate_core::schema::Object> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Dropped(o) if matches!(o.detail, Detail::Column(_)) => Some(*o),
            _ => None,
        })
        .filter(|o| {
            after.objects().iter().any(|t| {
                t.kind() == Kind::Table
                    && t.namespace == o.namespace
                    && Some(t.name.as_str()) == o.parent.as_deref()
            })
        })
        .collect();
    if !dropped.is_empty() {
        let code = project::source_files(&base_dir)?;
        for o in dropped {
            let table = o.parent.as_deref().unwrap_or_default();
            let message = match migrator.column_use(&code, table, &o.name) {
                migate_migrators::ColumnUse::UsedAt(at) => format!(
                    "dropped, but the version at {base} still uses it: {}{}",
                    at.iter()
                        .take(3)
                        .map(|(p, l)| format!("{p}:{l}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if at.len() > 3 {
                        format!(" and {} more", at.len() - 3)
                    } else {
                        String::new()
                    }
                ),
                migate_migrators::ColumnUse::UsedByDefault => format!(
                    "dropped, but the version at {base} loads every column of {table} and does not ignore this one \
                     (ignored_columns)"
                ),
                migate_migrators::ColumnUse::OnlyGenerated(file) => {
                    let key = format!("{}.{table}.{}", o.namespace, o.name);
                    if let (Some(note), Some(f)) = (
                        migrator.generated_note(&file),
                        findings
                            .iter_mut()
                            .find(|f| f.rule == "MG201" && f.object == key),
                    ) {
                        f.message = format!("{}; {note}", f.message);
                    }
                    continue;
                }
                _ => continue,
            };
            findings.push(Finding::new(
                "MG212",
                Severity::Error,
                format!("{}.{table}.{}", o.namespace, o.name),
                message,
            ));
        }
    }
    judge_triggers(&mut findings, &changes, db.as_ref());
    let columns_after = after
        .objects()
        .iter()
        .filter(|o| o.kind() == Kind::Column)
        .map(|o| {
            format!(
                "{}.{}.{}",
                o.namespace,
                o.parent.as_deref().unwrap_or_default(),
                o.name
            )
        })
        .collect();
    findings.extend(migate_core::privilege::lost(
        &privileges_before,
        &db.privileges()?,
        &columns_after,
    ));
    for b in db.sequences_behind()? {
        if !behind_before.iter().any(|was| was.sequence == b.sequence) {
            findings.push(Finding::new(
                "MG604",
                Severity::Error,
                b.sequence,
                format!(
                    "next value {}, but {} already holds up to {}: the running app's inserts collide with existing \
                     keys",
                    b.next, b.column, b.max
                ),
            ));
        }
    }
    for now in db.replication()? {
        let was = replication_before.iter().find(|b| b.table == now.table);
        if now.refused && !was.is_some_and(|b| b.refused) {
            findings.push(Finding::new(
                "MG213",
                Severity::Error,
                &now.table,
                "published with its updates or deletes, but with no replica identity (no primary key, the index \
                 named dropped, or NOTHING): UPDATE and DELETE on it fail",
            ));
        }
        let Some(was) = was else { continue };
        for p in was
            .publications
            .iter()
            .filter(|p| !now.publications.contains(p))
        {
            findings.push(Finding::new(
                "MG214",
                Severity::Warning,
                &now.table,
                format!("left publication {p}: its subscribers stop receiving its changes"),
            ));
        }
        if was.full && !now.full {
            findings.push(Finding::new(
                "MG214",
                Severity::Warning,
                &now.table,
                "replica identity no longer FULL: subscribers get only the key of an updated or deleted row's old \
                 version",
            ));
        }
    }
    let unmodelled_after = db.unmodelled()?;
    for key in unmodelled_before
        .keys()
        .chain(unmodelled_after.keys())
        .collect::<BTreeSet<_>>()
    {
        let what = match (unmodelled_before.get(key), unmodelled_after.get(key)) {
            (Some(was), Some(now)) if was == now => continue,
            (None, _) => "added",
            (_, None) => "removed",
            _ => "changed",
        };
        // The tests connect as the sandbox's superuser, which row-level security never restricts.
        let judged = if ["policy ", "row-level security "]
            .iter()
            .any(|p| key.starts_with(p))
        {
            "and the tests connect as a superuser, which no policy restricts: unless they switch to another role, \
             not judged by the base version's tests either"
        } else {
            "so only the base version's tests judged it"
        };
        findings.push(Finding::new(
            "MG801",
            Severity::Warning,
            key.clone(),
            format!("{what}; migate's schema model does not cover it, {judged}"),
        ));
    }
    let mut lost_rows = BTreeSet::new();
    let mut rows_after = project_keys(db.row_counts()?);
    // A table a view now stands in for (renamed behind it, MG101): its rows are what the running app reads through it.
    for v in after.objects().iter().filter(|o| o.kind() == Kind::View) {
        let name = format!("{}.{}", v.namespace, v.name);
        if rows_before.contains_key(&name) && !rows_after.contains_key(&name) {
            let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
            let sql = format!("select 1 from {}.{}", quoted(&v.namespace), quoted(&v.name));
            rows_after.insert(name, db.count_rows(&sql)? as u64);
        }
    }
    for (table, now) in rows_after {
        if let Some(&was) = rows_before.get(&table)
            && now < was
        {
            findings.push(Finding::new(
                "MG105",
                Severity::Error,
                table.clone(),
                format!("{was} rows before the migrations, {now} after"),
            ));
            lost_rows.insert(table);
        }
    }
    // Values a migration blanked without losing a row; a table that lost rows is already reported.
    for (column, &now) in &values_after {
        let table = column.rsplit_once('.').map_or(column.as_str(), |(t, _)| t);
        if let Some(&was) = values_before.get(column)
            && now < was
            && !lost_rows.contains(table)
        {
            findings.push(Finding::new(
                "MG106",
                Severity::Error,
                column.clone(),
                format!("{was} values before the migrations, {now} after"),
            ));
        }
    }

    // "It can rewrite the table": not when the table and its indexes kept their files. Except timestamp to timestamptz,
    // which is in place only in a UTC session: the sandbox's zone is the machine's unless `settings` gives production's
    // or the migration sets its own. Only the rewrite: a new collation still changes how values sort and compare, and
    // an existing column made an identity or losing its expression still changes what the running app's writes do.
    let storage_after = db.table_storage()?;
    // A table, or an index on it, there before and after whose files were replaced. A new index is not a rewrite.
    fn files(s: &str) -> BTreeMap<&str, &str> {
        s.split(',').filter_map(|e| e.split_once('=')).collect()
    }
    let rewritten: BTreeSet<&String> = storage_before
        .iter()
        .filter(|(table, was)| {
            storage_after.get(*table).is_some_and(|now| {
                let now = files(now);
                files(was)
                    .iter()
                    .any(|(rel, file)| now.get(rel).is_some_and(|f| f != file))
            })
        })
        .map(|(table, _)| table)
        .collect();
    let column = |snap: &Snapshot, label: &str| {
        snap.objects()
            .iter()
            .find(|o| {
                o.kind() == Kind::Column
                    && label
                        == format!(
                            "{}.{}.{}",
                            o.namespace,
                            o.parent.as_deref().unwrap_or_default(),
                            o.name
                        )
            })
            .and_then(|o| match &o.detail {
                Detail::Column(c) => Some(c.data_type.raw.clone()),
                _ => None,
            })
    };
    for f in findings
        .iter_mut()
        .filter(|f| matches!(f.rule, "MG206" | "MG208") && f.severity == Severity::Warning)
        .filter(|f| !(f.rule == "MG206" && f.message.starts_with("collation")))
        .filter(|f| !(f.rule == "MG208" && column(&before, &f.object).is_some()))
    {
        let table = f.object.rsplit_once('.').map_or("", |(t, _)| t);
        let zoned = column(&before, &f.object)
            .is_some_and(|t| t.starts_with("timestamp") && !t.contains("with time zone"))
            && column(&after, &f.object).is_some_and(|t| t.contains("with time zone"));
        let declared = cfg
            .settings
            .keys()
            .any(|k| k.eq_ignore_ascii_case("timezone"))
            || added
                .iter()
                .any(|(p, sql)| p.ends_with(".sql") && migate_core::emptied::sets_time_zone(sql));
        if (!zoned || declared)
            && storage_before.contains_key(table)
            && storage_after.contains_key(table)
            && !rewritten.iter().any(|t| *t == table)
        {
            f.severity = Severity::Note;
            f.message.push_str("; the table and its indexes kept their storage in the sandbox: changed in place, no rewrite");
        }
    }
    for table in rewritten {
        let explained = findings.iter().any(|f| {
            matches!(f.rule, "MG206" | "MG208" | "MG107")
                && (f.object == *table || f.object.starts_with(&format!("{table}.")))
        });
        if !explained {
            findings.push(Finding::new(
                "MG412",
                Severity::Warning,
                table,
                "rewritten in the sandbox: its files or an index's were replaced (VACUUM FULL, CLUSTER, a volatile \
                 default, SET TABLESPACE), and production's copy blocks the app's writes for as long as its rows take \
                 to copy",
            ));
        }
    }
    match (&cfg.test, migrated) {
        (Some(test), true) => {
            let recorded = db.count_rows(history)?;
            eprintln!("migate: running the base version's tests against it");
            let out = kept.save("head-test", sh(&vars(test), &base_dir, &env)?)?;
            if !out.status.success() {
                findings.push(Finding::new(
                    "MG810",
                    Severity::Error,
                    "base tests",
                    format!(
                        "the version at {base}, still serving traffic during the deploy, fails its tests on the migrated \
                         database:\n{}",
                        tail(&out)
                    ),
                ));
            } else {
                // Calibration, after a pass: the database must still be the migrated one, and the tests must notice
                // when its tables are gone.
                let still = db.count_rows(history).unwrap_or(0);
                if still < recorded {
                    return Err(invalid(format!(
                        "the migration history went from {recorded} rows to {still} during the tests: they rebuilt the \
                     database instead of using the migrated one"
                    )));
                }
                // Rollback compatibility: rows the new version writes, read by the old one (CircleCI 2021).
                if let Some(readback) = &cfg.readback {
                    let rows = db.row_counts()?;
                    eprintln!(
                        "migate: writing rows with the head version's tests, then reading them with the base version"
                    );
                    kept.save("head-version-test", sh(&vars(test), &head_dir, &env)?)?;
                    let wrote = db.row_counts()? != rows;
                    let out = kept.save("readback", sh(&vars(readback), &base_dir, &env)?)?;
                    if !out.status.success() {
                        findings.push(Finding::new(
                            "MG812",
                            Severity::Error,
                            "readback",
                            format!(
                                "the version at {base} cannot read rows the new version wrote; a rollback, or both \
                                 versions serving at once, meets them:\n{}",
                                tail(&out)
                            ),
                        ));
                    } else if !wrote {
                        findings.push(Finding::new(
                            "MG812",
                            Severity::Note,
                            "readback",
                            "not checked: the head version's tests left no rows to read back (a suite that deletes \
                             its own rows writes none)"
                                .to_string(),
                        ));
                    }
                }
                db.drop_all_but(history)?;
                eprintln!("migate: checking the tests notice a database with its tables dropped");
                if kept
                    .save("canary-test", sh(&vars(test), &base_dir, &env)?)?
                    .status
                    .success()
                {
                    return Err(invalid(
                    "the base version's tests still pass with every table but the migration history dropped, so they \
                     never used the migrated database (a stub command, or a framework that makes its own test \
                     database)"
                        .into(),
                ));
                }
            }
        }
        (None, _) => findings.push(Finding::new(
            "MG810",
            Severity::Note,
            "base tests",
            "not run: no `test` under [sandbox], so only the schema diff judged this change",
        )),
        (Some(_), false) => {}
    }
    let findings = finish(findings, &added, &marked_files, markers, bad_markers);
    let engine = format!(
        "{} {}",
        before.engine(),
        before.engine_version().unwrap_or("(version unknown)")
    );
    Ok((findings, engine))
}

/// The findings placed at the migration that names their object, with every marker applied: a project's own marker
/// (`contract_marker`) to its file's findings, then the `migate: contract` markers; malformed markers last.
fn finish(
    findings: Vec<Finding>,
    added: &[(String, String)],
    marked_files: &[(String, String, String)],
    mut markers: Vec<contract::Marker>,
    bad_markers: Vec<Finding>,
) -> Vec<Finding> {
    let findings: Vec<Finding> = findings.into_iter().map(|f| place(f, added)).collect();
    // A project's own marker accepts its file's findings one by one, as `migate: contract` markers would; only those
    // at a known line (a guessed place could be another file's finding), never the rules no marker can accept.
    for (path, at, reason) in marked_files {
        for f in &findings {
            if matches!(&f.at, Some((p, line)) if p == path && *line > 0)
                && !contract::FINAL.contains(&f.rule)
            {
                markers.push(contract::Marker {
                    at: at.clone(),
                    rule: f.rule.to_string(),
                    object: f.object.clone(),
                    reason: reason.clone(),
                });
            }
        }
    }
    let mut findings = contract::apply(findings, &markers);
    findings.extend(bad_markers);
    findings
}

/// Make `rel` in each checkout a link to one folder, so base and head migrate the same database.
fn share(rel: &str, target: &Path, checkouts: &[&PathBuf]) -> Result<(), String> {
    let path = Path::new(rel);
    if rel.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "[sandbox] shared must be a folder inside the project, not `{rel}`"
        ));
    }
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    for checkout in checkouts {
        let link = checkout.join(path);
        if link.symlink_metadata().is_ok() {
            return Err(format!(
                "[sandbox] shared `{rel}` is in the repository; it must be a folder git does not track"
            ));
        }
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::os::unix::fs::symlink(target, &link)
            .map_err(|e| format!("{}: {e}", link.display()))?;
    }
    Ok(())
}

/// Point a finding at the added migration that names its object (the latest one, at the first line naming it), else at
/// the latest added migration. Findings stay unplaced when the change adds no migration.
fn place(f: Finding, added: &[(String, String)]) -> Finding {
    if f.at.is_some() {
        return f;
    }
    let Some((last, _)) = added.last() else {
        return f;
    };
    let name = f
        .object
        .rsplit('.')
        .next()
        .unwrap_or(&f.object)
        .to_ascii_lowercase();
    let word = |line: &str| {
        let line = line.to_ascii_lowercase();
        line.match_indices(&name).any(|(i, _)| {
            let ok = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            ok(line[..i].chars().next_back()) && ok(line[i + name.len()..].chars().next())
        })
    };
    // The first migration of the change that names the object: the one that adds or alters it, before any later one
    // that only uses it.
    for (path, text) in added {
        if let Some(n) = text.lines().position(word) {
            return f.at(path.clone(), u32::try_from(n + 1).unwrap_or(1));
        }
    }
    // No migration of the change names it: the file is a guess, the line unknown (0, written without a line).
    f.at(last.clone(), 0)
}

// shortcut: commands run through `sh` with no time limit; Windows and a timeout when someone needs them.
/// Each command runs in its own process group, so an interrupt can stop it and everything it started.
fn sh(command: &str, dir: &Path, env: &BTreeMap<String, String>) -> Result<Output, String> {
    let child = {
        let mut l = live();
        let child = Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(dir)
            .env_clear()
            .envs(env)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run `{command}`: {e}"))?;
        l.groups.push(child.id());
        child
    };
    let id = child.id();
    let out = child
        .wait_with_output()
        .map_err(|e| format!("cannot run `{command}`: {e}"));
    live().groups.retain(|g| *g != id);
    out
}

/// Evidence for a new or changed trigger's rule, never a reason to soften it: when rows the database already holds would
/// be refused if written again, the error says how many and why. Stored rows cannot show the opposite, that the old
/// app's writes pass: a migration that fills a new column and then requires it satisfies every stored row and refuses
/// every insert from the old app (seen on a real app, and in a blind test). A probe that cannot judge adds nothing.
fn judge_triggers(findings: &mut [Finding], changes: &[Change], db: &dyn Database) {
    for change in changes {
        let o = match change {
            Change::Added(o) | Change::Changed { head: o, .. } => o,
            Change::Dropped(_) => continue,
        };
        let (Kind::Trigger, Some(table)) = (o.kind(), o.parent.as_deref()) else {
            continue;
        };
        let label = format!("{}.{table}.{}", o.namespace, o.name);
        let Some(f) = findings
            .iter_mut()
            .find(|f| matches!(f.rule, "MG503" | "MG504") && f.object == label)
        else {
            continue;
        };
        if let Ok(TriggerProbe::Refused {
            refused,
            checked,
            held,
            message,
        }) = db.probe_trigger(table, &o.name)
        {
            let of = if checked == held {
                format!("the {held} rows")
            } else {
                format!("the first {checked} of the {held} rows")
            };
            f.message.push_str(&format!(
                "; {refused} of {of} the database holds would already be refused if written again: \"{message}\""
            ));
        }
        // The error stays; accepting an intended trigger is one reviewed line, printed ready to copy.
        let rule_name = if f.rule == "MG503" {
            "add-trigger"
        } else {
            "drop-or-change-trigger"
        };
        f.message.push_str(&format!(
            "; to accept it, add to the migration `migate: contract {rule_name} {table}.{} -- <why the old app never \
             writes a row it refuses>`",
            o.name
        ));
    }
}

/// The rows the database held when the head migrations ran (the base migrations', the seed's and the base tests'):
/// a constraint or NOT NULL column those rows break fails the migration, though its SQL is sound.
fn held_rows(rows: &BTreeMap<String, u64>) -> String {
    let held: Vec<String> = rows
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(t, n)| format!("{t} ({n} rows)"))
        .collect();
    if held.is_empty() {
        return String::new();
    }
    format!(
        " The database held rows when they ran, which production will too: {}. A constraint, unique index or \
         NOT NULL column those rows break fails this way.",
        held.join(", ")
    )
}

/// Where each command's full output goes when `keep_output` is set: one file per step, numbered in the order they ran.
struct Kept {
    dir: Option<PathBuf>,
    next: std::cell::Cell<u32>,
}

impl Kept {
    fn new(dir: Option<PathBuf>) -> Result<Kept, String> {
        if let Some(d) = &dir {
            std::fs::create_dir_all(d).map_err(|e| format!("keep_output {}: {e}", d.display()))?;
        }
        Ok(Kept {
            dir,
            next: std::cell::Cell::new(1),
        })
    }

    fn save(&self, step: &str, out: Output) -> Result<Output, String> {
        if let Some(d) = &self.dir {
            let n = self.next.replace(self.next.get() + 1);
            let path = d.join(format!("{n:02}-{step}.log"));
            std::fs::write(
                &path,
                [out.stdout.as_slice(), out.stderr.as_slice()].concat(),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(out)
    }
}

/// The migrations of the change that a project's own marker (`// WORD: <reason>`, or `--` or `#`) marks as an
/// intended contract step: (path, `path:line` of the marker, reason). A marker without a reason marks nothing.
fn project_markers(added: &[(String, String)], word: &str) -> Vec<(String, String, String)> {
    added
        .iter()
        .filter_map(|(path, text)| {
            text.lines().enumerate().find_map(|(n, line)| {
                let rest = line.trim_start();
                let rest = ["//", "--", "#"]
                    .iter()
                    .find_map(|c| rest.strip_prefix(c))?
                    .trim_start();
                let reason = rest.strip_prefix(word)?.strip_prefix(':')?.trim();
                (!reason.is_empty()).then(|| {
                    (
                        path.clone(),
                        format!("{path}:{}", n + 1),
                        reason.to_string(),
                    )
                })
            })
        })
        .collect()
}

/// Whether `table` is one a host keeps in every database for itself (tools.toml), not the project's.
fn host_table(table: &str) -> bool {
    tools().internal_tables.iter().any(|t| t == table)
}

/// A snapshot without the host's own tables, and without their columns, indexes and triggers.
fn without_host_tables(s: Snapshot) -> Snapshot {
    s.retain(|o| {
        let the_hosts_table = o.kind() == Kind::Table && host_table(&o.name);
        let inside_it = o.parent.as_deref().is_some_and(host_table);
        !(the_hosts_table || inside_it)
    })
}

/// Row or value counts (`namespace.table` or `namespace.table.column`) without the host's own tables.
fn project_keys(counts: BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    counts
        .into_iter()
        .filter(|(k, _)| !k.split('.').nth(1).is_some_and(host_table))
        .collect()
}

/// What a failed command said, for the report: exit status, then [`excerpt`] of its output.
fn tail(out: &Output) -> String {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let code = out
        .status
        .code()
        .map_or("a signal".into(), |c| c.to_string());
    format!(
        "(exit {code})\n{}{}",
        excerpt(&text),
        missing_extension(&text)
    )
}

/// PostgreSQL's error for an extension its server lacks: the cure is on this machine, not in the migration. Tools
/// that print the error as JSON escape its quotes.
fn missing_extension(text: &str) -> String {
    let text = text.replace("\\\"", "\"");
    let Some((_, name)) = text
        .split_once("\" is not available")
        .and_then(|(before, _)| before.rsplit_once("extension \""))
    else {
        return String::new();
    };
    format!(
        "\nThe sandbox's PostgreSQL has no {name} extension: install {name} for that PostgreSQL, or point \
         MIGATE_PG_BIN at one that has it, so the migrations can run here"
    )
}

/// The lines a reader needs from a failing command: those reporting a failure (up to 10), then the last 5 for the
/// summary; the last 15 when nothing reads as a failure. Colour codes are removed. A test runner prints its summary
/// after the error, so the last lines alone hid the cause.
fn excerpt(text: &str) -> String {
    let plain = strip_ansi(text);
    let lines: Vec<&str> = plain.lines().filter(|l| !l.trim().is_empty()).collect();
    let failing = |l: &&str| {
        // A passing test named after a failure case ("✓ a failure at item 9 ...") is not a failure.
        // A passing or skipped test named after a failure case, or a package manager's line saying the command it
        // wrapped failed, is not the failure (both listed in tools.toml).
        let tools = tools();
        if tools
            .test_marks
            .iter()
            .any(|m| l.trim_start().starts_with(m.as_str()))
            || tools.wrapper_lines.iter().any(|w| l.contains(w.as_str()))
        {
            return false;
        }
        let l = l.to_ascii_lowercase();
        [
            "error",
            "fail",
            "exception",
            "traceback",
            "assert",
            "does not exist",
            "no such",
        ]
        .iter()
        .any(|w| l.contains(w))
    };
    let tail_from = lines.len().saturating_sub(5);
    let mut keep: Vec<&str> = lines[..tail_from]
        .iter()
        .copied()
        .filter(failing)
        .take(10)
        .collect();
    if keep.is_empty() {
        return lines[lines.len().saturating_sub(15)..].join("\n");
    }
    keep.push("...");
    keep.extend(&lines[tail_from..]);
    keep.join("\n")
}

/// Text without terminal escape sequences (`ESC [ ... letter`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn the_excerpt_keeps_the_failure_and_the_summary_without_colour() {
        let mut out = String::from(
            "\u{1b}[32m RUN \u{1b}[39m v3\n\u{1b}[31mFAIL\u{1b}[39m tests/users.test.ts > creates a user\n",
        );
        out.push_str("\u{1b}[31mError: table users has no column named legacy\u{1b}[39m\n");
        for i in 0..20 {
            out.push_str(&format!("    at frame {i}\n"));
        }
        out.push_str(" Test Files  1 failed | 4 passed (5)\n");
        let got = excerpt(&out);
        assert_eq!(
            got,
            "FAIL tests/users.test.ts > creates a user\nError: table users has no column named legacy\n...\n    at frame 16\n    at frame 17\n    at frame 18\n    at frame 19\n Test Files  1 failed | 4 passed (5)"
        );
    }

    #[test]
    fn passing_tests_whose_names_say_fail_do_not_crowd_out_the_failures() {
        // From a real vitest run: six failures, with passing tests named after failure cases in between.
        let mut out = String::new();
        for i in 0..6 {
            out.push_str(&format!(
                "   \u{2713} a failure at item {i} leaves nothing behind\n"
            ));
            out.push_str(&format!(" FAIL  tests/quotes.spec.ts > case {i}\n"));
        }
        out.push_str(&"summary\n".repeat(5));
        let got = excerpt(&out);
        assert!(
            (0..6).all(|i| got.contains(&format!("> case {i}"))),
            "{got}"
        );
        assert!(!got.contains('\u{2713}'), "{got}");
    }

    #[test]
    fn a_missing_column_line_counts_as_a_failure() {
        // Prisma's wording carries none of the usual failure words.
        let mut out =
            String::from("The column `users.legacy` does not exist in the current database.\n");
        out.push_str(&"noise\n".repeat(20));
        assert!(
            excerpt(&out).contains("does not exist"),
            "{}",
            excerpt(&out)
        );
    }

    #[test]
    fn skipped_tests_and_package_manager_lines_do_not_crowd_out_the_failure() {
        // The shape of a real vitest run under pnpm: skipped tests named after errors, the failure, pnpm's wrapper.
        let mut out = String::new();
        for i in 0..12 {
            out.push_str(&format!(
                "     \u{2193} rejects case {i} with a contract error\n"
            ));
        }
        out.push_str(" FAIL  tests/int/catalog.int.spec.ts > brands > creates a brand\n");
        out.push_str("Error: slug required\n");
        out.push_str(&"filler\n".repeat(6));
        out.push_str("[ELIFECYCLE] Command failed with exit code 1.\nError: ERR_PNPM_RECURSIVE_RUN_FIRST_FAIL\n");
        out.push_str(&"tail\n".repeat(5));
        let got = excerpt(&out);
        assert!(
            got.contains("FAIL  tests/int/catalog.int.spec.ts") && got.contains("slug required"),
            "{got}"
        );
        assert!(
            !got.contains('\u{2193}') && !got.contains("ERR_PNPM"),
            "{got}"
        );
    }

    #[test]
    fn a_run_folder_already_there_is_never_reused() {
        let parent = std::env::temp_dir().join(format!("migate-fresh-test-{}", std::process::id()));
        std::fs::create_dir_all(parent.join("run-7-0")).unwrap();
        std::fs::write(parent.join("run-7-0/planted"), "").unwrap();
        let got = super::fresh_folder(&parent, 7, &std::sync::atomic::AtomicUsize::new(0)).unwrap();
        let planted_kept = parent.join("run-7-0/planted").exists();
        let _ = std::fs::remove_dir_all(&parent);
        assert_eq!(got, parent.join("run-7-1"));
        assert!(planted_kept);
    }

    #[test]
    fn output_with_no_failure_line_keeps_its_last_fifteen_lines() {
        let out: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let got = excerpt(&out);
        assert!(
            got.starts_with("line 15\n") && got.ends_with("line 29"),
            "{got}"
        );
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = crate::git::git(root, args)?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What an interrupted run must undo: running commands' process groups, worktrees (with their repository), folders.
/// The lock is held while each is made or undone, and by the signal handler until it exits, so the two never race.
#[derive(Debug)]
struct Live {
    groups: Vec<u32>,
    /// Database servers, stopped their own way ([`stop_server`]).
    servers: Vec<u32>,
    worktrees: Vec<(PathBuf, PathBuf)>,
    dirs: Vec<PathBuf>,
}

static LIVE: Mutex<Live> = Mutex::new(Live {
    groups: Vec::new(),
    servers: Vec::new(),
    worktrees: Vec::new(),
    dirs: Vec::new(),
});

fn live() -> MutexGuard<'static, Live> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// On SIGINT, SIGTERM or SIGHUP (Ctrl-C, a cancelled CI job, a closed terminal): stop the running command, remove the
/// worktrees and folders, exit 3. Without it the process dies at once and nothing is removed (test drive 1).
fn on_signals() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Ok(mut signals) = Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
            return;
        };
        std::thread::spawn(move || {
            if signals.forever().next().is_some() {
                abort("migate: interrupted; the sandbox run was removed. Nothing was checked");
            }
        });
    });
}

/// Stop the running command and the server, remove the worktrees and folders, say why, exit 3.
fn abort(why: &str) -> ! {
    let mut l = live();
    for g in &l.groups {
        stop_group(*g);
    }
    for s in &l.servers {
        stop_server(*s);
    }
    for (dir, root) in l.worktrees.drain(..) {
        remove_worktree(&root, &dir);
    }
    for d in l.dirs.drain(..) {
        let _ = std::fs::remove_dir_all(d);
    }
    eprintln!("{why}");
    std::process::exit(3);
}

/// SIGINT to a database server: PostgreSQL's fast shutdown, which ends the sessions and exits only once its children
/// have. A process-group signal would reach the server alone, since each child runs in a session of its own
/// (`setsid()` in PostgreSQL's miscinit.c). SIGQUIT, the immediate shutdown, if it is still running after 30 seconds,
/// and SIGKILL only after that: a killed server leaves its shared memory segment behind.
fn stop_server(pid: u32) {
    let send = |sig: &str| {
        let _ = Command::new("kill")
            .args([sig, &pid.to_string()])
            .stderr(Stdio::null())
            .status();
    };
    // An exited child stays a zombie until reaped, and a zombie still answers `kill -0`: read its state instead.
    let running = || {
        Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .is_ok_and(|o| {
                let state = String::from_utf8_lossy(&o.stdout);
                let state = state.trim();
                !state.is_empty() && !state.starts_with('Z')
            })
    };
    for (signal, tenths) in [("-INT", 300), ("-QUIT", 100)] {
        send(signal);
        for _ in 0..tenths {
            if !running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    send("-KILL");
}

/// SIGTERM to a process group, then SIGKILL if it is still there after two seconds. The `--` matters: procps-ng's kill
/// (Linux) reads `kill -TERM -123` as no process at all, exits 0 and signals nothing; BSD's accepts both forms.
fn stop_group(group: u32) {
    let signal = |sig: &str| {
        Command::new("kill")
            .args([sig, "--", &format!("-{group}")])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    signal("-TERM");
    for _ in 0..20 {
        if !signal("-0") {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    signal("-KILL");
}

fn remove_worktree(root: &Path, dir: &Path) {
    if git(
        root,
        &["worktree", "remove", "--force", &dir.to_string_lossy()],
    )
    .is_err()
    {
        let _ = std::fs::remove_dir_all(dir);
        let _ = git(root, &["worktree", "prune"]);
    }
}

/// Remove what runs killed outright left behind (SIGKILL, a crash, power loss): this user's run folders whose process
/// is gone, then the records of worktrees that no longer exist, in this repository and in each dead run's own. A dead
/// folder is renamed aside first (instant, and its worktrees count as gone), then emptied on a background thread, so
/// a large one does not hold up this run; one left half-done is taken by the next sweep.
fn sweep(root: &Path, own: &Path) {
    let Ok(uid) = std::fs::metadata(own).map(|m| m.uid()) else {
        return;
    };
    let me = std::process::id();
    let Some(runs) = own.parent() else {
        return;
    };
    let (mut trash, mut repos) = (Vec::new(), BTreeSet::from([root.to_path_buf()]));
    for entry in std::fs::read_dir(runs).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let mine = entry.metadata().is_ok_and(|m| m.uid() == uid);
        if name.starts_with("gone-") {
            if mine {
                trash.push(entry.path());
            }
            continue;
        }
        let Some(pid) = name
            .strip_prefix("run-")
            .and_then(|rest| rest.split('-').next())
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        let alive = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if mine && pid != me && !alive {
            engines::stop_left_behind(&entry.path().join("db"));
            if let Ok(repo) = std::fs::read(entry.path().join("repo")) {
                repos.insert(PathBuf::from(String::from_utf8_lossy(&repo).into_owned()));
            }
            let gone = runs.join(format!("gone-{name}"));
            trash.push(if std::fs::rename(entry.path(), &gone).is_ok() {
                gone
            } else {
                entry.path()
            });
        }
    }
    for repo in &repos {
        let _ = git(repo, &["worktree", "prune"]);
    }
    std::thread::spawn(move || {
        for dir in trash {
            let _ = std::fs::remove_dir_all(dir);
        }
    });
}

/// A detached worktree at `rev`, removed on drop.
#[derive(Debug)]
struct Checkout(PathBuf, PathBuf);

impl Checkout {
    fn add(root: &Path, rev: &str, dir: &Path) -> Result<Checkout, String> {
        let mut l = live();
        git(
            root,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                &dir.to_string_lossy(),
                rev,
            ],
        )
        .map_err(|e| format!("cannot check out `{rev}`: {e}"))?;
        l.worktrees.push((dir.to_path_buf(), root.to_path_buf()));
        Ok(Checkout(dir.to_path_buf(), root.to_path_buf()))
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let mut l = live();
        remove_worktree(&self.1, &self.0);
        l.worktrees.retain(|w| w.0 != self.0);
    }
}

/// The base and head checkouts, removed together: both trees (mostly installed dependencies, the largest share of a
/// run's cleanup) are deleted at the same time, as plain folders with no git involved, then each checkout's own drop
/// finds its tree gone and has git prune the record.
#[derive(Debug)]
struct Checkouts(Checkout, Checkout);

impl Drop for Checkouts {
    fn drop(&mut self) {
        let _held = live(); // as for every removal: an interrupt waits, never races it
        std::thread::scope(|s| {
            for tree in [&self.0.0, &self.1.0] {
                s.spawn(move || {
                    let _ = std::fs::remove_dir_all(tree);
                });
            }
        });
    }
}

/// migate's own folder in the system temp folder, holding every run's folder (`run-<pid>-<n>`), so the sweep reads
/// nothing else. Where the temp folder is shared between users, this one is shared the same way /tmp is: anyone may
/// add a run, only its owner may remove it (mode 1777). A symbolic link in its place is refused, not followed.
fn runs_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("migate");
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(format!(
                "{} is a symbolic link; migate keeps its runs only in a real folder",
                dir.display()
            ));
        }
        Ok(_) => {}
        Err(_) => {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            // Fails harmlessly when another user created it first.
            let _ = std::fs::set_permissions(
                &dir,
                std::os::unix::fs::PermissionsExt::from_mode(0o1777),
            );
        }
    }
    Ok(dir)
}

/// A new folder `run-<pid>-<n>` in `parent`, created fresh, never reused: a folder already under a name (left, or
/// planted) makes the run take the next number.
fn fresh_folder(parent: &Path, pid: u32, next: &AtomicUsize) -> Result<PathBuf, String> {
    for _ in 0..1000 {
        let dir = parent.join(format!("run-{pid}-{}", next.fetch_add(1, Ordering::SeqCst)));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
    }
    Err(format!("{}: no free run folder name", parent.display()))
}

/// The run's folder, removed on drop (after the checkouts inside it, which are dropped first).
#[derive(Debug)]
struct TempDir(PathBuf);

impl TempDir {
    fn create() -> Result<TempDir, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let parent = runs_dir()?;
        let mut l = live();
        let dir = fresh_folder(&parent, std::process::id(), &NEXT)?;
        l.dirs.push(dir.clone());
        // macOS Spotlight would index the checkouts' dependency folders it is about to remove.
        let _ = std::fs::write(dir.join(".metadata_never_index"), "");
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let mut l = live();
        let _ = std::fs::remove_dir_all(&self.0);
        l.dirs.retain(|d| *d != self.0);
    }
}
