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

use rustix::process::Signal;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use migate_core::contract;
use migate_core::diff::Change;
use migate_core::engine::{Database, Dialect, TriggerProbe};
use migate_core::measured::Measured;
use migate_core::schema::{Detail, Kind, Snapshot};
use migate_core::{Finding, Severity};
use migate_migrators::Migrator;

use crate::config::{Data, Rehearsal, Sandbox};
use crate::{engines, project};
use migate_migrators::tools;

/// Variables passed from migate's own environment without being asked for: the operating system's. A toolchain's
/// own (language managers) are listed in the bundled tools.toml.
const PASSED: [&str; 10] = [
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "TMPDIR", "TEMP", "TMP", "LANG",
];
const PASSED_PREFIXES: [&str; 2] = ["LC_", "XDG_"];

/// The findings, which engine and version the throwaway database ran (`postgres 18.6`), and why the base version's
/// tests proved nothing, when a calibration after the migrations failed.
pub fn run(
    cfg: &Sandbox,
    migrator: &Migrator,
    root: &Path,
    base: &str,
) -> Result<(Vec<Finding>, String, Option<String>), String> {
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
    let features = engines::features(cfg.engine);
    // Where the migrator records what ran, in this engine's dialect.
    let history = match features.dialect {
        Dialect::Postgres => migrator
            .history
            .postgres
            .as_deref()
            .unwrap_or(&migrator.history.query),
        Dialect::Mysql => migrator
            .history
            .mysql
            .as_deref()
            .unwrap_or(&migrator.history.query),
        Dialect::Sqlite => &migrator.history.query,
    };
    // The migrator's location goes with its own command; a project that replaces the command says where it writes.
    let tool_location = migrator
        .migrate
        .database
        .as_deref()
        .filter(|_| cfg.migrate.is_none());
    let in_dir = |s: &str| s.replace("{dir}", &dir.to_string_lossy());
    // The database migate checks is one it may empty (the emptied-database step): it must be this run's, so a path
    // outside the run's folder, or one that climbs out of it, is refused before anything runs.
    let database = cfg.database.as_deref().or(tool_location).map(in_dir);
    if let Some(path) = &database {
        let path = Path::new(path);
        let climbs = path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        if climbs || !path.starts_with(&dir) {
            return Err(format!(
                "[sandbox] database must name a file inside the run's folder ({{dir}}/...), since migate empties the \
                 database it checks; `{}` is outside it, and could be a real database",
                path.display()
            ));
        }
    }
    // A server is started and recorded under the lock, as `sh` does: an interrupt either stops it or comes first.
    // One started again (its port was taken) replaces the one that exited, whose pid may be reused.
    let mut started = None;
    let sandbox = engines::start(cfg, &dir, database, &mut |command| {
        let mut l = live();
        let child = command.spawn()?;
        l.servers.retain(|s| Some(*s) != started);
        started = Some(child.id());
        l.servers.push(child.id());
        Ok(child)
    })?;
    // Production's zone, UTC when unstated, not the machine's: a laptop and CI must agree.
    sandbox.set_time_zone(cfg.zone())?;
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

    let tool_command = match (features.dialect, &migrator.migrate.mysql) {
        (Dialect::Mysql, Some(command)) => command,
        _ => &migrator.migrate.command,
    };
    let command = cfg.migrate.as_deref().unwrap_or(tool_command);
    if command.contains("{database}") && cfg.database_name.is_none() {
        return Err(format!(
            "the {} migrate command needs the database's name: set `database_name` under [sandbox] in migate.toml \
             (the name or binding in the project's own configuration)",
            migrator.id
        ));
    }
    let migrate = vars(command);
    let (env, migrate_env) = command_env(cfg, migrator, &vars, &tmp.0)?;
    let kept = Kept::new(cfg.keep_output.as_deref().map(|p| root.join(p)))?;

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
    let head = project::read(&head_dir, migrator)?;
    let head_migrations = head.migrations;
    let added: Vec<(String, String)> = head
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
    // Squawk, where installed, on the migrations this change adds, for an engine whose SQL it reads (MG820).
    if features.squawk {
        too_new.extend(crate::linters::squawk(
            &head_dir,
            &added,
            cfg.target_version.as_deref(),
        ));
    }
    // Rows a SQL migration deletes outright, read from its text: MG105 counts rows, and a table the seed left empty
    // loses none.
    too_new.extend(migate_core::emptied::deleted_all(&added, |t| {
        host_table(t.rsplit('.').next().unwrap_or(t))
    }));
    // A COMMIT that ends the transaction the migration tool runs the file in (MG807), or on PostgreSQL a BEGIN no
    // statement ends where the tool runs none (MG808). Not on MySQL, which commits each DDL statement on its own.
    let postgres = features.dialect == Dialect::Postgres;
    too_new.extend(
        added
            .iter()
            .filter(|(p, _)| p.ends_with(".sql") && features.transactional_ddl)
            .filter_map(|(p, text)| match migrator.wrapped(postgres, text) {
                Some(wrapped) => {
                    migate_core::transaction::committed_early(p, text, wrapped, &migrator.name)
                }
                // D1 refuses BEGIN outright, so on SQLite the file fails rather than rolls back.
                None if postgres => {
                    migate_core::transaction::not_committed(p, text, &migrator.name)
                }
                None => None,
            }),
    );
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
        let mut unrun = None;
        if out.status.success() {
            unrun = match sandbox.open(history) {
                Ok(db) => {
                    let (skipped, unknown) = left_out(db.as_ref(), history, &[], &head_migrations);
                    findings.extend(unknown);
                    skipped
                }
                Err(e) => Some(not_migrated(e)),
            };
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
        return Ok((findings, "not started: no migrations at base".into(), unrun));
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
            crate::check::redact(&tail(&out))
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
    let db = sandbox.open(history).map_err(not_migrated)?;
    let base_migrations = project::read(&base_dir, migrator)?.migrations;
    let at_start = db
        .first_column(history)
        .map_err(|e| not_migrated(format!("its migration history cannot be read ({e})")))?;
    if at_start.is_empty() && !base_migrations.is_empty() {
        return Err(not_migrated(format!(
            "its migration history is empty after {} base migrations",
            base_migrations.len()
        )));
    }
    // An app the project has not installed is the same at base as at head: only this change's migrations speak of it.
    if let (Some(unrun), _) = left_out(db.as_ref(), history, &[], &base_migrations) {
        return Err(unrun);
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
    // Calibration, before the check: the tests must pass on their own version's database. The rows they write stay
    // for the migrations, which the lost-data checks then count; the seeded copy set aside here is put back and
    // migrated again before the head tests, so a test inserting a fixed id meets no row of its own earlier run.
    let mut seeded_aside = false;
    // The statements the base tests run, prepared before the migrations as a running app keeps them (MG814).
    let recording = cfg.test.is_some() && db.record_statements()?;
    if let Some(test) = &cfg.test {
        let aside = set_aside(&*db);
        eprintln!("migate: running the base version's tests on its own database first");
        let mut out = kept.save("base-test", sh(&vars(test), &base_dir, &env)?)?;
        if !out.status.success() {
            if aside {
                db.put_back()?;
                db.set_aside()?;
            }
            // One retry: a one-off flake (a busy database while a runtime starts) should not cost the verdict.
            eprintln!(
                "migate: the base version's tests failed on their own database; running them once again:\n{}",
                crate::check::redact(&tail(&out))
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
        seeded_aside = aside;
    }
    let held = if recording {
        db.hold_statements()?
    } else {
        None
    };
    let before = measure(db.as_ref(), before, true)?;
    let rows_before = &before.rows;
    let history_table = history_table(history);
    let no_rows = rows_before
        .iter()
        .all(|(table, n)| *n == 0 || table.rsplit('.').next() == history_table.as_deref());
    let schema_before = if unread {
        db.schema_sql()?
    } else {
        BTreeMap::new()
    };

    // Without tests nothing else keeps a copy: keep one for the time-zone replay (MG108), before the WAL is read.
    let zone_aside = cfg.test.is_none() && !no_rows && set_aside(&*db);
    let (wal_before, table_bytes) = (db.wal_position()?, db.table_bytes()?);
    db.watch_locks()?;
    eprintln!("migate: migrating it to HEAD");
    let out = kept.save("head-migrate", sh(&migrate, &head_dir, &migrate_env)?)?;
    let locks = db.locks_taken()?;
    let wal_written = wal_before
        .zip(db.wal_position()?)
        .map(|(was, now)| now.saturating_sub(was));
    let mut after = measure(db.as_ref(), without_host_tables(db.snapshot()?), true)?;
    // A table a view now stands in for (renamed behind it, MG101): its rows are what the running app reads through it.
    for v in after
        .snapshot
        .objects()
        .iter()
        .filter(|o| o.kind() == Kind::View)
    {
        let name = format!("{}.{}", v.namespace, v.name);
        if rows_before.contains_key(&name) && !after.rows.contains_key(&name) {
            let sql = format!(
                "select 1 from {}.{}",
                db.quote(&v.namespace),
                db.quote(&v.name)
            );
            after.rows.insert(name, db.count_rows(&sql)? as u64);
        }
    }
    // Read now: migate's own calibration writes to the file later, which would record migate's version instead.
    let newer_writer = db.newer_writer();
    let target_gap = match &cfg.target_version {
        Some(target) => db.target_gap(target)?,
        None => None,
    };
    // A warning: the engine checked nothing version-specific on production's version, so the run cannot pass.
    let unrun_target = target_gap
        .as_ref()
        .filter(|f| f.severity == Severity::Warning)
        .map(|_| {
            "MG806: the migrations ran on another version than production's (target_version), and this engine has \
             no list of newer syntax to check instead"
                .to_string()
        });
    let mut findings = too_new;
    match held {
        Some(held) => {
            for (statement, error) in held.replan()? {
                let shape = error.contains("cached plan must not change result type");
                findings.push(Finding::new(
                    "MG814",
                    if shape { Severity::Warning } else { Severity::Error },
                    "prepared statement",
                    format!(
                        "the version at {base} ran it, and an app that keeps it prepared across the deploy fails it \
                         after the migrations: {error}{}\n  {}",
                        if shape {
                            " (a driver that prepares again recovers; one that does not, as in GitLab #5171, fails \
                             every such query until it restarts)"
                        } else {
                            ""
                        },
                        statement.chars().take(300).collect::<String>()
                    ),
                ));
            }
        }
        None if cfg.test.is_some() && features.replans_prepared && !recording => {
            findings.push(Finding::new(
                "MG801",
                Severity::Note,
                "prepared statements",
                "not checked: this PostgreSQL has no pg_stat_statements (its contrib package), or the project sets \
                 shared_preload_libraries, so the statements a running app keeps prepared were not re-planned (MG814)"
                    .to_string(),
            ));
        }
        None => {}
    }
    if no_rows {
        findings.push(Finding::new(
            "MG801",
            Severity::Note,
            "lost data",
            "not checked: no table holds a row (no seed, and the base tests left none), so a migration that deletes \
             rows or blanks values shows nothing; add a `seed`"
                .to_string(),
        ));
    }
    findings.extend(db.not_checked());
    findings.extend(migate_core::emptied::replaced_all(&added, &before.snapshot));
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
    // What the command left out while exiting 0: nothing here, nor the tests below, judged it.
    let mut unrun = None;
    if migrated {
        let (skipped, unknown) = left_out(db.as_ref(), history, &at_start, &head_migrations);
        unrun = skipped;
        findings.extend(
            unknown
                .into_iter()
                .filter(|f| !base_migrations.iter().any(|m| m.id == f.object)),
        );
    }
    if !migrated {
        findings.push(Finding::new(
            "MG803",
            Severity::Error,
            "head migrations",
            format!(
                "the migrations fail on a database at {base}; any schema change they made before failing is a finding \
                 of its own.{}\n{}",
                held_rows(rows_before),
                tail(&out)
            ),
        ));
    }
    let zone_given = cfg.time_zone.is_some()
        || cfg
            .settings
            .keys()
            .any(|k| k.eq_ignore_ascii_case("timezone"))
        || added
            .iter()
            .any(|(p, sql)| p.ends_with(".sql") && migate_core::emptied::sets_time_zone(sql));
    let (mut findings, changes) = migate_core::measured::judge(
        findings,
        &before,
        &after,
        &migate_core::measured::Migration {
            added: &added,
            locks: &locks,
            wal_written,
            table_bytes,
            zone_given,
            foreign_keys_off_for_rebuilds: migrator.foreign_keys_off_for_rebuilds,
            json_without_equality: features.json_without_equality,
        },
    );
    if changes
        .iter()
        .any(|c| matches!(c, Change::Dropped(o) if o.kind() == Kind::Index))
    {
        let code: Vec<(String, String)> = project::source_files(&base_dir)?
            .into_iter()
            .filter(|(path, _)| !migrator.matches(path))
            .collect();
        findings.extend(migate_core::index::hinted(&code, &changes));
    }
    // A dropped column the base version's code still uses, by its ORM's rule (MG212); no marker accepts it.
    let dropped: Vec<&migate_core::schema::Object> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Dropped(o) if matches!(o.detail, Detail::Column(_)) => Some(*o),
            _ => None,
        })
        .filter(|o| {
            after.snapshot.objects().iter().any(|t| {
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
                migate_migrators::ColumnUse::MaybeAt(at) => {
                    findings.push(Finding::new(
                        "MG212",
                        Severity::Warning,
                        format!("{}.{table}.{}", o.namespace, o.name),
                        format!(
                            "dropped, and the version at {base} names it in a file that names {table} too, farther \
                             from it than its migrator's patterns look, so a use cannot be ruled out: {}",
                            at.iter()
                                .take(3)
                                .map(|(p, l)| format!("{p}:{l}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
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
    // Why the tests' pass proves nothing, when it does not; the schema findings stand either way.
    let mut untested: Option<String> = None;
    let mut zone_unchecked = false;
    match (&cfg.test, migrated) {
        (Some(test), true) => 'head: {
            if seeded_aside {
                db.put_back()?;
                let replay = fingerprint(db.as_ref(), history_table.as_deref())?
                    .2
                    .values()
                    .any(|n| *n > 0)
                    && set_aside(&*db);
                if !replay {
                    zone_unchecked = !no_rows;
                }
                eprintln!("migate: migrating the seeded database to HEAD again, for the tests");
                let again =
                    kept.save("head-migrate-again", sh(&migrate, &head_dir, &migrate_env)?)?;
                if replay && again.status.success() {
                    let here = fingerprint(db.as_ref(), history_table.as_deref())?;
                    findings.extend(zone_replay(
                        &ZoneRun {
                            sandbox: sandbox.as_ref(),
                            db: db.as_ref(),
                            zone: cfg.zone(),
                            migrate: &migrate,
                            dir: &head_dir,
                            env: &migrate_env,
                            kept: &kept,
                            history: history_table.as_deref(),
                        },
                        &here,
                    )?);
                }
                if !again.status.success() {
                    untested = Some(format!(
                        "the head migrations passed on the database the base tests filled but failed on the seeded \
                         one, so the tests had no migrated database to run on:\n{}",
                        tail(&again)
                    ));
                    break 'head;
                }
                // A tool that keeps what it ran outside the database leaves this copy as it was.
                if unrun.is_none() {
                    unrun = left_out(db.as_ref(), history, &at_start, &head_migrations).0;
                }
            }
            if unrun.is_some() {
                break 'head;
            }
            let recorded = db.count_rows(history)?;
            // The second run below, and the head version's tests for the readback, need the migrated database as it was.
            let mut aside = set_aside(&*db);
            eprintln!("migate: running the base version's tests against it");
            let mut out = kept.save("head-test", sh(&vars(test), &base_dir, &env)?)?;
            let mut runs = "";
            // A flaky test is not the migration's fault, so a failure is run once more. Only on an exact copy: on what
            // the first run left, its own clean-up could hide a real break.
            if !out.status.success() && aside {
                eprintln!(
                    "migate: they failed; running them once again on the same migrated database:\n{}",
                    crate::check::redact(&tail(&out))
                );
                match db.put_back() {
                    Ok(()) => {
                        aside = cfg.readback.is_some() && set_aside(&*db);
                        let again =
                            kept.save("head-test-again", sh(&vars(test), &base_dir, &env)?)?;
                        if again.status.success() {
                            findings.push(Finding::new(
                                "MG810",
                                Severity::Warning,
                                "base tests",
                                format!(
                                    "the version at {base} failed its tests on the migrated database once, then passed \
                                     them on the same database: a flaky test, unless the new schema made a race worse. \
                                     The first failure:\n{}",
                                    tail(&out)
                                ),
                            ));
                        }
                        out = again;
                        runs = ", twice";
                    }
                    Err(e) => eprintln!("migate: the migrated database cannot be put back: {e}"),
                }
            }
            if !out.status.success() {
                findings.push(Finding::new(
                    "MG810",
                    Severity::Error,
                    "base tests",
                    format!(
                        "the version at {base}, still serving traffic during the deploy, fails its tests on the migrated \
                         database{runs}:\n{}",
                        tail(&out)
                    ),
                ));
            } else {
                // Calibration, after a pass: the database must still be the migrated one, and the tests must notice
                // when its tables are gone.
                let still = db.count_rows(history).unwrap_or(0);
                if still < recorded {
                    untested = Some(format!(
                        "the migration history went from {recorded} rows to {still} during the tests: they rebuilt the \
                     database instead of using the migrated one"
                    ));
                } else {
                    // Rollback compatibility: rows the new version writes, read by the old one (CircleCI 2021).
                    if let Some(readback) = &cfg.readback {
                        if aside {
                            db.put_back()?;
                        }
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
                    eprintln!(
                        "migate: checking the tests notice a database with its tables dropped"
                    );
                    if kept
                        .save("canary-test", sh(&vars(test), &base_dir, &env)?)?
                        .status
                        .success()
                    {
                        untested = Some(
                    "the base version's tests still pass with every table but the migration history dropped, so they \
                     never used the migrated database (a stub command, or a framework that makes its own test \
                     database)"
                        .into(),
                );
                    }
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
    if zone_aside && migrated {
        let here = fingerprint(db.as_ref(), history_table.as_deref())?;
        findings.extend(zone_replay(
            &ZoneRun {
                sandbox: sandbox.as_ref(),
                db: db.as_ref(),
                zone: cfg.zone(),
                migrate: &migrate,
                dir: &head_dir,
                env: &migrate_env,
                kept: &kept,
                history: history_table.as_deref(),
            },
            &here,
        )?);
    }
    if zone_unchecked {
        findings.push(Finding::new(
            "MG801",
            Severity::Note,
            "time zone",
            "not checked whether the migrations' result depends on the session's time zone (MG108): the copy migate \
             migrates again holds no rows (the base tests' rows are not in it); add a `seed`"
                .to_string(),
        ));
    }
    let findings = finish(findings, &added, &marked_files, markers, bad_markers);
    let engine = format!(
        "{} {}",
        before.snapshot.engine(),
        before
            .snapshot
            .engine_version()
            .unwrap_or("(version unknown)")
    );
    let untested = untested.map(|why| {
        format!("MG813 old-version-run-invalid: {why}. The schema findings stand; the tests judged nothing")
    });
    let why: Vec<String> = [unrun, untested, unrun_target]
        .into_iter()
        .flatten()
        .collect();
    Ok((findings, engine, (!why.is_empty()).then(|| why.join("; "))))
}

fn not_migrated(why: String) -> String {
    format!(
        "MG804 sandbox-not-migrated: {why}. The migrate command probably wrote somewhere else: check that it is told \
         where the database is ({{db}} in a variable under [sandbox] env, or {{dir}} in a flag such as --persist-to), \
         and that [sandbox] database names the file it writes"
    )
}

/// After a migrate run that exited 0: why the run cannot pass, when the history lacks a migration of `repo`, and a
/// finding for each migration whose app the history never names.
fn left_out(
    db: &dyn Database,
    history: &str,
    before: &[String],
    repo: &[migate_core::order::Migration],
) -> (Option<String>, Vec<Finding>) {
    let after = match db.first_column(history) {
        Ok(after) => after,
        Err(e) => {
            let why = not_migrated(format!("its migration history cannot be read ({e})"));
            return (Some(why), Vec::new());
        }
    };
    let left = migate_core::history::left_out(before, &after, repo);
    let skipped = (!left.skipped.is_empty()).then(|| {
        format!(
            "MG804 sandbox-not-migrated: the migrate command exited 0, but the migration history does not list {}{}. \
             They were not checked. Either the command left them out (its folder, a filter, or state it keeps outside \
             the database), or history_query in migate.toml does not return each migration's version or name",
            left.skipped[..left.skipped.len().min(3)].join(", "),
            match left.skipped.len() {
                0..=3 => String::new(),
                n => format!(" and {} more", n - 3),
            }
        )
    });
    let unknown = left
        .unknown
        .into_iter()
        .map(|id| {
            Finding::new(
                "MG801",
                Severity::Warning,
                id,
                "not checked: the migration did not run, and the migration history names no app like its folder: the \
                 project has not installed the app (INSTALLED_APPS), or the command left it out"
                    .to_string(),
            )
        })
        .collect();
    (skipped, unknown)
}

/// The table a migrator's history query reads (`SELECT name FROM d1_migrations` gives `d1_migrations`), without its
/// schema or quotes. shortcut: reads the word after the first FROM, which every bundled query has; a query of another
/// shape gives None, and its history table then counts as holding the project's rows.
fn history_table(query: &str) -> Option<String> {
    let mut words = query.split_whitespace();
    words.find(|w| w.eq_ignore_ascii_case("from"))?;
    let name = words.next()?.rsplit('.').next()?.trim_matches(['"', '`']);
    (!name.is_empty()).then(|| name.to_string())
}

/// A rehearsal: the findings on the copy, the engine and version it runs, how long the migrations took, and the
/// migrations the copy's history lists (production's, as copied).
pub struct Rehearsed {
    pub findings: Vec<Finding>,
    pub engine: String,
    pub took: Duration,
    pub applied: Vec<String>,
    /// Why the rehearsal is not a pass, when the migrate command left a migration out.
    pub not_checked: Option<String>,
}

/// Run the migrations production has not run (`ran`, from the ledger) on a copy of production made by `[rehearsal]`:
/// time them, and judge what they do to production's own rows and schema. The copy is put back when `put_back` is set
/// and removed by `destroy`, also when the run fails or is interrupted. The tests stay in the check's throwaway
/// sandbox: they would write into production's rows.
pub fn rehearse(
    cfg: &Sandbox,
    r: &Rehearsal,
    migrator: &Migrator,
    root: &Path,
    ran: &BTreeSet<String>,
) -> Result<Rehearsed, String> {
    if !engines::features(cfg.engine).rehearsal {
        return Err(
            "a rehearsal runs on PostgreSQL: set engine = \"postgres\" under [sandbox]".into(),
        );
    }
    if r.set_aside.is_some() != r.put_back.is_some() {
        return Err("[rehearsal] set_aside and put_back go together: one returns to the state the other saved".into());
    }
    match (r.data, r.unmasked_reason.as_deref().map(str::trim)) {
        (Data::Unmasked, None | Some("")) => {
            return Err(
                "[rehearsal] data = \"unmasked\" needs unmasked_reason: the copy holds production's real rows, which \
                 every command and tool that reads it sees; mask them, or record why not"
                    .into(),
            );
        }
        (Data::Unmasked, Some(why)) => {
            eprintln!("migate: the copy holds production's unmasked rows ({why})");
        }
        (Data::Masked, _) => {}
    }
    on_signals();
    let tmp = TempDir::create()?;
    // As in a check: name the repository, and remove what killed runs left (a copy a killed rehearsal made, too).
    let repo = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let _ = std::fs::write(tmp.0.join("repo"), repo.as_os_str().as_encoded_bytes());
    sweep(root, &tmp.0);
    let dir = tmp.0.join("db");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let history = migrator
        .history
        .postgres
        .as_deref()
        .unwrap_or(&migrator.history.query);
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let head = Checkout::add(root, "HEAD", &tmp.0.join("head"))?;
    let head_dir = head.0.join(prefix.trim());

    // The provider's commands get migate's own environment (its credentials), never the project's commands.
    let own: BTreeMap<String, String> = std::env::vars().collect();
    eprintln!("migate: making the copy of production");
    let out = sh(&r.copy, root, &own)?;
    if !out.status.success() {
        return Err(format!(
            "the [rehearsal] copy command failed:\n{}",
            tail(&out)
        ));
    }
    let url = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or_default()
        .to_string();
    if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
        return Err(
            "the [rehearsal] copy command must print the copy's connection URL (postgres://...) as its last line"
                .into(),
        );
    }
    let sandbox = engines::external(
        &dir,
        &url,
        migate_engine_postgres::Hooks {
            set_aside: r.set_aside.clone(),
            put_back: r.put_back.clone(),
            destroy: r.destroy.clone(),
            // As the copy command ran: in the project's root, so the guide's relative commands mean the same.
            root: std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()),
        },
    )?;
    let placeholders = sandbox.placeholders();
    let name = cfg.database_name.clone().unwrap_or_default();
    let vars = |s: &str| {
        let mut s = s
            .replace("{dir}", &dir.to_string_lossy())
            .replace("{database}", &name);
        for (key, value) in &placeholders {
            s = s.replace(&format!("{{{key}}}"), value);
        }
        s
    };
    let migrate = vars(cfg.migrate.as_deref().unwrap_or(&migrator.migrate.command));
    let (env, migrate_env) = command_env(cfg, migrator, &vars, &tmp.0)?;
    let kept = Kept::new(cfg.keep_output.as_deref().map(|p| root.join(p)))?;
    if let Some(setup) = &cfg.setup {
        let out = kept.save("head-setup", sh(&vars(setup), &head_dir, &env)?)?;
        if !out.status.success() {
            return Err(format!(
                "the setup command failed in the head checkout:\n{}",
                tail(&out)
            ));
        }
    }

    let db = sandbox.open(history)?;
    let applied = db.first_column(history).map_err(|e| {
        format!("the copy's migration history cannot be read (is it a copy of production?):\n{e}")
    })?;
    // The migrations production has not run, by the ledger: where findings point and markers count.
    let project = project::read(&head_dir, migrator)?;
    let to_run: Vec<_> = project
        .migrations
        .into_iter()
        .filter(|m| !ran.contains(&m.id))
        .collect();
    let pending: Vec<(String, String)> = project
        .files
        .into_iter()
        .filter(|f| !ran.contains(&f.id))
        .map(|f| (f.path, String::from_utf8_lossy(&f.bytes).into_owned()))
        .collect();
    let (mut markers, mut bad_markers) = (Vec::new(), Vec::new());
    for (path, text) in &pending {
        let (m, bad) = contract::parse(path, text);
        markers.extend(m);
        bad_markers.extend(bad);
    }
    let marked_files = cfg
        .contract_marker
        .as_deref()
        .map_or_else(Vec::new, |word| project_markers(&pending, word));

    let reset = r.set_aside.is_some();
    if reset {
        db.set_aside()?;
    }
    let before = measure(db.as_ref(), without_host_tables(db.snapshot()?), false)?;
    let (wal_before, table_bytes) = (db.wal_position()?, db.table_bytes()?);
    db.watch_locks()?;
    eprintln!("migate: migrating the copy to HEAD");
    let started = std::time::Instant::now();
    let out = kept.save("rehearsal-migrate", sh(&migrate, &head_dir, &migrate_env)?)?;
    let took = started.elapsed();
    let locks = db.locks_taken()?;
    let wal_written = wal_before
        .zip(db.wal_position()?)
        .map(|(was, now)| now.saturating_sub(was));
    let after = measure(db.as_ref(), without_host_tables(db.snapshot()?), false)?;
    let mut findings = Vec::new();
    if !out.status.success() {
        findings.push(Finding::new(
            "MG803",
            Severity::Error,
            "head migrations",
            format!(
                "the migrations fail on the copy of production, so they would fail at deploy.{}\n{}",
                held_rows(&before.rows),
                tail(&out)
            ),
        ));
    }
    let mut not_checked = None;
    if out.status.success() {
        let (skipped, unknown) = left_out(db.as_ref(), history, &applied, &to_run);
        not_checked = skipped;
        findings.extend(unknown);
    }
    let zone_given = cfg.time_zone.is_some()
        || cfg
            .settings
            .keys()
            .any(|k| k.eq_ignore_ascii_case("timezone"));
    let (mut findings, _) = migate_core::measured::judge(
        findings,
        &before,
        &after,
        &migate_core::measured::Migration {
            added: &pending,
            locks: &locks,
            wal_written,
            table_bytes,
            zone_given,
            foreign_keys_off_for_rebuilds: migrator.foreign_keys_off_for_rebuilds,
            json_without_equality: engines::features(cfg.engine).json_without_equality,
        },
    );
    // As in a check: counting rows and values misses a literal written over every row, or a table production holds
    // empty today.
    findings.extend(migate_core::emptied::deleted_all(&pending, |t| {
        host_table(t.rsplit('.').next().unwrap_or(t))
    }));
    findings.extend(migate_core::emptied::replaced_all(
        &pending,
        &before.snapshot,
    ));
    if reset {
        db.put_back()?;
    }
    let engine = format!(
        "{} {} (a copy of production)",
        before.snapshot.engine(),
        before
            .snapshot
            .engine_version()
            .unwrap_or("(version unknown)")
    );
    let findings = finish(findings, &pending, &marked_files, markers, bad_markers);
    drop(db);
    // A copy left behind holds production's data: its destroy failing is a failure of the run, not a footnote.
    sandbox.finish().map_err(|e| {
        format!(
            "the copy of production was not destroyed ({e}); remove it with your destroy command"
        )
    })?;
    drop(sandbox);
    Ok(Rehearsed {
        findings,
        engine,
        took,
        applied,
        not_checked,
    })
}

/// A command's environment variables, by name.
type Env = BTreeMap<String, String>;

/// The environment of the project's commands, and of its migrate command, which also gets the migrator's run mode:
/// migate's own variables only as far as `PASSED`, tools.toml and `pass_env` allow (an inherited connection URL could
/// point at production), then the migrator's and the configuration's, with temp files kept in the run's folder.
fn command_env(
    cfg: &Sandbox,
    migrator: &Migrator,
    vars: &dyn Fn(&str) -> String,
    run: &Path,
) -> Result<(Env, Env), String> {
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
    // SQLite's localtime, and the project's own code, read the zone from TZ; the configuration may still set it.
    env.insert("TZ".into(), cfg.zone().into());
    env.extend(
        migrator
            .migrate
            .env
            .iter()
            .chain(&cfg.env)
            .map(|(k, v)| (k.clone(), vars(v))),
    );
    // The project's own temp files (test runners, Wrangler) go in the run's folder, so its cleanup takes them too.
    let scratch = run.join("tmp");
    std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    for var in ["TMPDIR", "TEMP", "TMP"] {
        env.insert(var.into(), scratch.to_string_lossy().into_owned());
    }
    // Tools that would write under HOME are pointed into the run (tools.toml); a value the configuration sets wins.
    for (var, value) in &tools().env {
        env.entry(var.clone()).or_insert_with(|| vars(value));
    }
    let mut migrate_env = env.clone();
    migrate_env.extend(
        migrator
            .migrate
            .migrate_env
            .iter()
            .chain(&cfg.env)
            .map(|(k, v)| (k.clone(), vars(v))),
    );
    Ok((env, migrate_env))
}

/// One migration of the seeded rows, as MG108 compares it: each column's value digest and count, each table's rows;
/// not the migration history, whose times follow the clock.
type Fingerprint = (
    BTreeMap<String, String>,
    BTreeMap<String, u64>,
    BTreeMap<String, u64>,
);

fn fingerprint(db: &dyn Database, history: Option<&str>) -> Result<Fingerprint, String> {
    let mine = |k: &String| history.is_none_or(|h| k.split('.').nth(1) != Some(h));
    let values: BTreeMap<String, u64> = project_keys(db.value_counts()?)
        .into_iter()
        .filter(|(k, _)| mine(k))
        .collect();
    let digests = db
        .value_digests()?
        .into_iter()
        .filter(|(k, _)| values.contains_key(k))
        .collect();
    let rows = project_keys(db.row_counts()?)
        .into_iter()
        .filter(|(k, _)| mine(k))
        .collect();
    Ok((digests, values, rows))
}

fn view(f: &Fingerprint) -> migate_core::rows::Migrated<'_> {
    (&f.0, &f.1, &f.2)
}

/// What the time-zone replay needs to migrate the kept copy again.
struct ZoneRun<'a> {
    sandbox: &'a dyn migate_core::engine::Sandbox,
    db: &'a dyn Database,
    zone: &'a str,
    migrate: &'a str,
    dir: &'a Path,
    env: &'a Env,
    kept: &'a Kept,
    history: Option<&'a str>,
}

/// MG108: the kept copy migrated in a distant zone, then in production's again (what differs between production's
/// two runs follows the clock, not the zone), compared with `here`, its migration in production's zone. Leaves the
/// copy migrated in production's zone, as `here` was, and no copy kept.
fn zone_replay(run: &ZoneRun, here: &Fingerprint) -> Result<Vec<Finding>, String> {
    let other = if run.zone == "Pacific/Chatham" {
        "America/St_Johns"
    } else {
        "Pacific/Chatham"
    };
    eprintln!(
        "migate: migrating the seeded database again in {other}, then in {} again, to see whether the result depends on \
         the time zone",
        run.zone
    );
    run.db.put_back()?;
    run.db.set_aside()?;
    run.sandbox.set_time_zone(other)?;
    let mut env = run.env.clone();
    env.insert("TZ".into(), other.into());
    let out = run
        .kept
        .save("zone-migrate", sh(run.migrate, run.dir, &env)?);
    // Read back in production's zone, as `here` was: a timestamptz renders in the reading session's zone.
    run.sandbox.set_time_zone(run.zone)?;
    let there = match out?.status.success() {
        true => Some(fingerprint(run.db, run.history)?),
        false => None,
    };
    run.db.put_back()?;
    let out = run
        .kept
        .save("zone-migrate-again", sh(run.migrate, run.dir, run.env)?)?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let again = fingerprint(run.db, run.history)?;
    Ok(migate_core::rows::zone_dependent(
        run.zone,
        other,
        view(here),
        there.as_ref().map(view),
        view(&again),
    ))
}

/// Whether the database could be set aside for a test run; when not, the next run meets the rows this one left.
/// What the core's judge compares, read from the database as it is now around `snapshot`. `full`: also what only a
/// check reads (value digests, sequences, replication, objects the model does not cover); a rehearsal does not.
fn measure(db: &dyn Database, snapshot: Snapshot, full: bool) -> Result<Measured, String> {
    Ok(Measured {
        rows: project_keys(db.row_counts()?),
        values: project_keys(db.value_counts()?),
        identities: db.table_identities()?,
        privileges: db.privileges()?,
        storage: db.table_storage()?,
        digests: full.then(|| db.value_digests()).transpose()?,
        sequences_behind: full.then(|| db.sequences_behind()).transpose()?,
        replication: full.then(|| db.replication()).transpose()?,
        unmodelled: full.then(|| db.unmodelled()).transpose()?,
        snapshot,
    })
}

fn set_aside(db: &dyn migate_core::engine::Database) -> bool {
    db.set_aside()
        .map_err(|e| {
            eprintln!(
                "migate: the database cannot be copied ({e}); the next test run starts from the rows this one leaves"
            )
        })
        .is_ok()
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
    let out = finish_command(child, command);
    live().groups.retain(|g| *g != id);
    out
}

/// Wait for a command and collect its output. When it has exited but a process it started still holds its output
/// open, the output is collected for a few seconds more, then its process group is stopped: waiting on the pipe would
/// otherwise hold the run until its time limit.
fn finish_command(mut child: std::process::Child, command: &str) -> Result<Output, String> {
    use std::io::Read;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let status = child
        .wait()
        .map_err(|e| format!("cannot run `{command}`: {e}"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !(stdout.is_finished() && stderr.is_finished()) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    if !(stdout.is_finished() && stderr.is_finished()) {
        eprintln!(
            "migate: `{command}` exited, but a process it started kept its output open; that process was stopped"
        );
        stop_group(child.id());
    }
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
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
                (!reason.is_empty() && !contract::placeholder(reason)).then(|| {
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
    // A container is no process of migate's: the run's folder names it. A copy whose destroy fails keeps its folder,
    // the record a later run tries again.
    let kept: Vec<PathBuf> = l
        .dirs
        .iter()
        .filter(|d| !engines::stop_left_behind(&d.join("db")))
        .cloned()
        .collect();
    l.dirs.retain(|d| !kept.contains(d));
    for (dir, root) in l.worktrees.drain(..) {
        remove_worktree(&root, &dir);
    }
    for d in l.dirs.drain(..) {
        let _ = std::fs::remove_dir_all(d);
    }
    eprintln!("{why}");
    if let Some(report) = ON_ABORT.get() {
        report(why);
    }
    std::process::exit(3);
}

/// What an interrupted or timed-out run prints on stdout before it exits, set by the command (its JSON or SARIF
/// failure document), so a reader of that output is not left with an empty file.
static ON_ABORT: std::sync::OnceLock<Report> = std::sync::OnceLock::new();

/// A printer of a failure, for [`ON_ABORT`].
type Report = Box<dyn Fn(&str) + Send + Sync>;

/// Set what [`abort`] prints; the first call wins.
pub fn on_abort(report: impl Fn(&str) + Send + Sync + 'static) {
    let _ = ON_ABORT.set(Box::new(report));
}

/// SIGINT to a database server: PostgreSQL's fast shutdown, which ends the sessions and exits only once its children
/// have. A process-group signal would reach the server alone, since each child runs in a session of its own
/// (`setsid()` in PostgreSQL's miscinit.c). SIGQUIT, the immediate shutdown, if it is still running after 30 seconds,
/// and SIGKILL only after that: a killed server leaves its shared memory segment behind.
fn stop_server(pid: u32) {
    let send = |sig: Signal| {
        if let Some(p) = process_id(pid) {
            let _ = rustix::process::kill_process(p, sig);
        }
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
    for (sig, tenths) in [(Signal::INT, 300), (Signal::QUIT, 100)] {
        send(sig);
        for _ in 0..tenths {
            if !running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    send(Signal::KILL);
}

/// SIGTERM to a process group, then SIGKILL if it is still there after two seconds. Through the kernel, so a system
/// without a `kill` command still stops a run's commands.
fn stop_group(group: u32) {
    let Some(g) = process_id(group) else {
        return;
    };
    let _ = rustix::process::kill_process_group(g, Signal::TERM);
    for _ in 0..20 {
        if rustix::process::test_kill_process_group(g).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = rustix::process::kill_process_group(g, Signal::KILL);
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
        if mine && pid != me && !alive(pid) {
            // A copy whose destroy failed keeps the run's folder, its record, for the next run to try again.
            if !engines::stop_left_behind(&entry.path().join("db")) {
                continue;
            }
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

/// Whether process `pid` exists. Only "no such process" (ESRCH) says it is gone: another user's live process refuses
/// the signal (EPERM), and no `kill` command is run, so a system without one cannot make a live run look dead.
fn alive(pid: u32) -> bool {
    process_id(pid)
        .is_some_and(|p| rustix::process::test_kill_process(p) != Err(rustix::io::Errno::SRCH))
}

fn process_id(pid: u32) -> Option<rustix::process::Pid> {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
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
