//! The composition root for engines: the one module that names engine crates. The runner (`sandbox.rs`) works
//! through the `engine` port only, so an engine is added here and in the config, not in the runner.

use std::path::Path;
use std::process::{Child, Command};

use migate_core::engine;
use migate_migrators::tools;

use crate::config::{Engine, Sandbox};

/// What each engine does, which the runner and the rules read instead of its name.
pub fn features(engine: Engine) -> engine::Features {
    use engine::{Dialect, Features};
    match engine {
        Engine::Sqlite => Features {
            dialect: Dialect::Sqlite,
            transactional_ddl: true,
            json_without_equality: false,
            squawk: false,
            replans_prepared: false,
            rehearsal: false,
        },
        Engine::Postgres => Features {
            dialect: Dialect::Postgres,
            transactional_ddl: true,
            json_without_equality: true,
            squawk: true,
            replans_prepared: true,
            rehearsal: true,
        },
        Engine::Mysql => Features {
            dialect: Dialect::Mysql,
            transactional_ddl: false,
            json_without_equality: false,
            squawk: false,
            replans_prepared: false,
            rehearsal: false,
        },
    }
}

/// The throwaway database for one run, in `dir`: a file for SQLite (`database` is where the project's tool writes
/// it, when that is not the file migate names), a server for PostgreSQL, started through `spawn`, a container for
/// MySQL.
pub fn start(
    cfg: &Sandbox,
    dir: &Path,
    database: Option<String>,
    spawn: &mut dyn FnMut(&mut Command) -> std::io::Result<Child>,
) -> Result<Box<dyn engine::Sandbox>, String> {
    Ok(match cfg.engine {
        Engine::Sqlite if !cfg.settings.is_empty() => {
            return Err("`settings` under [sandbox] apply to a PostgreSQL sandbox only".into());
        }
        Engine::Sqlite if cfg.image.is_some() => {
            return Err(
                "`image` under [sandbox] applies to a PostgreSQL or MySQL sandbox only".into(),
            );
        }
        Engine::Mysql if !cfg.settings.is_empty() => {
            return Err("`settings` under [sandbox] apply to a PostgreSQL sandbox only".into());
        }
        Engine::Sqlite => Box::new(migate_engine_sqlite::Throwaway::new(
            dir.join("sandbox.db"),
            database,
        )),
        Engine::Postgres => Box::new(match &cfg.image {
            Some(image) => migate_engine_postgres::Server::container(
                dir,
                image,
                &tools().postgres_bin_dirs,
                &cfg.server_settings(),
            )?,
            None => migate_engine_postgres::Server::start(
                dir,
                cfg.target_version.as_deref(),
                &tools().postgres_bin_dirs,
                &cfg.server_settings(),
                spawn,
            )?,
        }),
        Engine::Mysql => Box::new(migate_engine_mysql::Server::container(
            dir,
            cfg.image.as_deref().unwrap_or(migate_engine_mysql::IMAGE),
        )?),
    })
}

/// Stop what a killed run's database left running in `dir` (the folder `start` was given), before the folder goes:
/// a PostgreSQL server or a MySQL container outlives the run that started it; a SQLite file leaves nothing running.
/// Whether what the run left is gone; `false` when a copy's `destroy` failed, so its record must be kept.
pub fn stop_left_behind(dir: &Path) -> bool {
    migate_engine_mysql::stop_left_container(dir);
    migate_engine_postgres::stop_left_server(dir)
}

/// A copy of production at `url` for a rehearsal, managed through `hooks` (PostgreSQL only).
pub fn external(
    dir: &Path,
    url: &str,
    hooks: migate_engine_postgres::Hooks,
) -> Result<Box<dyn engine::Sandbox>, String> {
    Ok(Box::new(migate_engine_postgres::Server::external(
        dir,
        url,
        &tools().postgres_bin_dirs,
        hooks,
    )?))
}
