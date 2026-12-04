//! `migate.toml`: the project's settings, so the flags need not be typed every time. Flags win over the file.
//!
//! ```toml
//! required_version = ">=0.2"                  # optional: an older or newer migate refuses to run (exit 3)
//! migrator = "payload"
//! ledger = "db/migate-ledger.json"            # relative to the project directory
//! base = "origin/main"
//! out_of_order = "block"                    # optional: the project's runner refuses migrations older than the last
//! history_query = "SELECT version FROM dbmate.schema_migrations"   # optional: where the project keeps its history
//! migrations_dir = "d1/migrations"           # the one folder this migrator runs; required when it finds several sets
//!
//! # Optional: migrate a throwaway SQLite database at base and at head, diff the schemas, run the base version's tests.
//! [sandbox]
//! engine = "sqlite"                            # or "postgres", "mysql": a server, {url} is its connection URL
//! env = { DATABASE_URL = "sqlite:///{db}" }   # how the project is told where the database is; {db} is its path
//! database_name = "app"                        # Wrangler D1: the database's name in wrangler.toml
//! shared = "apps/web/.wrangler"                # a database the project keeps inside its own checkout
//! setup = "pnpm install --frozen-lockfile"     # run in each checkout first (a fresh checkout has no dependencies)
//! seed = "pnpm run seed"                       # optional: rows for the data-loss check
//! test = "pnpm test"                           # the base version's tests, run against the migrated database
//! readback = "pnpm run readback"               # optional: the base version reads every row the head version wrote
//! target_version = "3.37.2"                     # optional: production's engine version (SQLite 3.37.2, PostgreSQL 15)
//! settings = { lock_timeout = "5s" }            # optional, PostgreSQL: settings production's role or connection has
//! time_zone = "Europe/Paris"                    # optional: production's session time zone (UTC when unstated)
//! keep_output = "migate-output"                 # optional: every command's full output, one file per step
//! timeout = "60m"                               # optional: the whole run's limit (s, m or h; the default is 60m)
//!
//! # Optional, PostgreSQL: `migate rehearse` runs the pending migrations on a copy of production, in the release job.
//! [rehearsal]
//! copy = "./make-copy.sh"                       # makes the copy; its last line of output is the copy's URL
//! set_aside = "./snapshot.sh"                   # optional: save the copy's state ($MIGATE_URL); else migate copies it
//! put_back = "./restore.sh"                     # optional: return to that state
//! destroy = "./drop-copy.sh"                    # removes the copy, also when the run fails or is interrupted
//! data = "masked"                               # or "unmasked", with unmasked_reason: production's real rows
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The migate versions this project's settings and verdicts are for (`>=0.2`, `>=0.2, <0.4`): any other version
    /// exits 3, so a CI runner on an old migate cannot pass a change the project's own version would fail.
    pub required_version: Option<String>,
    pub migrator: Option<String>,
    pub ledger: Option<String>,
    /// How the ledger file stores entries: "migate" (the default) or "sha256", a project's own `{name: sha256 of the
    /// file}` record read as it is (any edit is then MG001: there is no code-only hash).
    pub ledger_format: Option<String>,
    pub base: Option<String>,
    /// Overrides the migrator's out-of-order policy (block, warn or allow) when the project's own runner differs.
    pub out_of_order: Option<String>,
    /// Overrides the migrator's history query when the project keeps the history elsewhere (dbmate's
    /// `--migrations-table`, a renamed table): one row per applied migration, as the migrator records it.
    pub history_query: Option<String>,
    /// The folder whose migrations this migrator runs, when the project keeps more than one migration set.
    pub migrations_dir: Option<String>,
    pub sandbox: Option<Sandbox>,
    pub rehearsal: Option<Rehearsal>,
    /// `migate check --strict` by default: anything not checked fails the gate.
    pub strict: Option<bool>,
}

/// `[rehearsal]`: the commands that make and manage a copy of production for `migate rehearse`. Each runs with
/// migate's own environment (a provider's credentials) and `MIGATE_URL` set to the copy's URL; the project's own
/// commands get the filtered `[sandbox]` environment, as in a check.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rehearsal {
    /// Makes the copy (a restored backup, a database branch, a snapshot's clone) and prints its connection URL on its
    /// last line of output. Never a copy that reads from production as it goes: the migrations need a full one.
    pub copy: String,
    pub set_aside: Option<String>,
    pub put_back: Option<String>,
    pub destroy: Option<String>,
    /// What the copy holds: `masked` (personal data replaced) or `unmasked` (production's real rows), which needs
    /// `unmasked_reason`: a deliberate, recorded decision, since every command and tool that reads the copy sees them.
    pub data: Data,
    pub unmasked_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Data {
    Masked,
    Unmasked,
}

/// The database engine the throwaway database runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Sqlite,
    /// A local PostgreSQL server started for the run; `{url}` is its connection URL.
    Postgres,
    /// A MySQL server in a container (`image`, `mysql:8.4` by default) started for the run; `{url}` is its connection
    /// URL and `{mysql}` its own client.
    Mysql,
}

/// `[sandbox]`. In commands and values, `{db}` is the throwaway SQLite database's path, `{url}` the throwaway Postgres
/// or MySQL server's connection URL, and `{dir}` the run's folder.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sandbox {
    #[serde(default)]
    pub engine: Engine,
    /// Variables for every command, on top of the migrator's own.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Names of variables to pass through from migate's own environment. Nothing else is passed, except the
    /// toolchain's (PATH, HOME, language managers): an inherited connection URL could point at production.
    #[serde(default)]
    pub pass_env: Vec<String>,
    /// Where the migrate command writes the database, when the tool picks the file name itself; a `*` in the file name
    /// matches one file. Default: `{db}`.
    pub database: Option<String>,
    /// Replaces the migrator's migrate command.
    pub migrate: Option<String>,
    /// A folder inside the project where the migrate command keeps its database when it cannot be told where (a local
    /// D1 under `.wrangler`, say). Both checkouts get it as a link to `{dir}/shared`, so base and head migrate one
    /// database; name the file with `database = "{dir}/shared/..."`.
    pub shared: Option<String>,
    /// The database's name in the project's own configuration, for migrate commands that need one (`{database}`;
    /// Wrangler D1's database name or binding).
    pub database_name: Option<String>,
    pub setup: Option<String>,
    /// Run in the base checkout after the base migrations, to put rows in the database; with the rows the base tests
    /// write, they show data a migration loses. The head tests start again from these rows alone.
    pub seed: Option<String>,
    /// The base version's tests. Run three times: on the database at base (they must pass, or their verdict means
    /// nothing), at head (the check), and after a pass, on the same throwaway database with every table but the migration
    /// history dropped (they must fail, or they never used the database).
    pub test: Option<String>,
    /// Rollback compatibility: run in the base checkout after the head version's tests wrote rows to the migrated
    /// database, it reads every row with the base version's code (Django's `full_clean()` on each, a Rails runner
    /// loading each model) and fails on one it cannot read (MG812).
    pub readback: Option<String>,
    /// The engine version production runs (`3.37.2` for SQLite, `15` for PostgreSQL, `8.0` for MySQL), when it differs
    /// from the sandbox's: syntax production lacks is an error (MG701), and PostgreSQL runs on that major when
    /// installed. MySQL runs on its image's version, and says so (MG806) when that is not production's.
    pub target_version: Option<String>,
    /// PostgreSQL settings production applies outside the migrations, on the role or the connection that runs them
    /// (`lock_timeout = "5s"`): the throwaway server runs every session with them, so the checks see what production
    /// would (a lock timeout set there counts for MG411).
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// The time zone production's sessions run in (`Europe/Paris`): every sandbox session and command runs in it, UTC
    /// when unstated (a `timezone` setting counts too), so a laptop and CI agree. The migrations also run once in a
    /// distant zone, and a value that comes out different is MG108.
    pub time_zone: Option<String>,
    /// A PostgreSQL image to run the throwaway database from instead of the machine's own server
    /// (`supabase/postgres:17.6.1.064`), through the `docker` command: its extensions, roles and exact version, as
    /// production has them. The project's commands connect as `postgres`. For MySQL, the image the server runs from
    /// (`mysql:8.0`; `mysql:8.4` when unset); the project's commands connect as `root`.
    pub image: Option<String>,
    /// A folder (relative to the repository root) to keep every command's full output in, one file per step, since
    /// the run's own folder is removed when it ends. For CI, upload it as an artifact.
    pub keep_output: Option<String>,
    /// A project's own contract marker word (`CONTRACT` for `// CONTRACT: <why>`). A migration of the change holding
    /// such a line, with a reason, is an intended contract step: its findings that point at a known line are accepted,
    /// as a `migate: contract` marker would accept each. The rules no marker can accept stay.
    pub contract_marker: Option<String>,
    /// The whole run's time limit (`90s`, `30m`, `2h`; 60 minutes when unset): past it, the running command and the
    /// server are stopped, the run removed, and nothing is checked, as on an interrupt.
    pub timeout: Option<String>,
}

impl Sandbox {
    /// The zone every sandbox session and command runs in: `time_zone`, else a `timezone` setting, else UTC.
    pub fn zone(&self) -> &str {
        self.time_zone
            .as_deref()
            .or_else(|| {
                self.settings
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("timezone"))
                    .map(|(_, v)| v.as_str())
            })
            .unwrap_or("UTC")
    }

    /// The settings the server starts with, less the time zone, which [`Sandbox::zone`] sets on its own.
    pub fn server_settings(&self) -> BTreeMap<String, String> {
        self.settings
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("timezone"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

/// A duration such as `90s`, `30m` or `2h`.
pub fn duration(text: &str) -> Result<std::time::Duration, String> {
    let text = text.trim();
    // The unit is the last character, which may be more than one byte (`5é` is refused, not a panic).
    let (number, unit) = text.split_at(text.char_indices().last().map_or(0, |(i, _)| i));
    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        _ => 0,
    };
    match number.parse::<u64>() {
        Ok(n) if n > 0 && seconds > 0 && n.checked_mul(seconds).is_some() => {
            Ok(std::time::Duration::from_secs(n * seconds))
        }
        _ => Err(format!("{text:?} is not a duration such as 90s, 30m or 2h")),
    }
}

/// `explicit` is `--config`; without it, `<root>/migate.toml` is read if present.
pub fn load(root: &Path, explicit: Option<&Path>) -> Result<Config, String> {
    let (path, required) = match explicit {
        Some(p) => (p.to_path_buf(), true),
        None => (root.join("migate.toml"), false),
    };
    let cfg: Config = match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == ErrorKind::NotFound && !required => Config::default(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if let Some(requirement) = &cfg.required_version {
        let version = env!("CARGO_PKG_VERSION");
        if !meets(requirement, version)
            .map_err(|e| format!("{}: required_version: {e}", path.display()))?
        {
            return Err(format!(
                "{}: this project needs migate {requirement} (required_version), and this is migate {version}: \
                 install a matching migate, or change required_version",
                path.display()
            ));
        }
    }
    Ok(cfg)
}

/// Whether `version` (`0.1.0`) meets `requirement`: comma-separated clauses, each `>=`, `>`, `<=`, `<` or `==` and a
/// version of one to three numbers (`>=0.2`, `>=0.2, <0.4`); a bare version means `==`. Anything else is an error,
/// never a pass: a requirement migate cannot read is one it cannot say it meets.
pub fn meets(requirement: &str, version: &str) -> Result<bool, String> {
    fn parse(v: &str) -> Option<[u64; 3]> {
        let parts: Vec<&str> = v.trim().split('.').collect();
        if parts.len() > 3 {
            return None;
        }
        let mut out = [0; 3];
        for (slot, part) in out.iter_mut().zip(&parts) {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *slot = part.parse().ok()?;
        }
        Some(out)
    }
    let have = parse(version).ok_or_else(|| format!("`{version}` is not a version"))?;
    let mut met = true;
    for clause in requirement.split(',') {
        let clause = clause.trim();
        let (op, rest) = ["==", ">=", "<=", ">", "<"]
            .iter()
            .find_map(|op| clause.strip_prefix(op).map(|rest| (*op, rest)))
            .unwrap_or(("==", clause));
        let want = parse(rest).ok_or_else(|| {
            format!("`{requirement}` is not a version requirement (for example \">=0.2\" or \">=0.2, <0.4\")")
        })?;
        met &= match op {
            ">=" => have >= want,
            ">" => have > want,
            "<=" => have <= want,
            "<" => have < want,
            _ => have == want,
        };
    }
    Ok(met)
}

#[cfg(test)]
mod tests {
    use super::{duration, meets};

    #[test]
    fn version_requirements() {
        for (req, ok) in [
            (">=0.1", true),
            (">=0.1.0", true),
            (">0.1", false),
            (">=0.2", false),
            ("<0.2", true),
            ("<=0.1.0", true),
            ("==0.1.0", true),
            ("0.1", true),
            ("0.1.1", false),
            (">=0.1, <0.2", true),
            (" >= 0.1 ,<0.1.1 ", true),
            (">=0.1, <0.1", false),
        ] {
            assert_eq!(meets(req, "0.1.0"), Ok(ok), "{req}");
        }
        // Ten sorts after nine as a number, not as text.
        assert_eq!(meets(">=0.9", "0.10.0"), Ok(true));
        for bad in [
            "",
            "banana",
            ">=",
            ">=0.1.2.3",
            "~0.1",
            ">=0.1,",
            "^0.1",
            ">=0.-1",
            ">=v0.1",
        ] {
            assert!(meets(bad, "0.1.0").is_err(), "{bad}");
        }
    }
    use std::time::Duration;

    #[test]
    fn durations_in_seconds_minutes_and_hours() {
        assert_eq!(duration("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(duration("30m"), Ok(Duration::from_secs(1800)));
        assert_eq!(duration(" 2h "), Ok(Duration::from_secs(7200)));
        // u64::MAX hours overflows the seconds.
        for bad in [
            "5é",
            "é",
            "0m",
            "30",
            "m",
            "1.5h",
            "-1s",
            "10 m",
            "5d",
            "18446744073709551615h",
        ] {
            assert!(duration(bad).is_err(), "{bad:?}");
        }
    }
}
