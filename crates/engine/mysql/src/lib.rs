//! migate's MySQL engine, behind the engine port: a throwaway server per run from an image (`mysql:8.4` by default),
//! through the `docker` command, and a reader that turns `information_schema` into the canonical [`Snapshot`]
//! (`docs/research/architecture.md` section 4).
//!
//! Every query runs through the container's own client (`docker exec <container> mysql`), so the machine needs no
//! MySQL install. Each query returns one JSON document, which keeps names and values exact whatever they hold.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use migate_core::engine;
use migate_core::schema::{
    Column, DataType, Detail, ForeignKey, Generated, Index, IndexPart, Kind, Object, Snapshot,
    TypeFamily,
};
use serde_json::Value;

/// MySQL has no sequences: an AUTO_INCREMENT column is an identity column.
pub const CAPABILITIES: [Kind; 12] = [
    Kind::Namespace,
    Kind::Table,
    Kind::Column,
    Kind::PrimaryKey,
    Kind::Unique,
    Kind::Check,
    Kind::ForeignKey,
    Kind::Index,
    Kind::View,
    Kind::Trigger,
    Kind::Routine,
    Kind::Enum,
];

/// The image a MySQL sandbox runs when `[sandbox] image` names none.
pub const IMAGE: &str = "mysql:8.4";

/// The database the image creates, which `{url}` names.
const DATABASE: &str = "migate";

/// The file in a run's folder that names its container, written before the container exists.
const CONTAINER: &str = "mysql-container";

/// The client's options inside the container (the server's credentials), so no password is ever on a command line.
const DEFAULTS: &str = "--defaults-extra-file=/migate.cnf";

/// Where [`engine::Database::set_aside`] keeps its copy, inside the container.
const ASIDE: &str = "/tmp/migate-set-aside.sql";

/// The databases the server keeps for itself; every other one is the project's.
const SYSTEM: &str = "('mysql', 'information_schema', 'performance_schema', 'sys')";

/// A throwaway MySQL server in a container, served on a free local port until dropped.
#[derive(Debug)]
pub struct Server {
    /// The container's name.
    name: String,
    /// The project's commands' connection (`{url}`), as root.
    url: String,
    /// The accounts the server had when [`engine::Database::set_aside`] copied the databases, and the statements that
    /// rebuild the project's own as they were.
    accounts: RefCell<Option<(BTreeSet<String>, Vec<String>)>>,
}

impl Server {
    /// A throwaway server from `image` (an official `mysql` image or one built on it), through the `docker` command
    /// (podman, Colima and OrbStack provide one). The container is named in `dir` before it exists, labelled
    /// `migate=sandbox`, and removed when the server is dropped; containers dead runs left are removed first.
    pub fn container(dir: &Path, image: &str) -> Result<Server, String> {
        sweep_containers();
        if docker(&["image", "inspect", "--format", "{{.Id}}", image]).is_err() {
            eprintln!("migate: pulling {image}");
            docker(&["pull", "--quiet", image])?;
        }
        let password = random_hex()?;
        let name = format!("migate-{}-{}", std::process::id(), &random_hex()?[..12]);
        // Named before it exists, so that a run stopped from here on still removes it (`stop_left_container`).
        let record = dir.join(CONTAINER);
        std::fs::write(&record, &name).map_err(|e| format!("{}: {e}", record.display()))?;
        let mut server = Server {
            name: name.clone(),
            url: String::new(),
            accounts: RefCell::new(None),
        };
        docker(&[
            "run",
            "--detach",
            "--name",
            &name,
            "--label",
            "migate=sandbox",
            "--env",
            &format!("MYSQL_ROOT_PASSWORD={password}"),
            "--env",
            &format!("MYSQL_DATABASE={DATABASE}"),
            "--publish",
            "127.0.0.1::3306",
            image,
        ])?;
        let published = docker(&["port", &name, "3306/tcp"])?;
        let port = published
            .lines()
            .find_map(|l| l.strip_prefix("127.0.0.1:"))
            .ok_or_else(|| format!("docker port {name}: no local port in `{published}`"))?;
        server.url = format!("mysql://root:{password}@127.0.0.1:{port}/{DATABASE}");
        // The client's options, from the container's own environment: no password on any command line.
        docker(&[
            "exec",
            &name,
            "sh",
            "-c",
            "umask 077 && printf '[client]\\nuser=root\\npassword=%s\\ndefault-character-set=utf8mb4\\n' \
             \"$MYSQL_ROOT_PASSWORD\" > /migate.cnf",
        ])?;
        server.wait_ready(image, Duration::from_secs(180))?;
        Ok(server)
    }

    /// Wait until the server accepts connections over TCP, which the image's entrypoint opens only once its own
    /// set-up has finished; a container that stopped says why at once.
    fn wait_ready(&self, image: &str, within: Duration) -> Result<(), String> {
        let deadline = Instant::now() + within;
        loop {
            let probe = Command::new("docker")
                .args([
                    "exec",
                    &self.name,
                    "mysql",
                    DEFAULTS,
                    "--protocol=tcp",
                    "--host=127.0.0.1",
                    "--execute=select 1",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match probe.map(|s| s.code()) {
                Ok(Some(0)) => return Ok(()),
                // docker exec found no `mysql` program to run: no wait makes one appear (MariaDB 11 names it `mariadb`).
                Ok(Some(126 | 127)) => {
                    return Err(format!(
                        "the image {image} has no `mysql` client: migate runs MySQL's own images (`mysql:8.4`); \
                         MariaDB is not supported yet"
                    ));
                }
                _ => {}
            }
            if docker(&["inspect", "--format", "{{.State.Running}}", &self.name]).as_deref()
                == Ok("false")
            {
                let logs = Command::new("docker")
                    .args(["logs", "--tail", "5", &self.name])
                    .output()
                    .map(|o| String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned())
                    .unwrap_or_default();
                return Err(format!(
                    "the container from {image} exited at start:\n{}",
                    logs.trim()
                ));
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "the throwaway mysql did not accept connections within {} s",
                    within.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The project's commands' connection URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The server's own client, run in its container and connected to the `migate` database: SQL on standard input,
    /// or `--execute=...` after it.
    pub fn client(&self) -> String {
        format!(
            "docker exec -i {} mysql {DEFAULTS} --database={DATABASE}",
            self.name
        )
    }

    pub fn version(&self) -> Result<String, String> {
        self.mysql("select version()")
    }

    /// The schema of every database the project made.
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        snapshot(self)
    }

    /// Run `sql` (one statement or several) with the container's client; what it printed, trimmed.
    fn mysql(&self, sql: &str) -> Result<String, String> {
        let mut child = Command::new("docker")
            .args([
                "exec",
                "-i",
                &self.name,
                "mysql",
                DEFAULTS,
                // Unqualified names (a migrator's history query) are the project's, as `{url}` connects.
                &format!("--database={DATABASE}"),
                "--batch",
                "--raw",
                "--skip-column-names",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run docker (needed for a MySQL sandbox): {e}"))?;
        // Every session reads whole columns: GROUP_CONCAT stops at 1 kB by default.
        let input = format!("set session group_concat_max_len = 18446744073709551615;\n{sql}");
        let mut stdin = child.stdin.take();
        // Written from another thread, so a long result cannot fill the output pipe while the input still waits.
        let writer = std::thread::spawn(move || {
            stdin
                .as_mut()
                .map_or(Ok(()), |s| s.write_all(input.as_bytes()))
        });
        let out = child
            .wait_with_output()
            .map_err(|e| format!("docker exec mysql: {e}"))?;
        let written = writer.join();
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        if !matches!(written, Ok(Ok(()))) {
            return Err("docker exec mysql: the statements could not be sent".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The rows of each query, by name, in one round trip. Each query selects one JSON object per row as `j`.
    fn lists(&self, queries: &[(&str, String)]) -> Result<BTreeMap<String, Vec<Value>>, String> {
        let parts: Vec<String> = queries
            .iter()
            .map(|(name, query)| {
                format!(
                    "{}, (select coalesce(json_arrayagg(q.j), json_array()) from ({query}) q)",
                    literal(name)
                )
            })
            .collect();
        let text = self.mysql(&format!("select json_object({})", parts.join(", ")))?;
        let Value::Object(map) =
            serde_json::from_str(&text).map_err(|e| format!("catalog JSON: {e}"))?
        else {
            return Err("catalog JSON: expected an object".into());
        };
        Ok(map
            .into_iter()
            .map(|(k, v)| match v {
                Value::Array(rows) => (k, rows),
                _ => (k, Vec::new()),
            })
            .collect())
    }

    /// The rows of one query (selecting one JSON object per row as `j`).
    fn rows(&self, query: String) -> Result<Vec<Value>, String> {
        Ok(self
            .lists(&[("rows", query)])?
            .remove("rows")
            .unwrap_or_default())
    }

    /// Every base table of the project's databases, as (database, table).
    fn tables(&self) -> Result<Vec<(String, String)>, String> {
        Ok(self
            .rows(format!(
                "select json_object('ns', table_schema, 'name', table_name) as j from information_schema.tables \
                 where table_type = 'BASE TABLE' and table_schema not in {SYSTEM}"
            ))?
            .iter()
            .map(|r| (s(r, "ns").to_string(), s(r, "name").to_string()))
            .collect())
    }

    /// Every column of the project's base tables, by table, in table order.
    fn columns(&self) -> Result<BTreeMap<(String, String), Vec<String>>, String> {
        let mut rows = self.rows(format!(
            "select json_object('ns', c.table_schema, 'tbl', c.table_name, 'col', c.column_name, \
             'pos', c.ordinal_position) as j from information_schema.columns c \
             join information_schema.tables t on t.table_schema = c.table_schema and t.table_name = c.table_name \
             where t.table_type = 'BASE TABLE' and c.table_schema not in {SYSTEM}"
        ))?;
        rows.sort_by_key(|r| r["pos"].as_u64().unwrap_or(0));
        let mut by_table: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for r in &rows {
            by_table
                .entry((s(r, "ns").into(), s(r, "tbl").into()))
                .or_default()
                .push(s(r, "col").into());
        }
        Ok(by_table)
    }

    /// The project's databases.
    fn databases(&self) -> Result<Vec<String>, String> {
        Ok(self
            .rows(format!(
                "select json_object('ns', schema_name) as j from information_schema.schemata \
                 where schema_name not in {SYSTEM}"
            ))?
            .iter()
            .map(|r| s(r, "ns").to_string())
            .collect())
    }

    /// Every account on the server, as `'user'@'host'`.
    fn account_names(&self) -> Result<BTreeSet<String>, String> {
        Ok(self
            .rows(
                "select json_object('a', concat(quote(user), '@', quote(host))) as j from mysql.user".into(),
            )?
            .iter()
            .map(|r| s(r, "a").to_string())
            .collect())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        remove_container(&self.name);
    }
}

/// Remove the containers earlier runs left behind: labelled `migate=sandbox`, named `migate-<pid>-...` after a migate
/// process that no longer runs (a cancel while `docker run` created it, a kill). Another live run's are kept.
fn sweep_containers() {
    let Ok(names) = docker(&[
        "ps",
        "--all",
        "--filter",
        "label=migate=sandbox",
        "--format",
        "{{.Names}}",
    ]) else {
        return;
    };
    for name in names.lines().map(str::trim) {
        let Some(pid) = name
            .strip_prefix("migate-")
            .and_then(|rest| rest.split('-').next())
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if !alive(pid) {
            remove_container(name);
        }
    }
}

/// Whether process `pid` exists: only ESRCH says it is gone (another user's process refuses the signal, EPERM), and
/// no `kill` command is run, so a system without one cannot make a live run look dead.
fn alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|p| rustix::process::test_kill_process(p) != Err(rustix::io::Errno::SRCH))
}

/// Remove a container and its anonymous data volume (the official image declares one), running or not.
fn remove_container(name: &str) {
    let _ = Command::new("docker")
        .args(["rm", "--force", "--volumes", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// `docker` with `args`: its output, trimmed, or what it said on failing.
fn docker(args: &[&str]) -> Result<String, String> {
    let out = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run docker (needed for a MySQL sandbox): {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "docker {} failed: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Remove the container a killed run left in `dir` (the folder [`Server::container`] was given), if any.
pub fn stop_left_container(dir: &Path) {
    if let Ok(name) = std::fs::read_to_string(dir.join(CONTAINER)) {
        remove_container(name.trim());
    }
}

/// 32 hex digits from the OS's random source: safe inside a URL as it is.
fn random_hex() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl engine::Sandbox for Server {
    fn placeholders(&self) -> Vec<(&'static str, String)> {
        vec![("url", self.url.clone()), ("mysql", self.client())]
    }

    /// The server's default for new sessions (the official images load the named zones).
    fn set_time_zone(&self, zone: &str) -> Result<(), String> {
        self.mysql(&format!("set global time_zone = {}", literal(zone)))
            .map(drop)
    }

    fn open(&self, _history: &str) -> Result<Box<dyn engine::Database + '_>, String> {
        Ok(Box::new(Db(self)))
    }

    /// None to find by reading: the migrations run on the image's own version, and when that is not production's,
    /// [`engine::Database::target_gap`] says so.
    fn newer_syntax(&self, _sql: &str, target: &str) -> Result<Option<engine::Syntax>, String> {
        release(target).map(|_| None)
    }
}

/// The major and minor version in `target` (`8.0`, `8.4.3`); the minor is `None` when only a major is given.
fn release(target: &str) -> Result<(u32, Option<u32>), String> {
    let mut parts = target.trim().split('.');
    let number = |p: Option<&str>| p.and_then(|p| p.trim().parse::<u32>().ok());
    let major = number(parts.next()).ok_or_else(|| {
        format!("target_version `{target}` is not a MySQL version such as 8.0 or 8.4.3")
    })?;
    Ok((major, number(parts.next())))
}

struct Db<'a>(&'a Server);

impl engine::Database for Db<'_> {
    fn snapshot(&self) -> Result<Snapshot, String> {
        self.0.snapshot()
    }

    fn count_rows(&self, sql: &str) -> Result<usize, String> {
        let n = self.0.mysql(&format!("select count(*) from ({sql}) q"))?;
        n.trim().parse().map_err(|e| format!("count `{n}`: {e}"))
    }

    fn first_column(&self, sql: &str) -> Result<Vec<String>, String> {
        // `--batch` separates columns with a tab and writes NULL as the word.
        Ok(self
            .0
            .mysql(sql)?
            .lines()
            .filter_map(|l| l.split('\t').next())
            .filter(|v| !v.is_empty() && *v != "NULL")
            .map(String::from)
            .collect())
    }

    fn row_counts(&self) -> Result<BTreeMap<String, u64>, String> {
        let tables = self.0.tables()?;
        if tables.is_empty() {
            return Ok(BTreeMap::new());
        }
        let parts: Vec<String> = tables
            .iter()
            .map(|(ns, t)| {
                format!(
                    "select json_object('t', {}, 'n', (select count(*) from {}.{})) as j",
                    literal(&format!("{ns}.{t}")),
                    quoted(ns),
                    quoted(t)
                )
            })
            .collect();
        Ok(self
            .0
            .rows(parts.join(" union all "))?
            .iter()
            .map(|r| (s(r, "t").to_string(), r["n"].as_u64().unwrap_or(0)))
            .collect())
    }

    fn value_counts(&self) -> Result<BTreeMap<String, u64>, String> {
        let columns = self.0.columns()?;
        if columns.is_empty() {
            return Ok(BTreeMap::new());
        }
        // One query for every table: per table, a JSON object of column -> non-NULL count.
        let parts: Vec<String> = columns
            .iter()
            .map(|((ns, tbl), cols)| {
                let fields: Vec<String> = cols
                    .iter()
                    .map(|c| format!("{}, count({})", literal(c), quoted(c)))
                    .collect();
                format!(
                    "select json_object('ns', {}, 'tbl', {}, 'counts', json_object({})) as j from {}.{}",
                    literal(ns),
                    literal(tbl),
                    fields.join(", "),
                    quoted(ns),
                    quoted(tbl)
                )
            })
            .collect();
        let mut counts = BTreeMap::new();
        for r in self.0.rows(parts.join(" union all "))? {
            if let Some(cols) = r["counts"].as_object() {
                for (col, n) in cols {
                    counts.insert(
                        format!("{}.{}.{col}", s(&r, "ns"), s(&r, "tbl")),
                        n.as_u64().unwrap_or(0),
                    );
                }
            }
        }
        Ok(counts)
    }

    fn value_digests(&self) -> Result<BTreeMap<String, String>, String> {
        let columns = self.0.columns()?;
        if columns.is_empty() {
            return Ok(BTreeMap::new());
        }
        // Per column, its values' bytes sorted and hashed by the server; bytes, so a case-insensitive collation
        // cannot order two runs' equal-comparing values differently. SHA2, not MD5, which MySQL 26 removed.
        let parts: Vec<String> = columns
            .iter()
            .flat_map(|((ns, tbl), cols)| {
                cols.iter().map(move |c| {
                    format!(
                        "select json_object('k', {}, 'd', (select sha2(coalesce(group_concat(v order by v \
                         separator 0x1f), ''), 256) from (select cast({col} as binary) as v from {}.{} \
                         where {col} is not null) x)) as j",
                        literal(&format!("{ns}.{tbl}.{c}")),
                        quoted(ns),
                        quoted(tbl),
                        col = quoted(c)
                    )
                })
            })
            .collect();
        Ok(self
            .0
            .rows(parts.join(" union all "))?
            .iter()
            .map(|r| (s(r, "k").to_string(), s(r, "d").to_string()))
            .collect())
    }

    /// The server reads its own files: there is no separate reader to be older.
    fn newer_writer(&self) -> Option<String> {
        None
    }

    fn not_checked(&self) -> Vec<migate_core::Finding> {
        vec![migate_core::Finding::new(
            "MG801",
            migate_core::Severity::Note,
            "MySQL sandbox",
            "not checked on MySQL: lock waits and index builds that block writes (MG411, MG414), table rewrites \
             (MG412; MG206 and MG208 stay warnings), the binary log the migrations write (MG413), statements a \
             running app keeps prepared (MG814), and a migration ending its tool's transaction (MG807, MG808): MySQL \
             commits each DDL statement on its own, so a migration that fails partway stays partly applied",
        )]
    }

    fn quote(&self, ident: &str) -> String {
        quoted(ident)
    }

    fn target_gap(&self, target: &str) -> Result<Option<migate_core::Finding>, String> {
        let (major, minor) = release(target)?;
        let running = self.0.version()?;
        let (run_major, run_minor) = release(&running)?;
        if major == run_major && minor.is_none_or(|m| Some(m) == run_minor) {
            return Ok(None);
        }
        Ok(Some(migate_core::Finding::new(
            "MG806",
            migate_core::Severity::Warning,
            "sandbox",
            format!(
                "the migrations ran on MySQL {running}, production runs MySQL {target}: set `image = \
                 \"mysql:{target}\"` under [sandbox] so they run on production's version"
            ),
        )))
    }

    fn probe_trigger(&self, _table: &str, _trigger: &str) -> Result<engine::TriggerProbe, String> {
        Ok(engine::TriggerProbe::Unknown(
            "not built for MySQL yet".into(),
        ))
    }

    /// MySQL has no sequences, and InnoDB moves an AUTO_INCREMENT set below a column's values past them.
    fn sequences_behind(&self) -> Result<Vec<engine::SequenceBehind>, String> {
        Ok(Vec::new())
    }

    /// Not built for MySQL: the sandbox reports rewrites as not checked.
    fn table_storage(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }

    /// Not built for MySQL (its binary log): the sandbox reports it as not checked.
    fn wal_position(&self) -> Result<Option<u64>, String> {
        Ok(None)
    }

    fn table_bytes(&self) -> Result<Option<u64>, String> {
        Ok(None)
    }

    /// MySQL has no publications: its replication sends every statement, the schema's own included.
    fn replication(&self) -> Result<Vec<engine::Replication>, String> {
        Ok(Vec::new())
    }

    /// None needed: MySQL refuses to drop a referenced table while foreign keys are checked, and with them off the
    /// children keep their rows.
    fn table_identities(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }

    /// None needed: the migrations run on the image's own version.
    fn schema_sql(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }

    fn unmodelled(&self) -> Result<BTreeMap<String, String>, String> {
        let queries = [
            (
                "events",
                format!(
                    "select json_object('k', concat('event ', event_schema, '.', event_name), 'd', \
                     concat_ws(' ', status, event_type, execute_at, interval_value, interval_field, starts, ends, \
                     on_completion, event_definition)) as j from information_schema.events \
                     where event_schema not in {SYSTEM}"
                ),
            ),
            (
                // An engine other than InnoDB (no transactions, no foreign keys) or options such as partitioning.
                "options",
                format!(
                    "select json_object('k', concat('table options ', table_schema, '.', table_name), 'd', \
                     concat_ws(' ', concat('ENGINE=', engine), nullif(create_options, ''))) as j \
                     from information_schema.tables where table_type = 'BASE TABLE' \
                     and table_schema not in {SYSTEM} and (engine <> 'InnoDB' or create_options <> '')"
                ),
            ),
            (
                "partitions",
                format!(
                    "select json_object('k', concat('partitioning ', table_schema, '.', table_name), 'd', \
                     group_concat(concat_ws(' ', partition_method, partition_expression, partition_name, \
                     partition_description, subpartition_method, subpartition_expression, subpartition_name) \
                     order by partition_ordinal_position, subpartition_ordinal_position separator '; ')) as j \
                     from information_schema.partitions where partition_name is not null \
                     and table_schema not in {SYSTEM} group by table_schema, table_name"
                ),
            ),
            (
                // The optimizer ignores an invisible index: to the running app's queries, it is gone.
                "invisible",
                format!(
                    "select distinct json_object('k', concat('invisible index ', table_schema, '.', table_name, \
                     '.', index_name), 'd', 'INVISIBLE') as j from information_schema.statistics \
                     where is_visible = 'NO' and table_schema not in {SYSTEM}"
                ),
            ),
            (
                // With a default, ON UPDATE is part of the column's default; without one, it is listed here.
                "on_update",
                format!(
                    "select json_object('k', concat('on update ', table_schema, '.', table_name, '.', \
                     column_name), 'd', extra) as j from information_schema.columns \
                     where column_default is null and extra like '%on update%' and table_schema not in {SYSTEM}"
                ),
            ),
            (
                "databases",
                format!(
                    "select json_object('k', concat('database options ', schema_name), 'd', concat_ws(' ', \
                     default_character_set_name, default_collation_name, default_encryption)) as j \
                     from information_schema.schemata where schema_name not in {SYSTEM}"
                ),
            ),
        ];
        let mut out = BTreeMap::new();
        for rows in self.0.lists(&queries)?.into_values() {
            for r in rows {
                out.insert(s(&r, "k").to_string(), s(&r, "d").to_string());
            }
        }
        Ok(out)
    }

    /// The privileges accounts hold on the project's databases, tables and columns, each table's counting what the
    /// account holds on its database and on every database. shortcut: privileges an account holds through a role are
    /// listed under the role, and routines' grants are not read; read them if a migration revokes either.
    fn privileges(&self) -> Result<BTreeSet<migate_core::privilege::Privilege>, String> {
        // The accounts the server runs itself, and root, which the sandbox's commands connect as.
        let own = "grantee not in ('''root''@''%''', '''root''@''localhost''', '''mysql.sys''@''localhost''', \
                   '''mysql.session''@''localhost''', '''mysql.infoschema''@''localhost''')";
        let table_level = "('SELECT', 'INSERT', 'UPDATE', 'DELETE', 'CREATE', 'DROP', 'REFERENCES', 'INDEX', \
                           'ALTER', 'CREATE VIEW', 'SHOW VIEW', 'TRIGGER')";
        let grants = "select grantee, table_schema as s, table_name as t, privilege_type as p, is_grantable as g \
             from information_schema.table_privileges \
             union all select grantee, table_schema, null, privilege_type, is_grantable \
             from information_schema.schema_privileges \
             union all select grantee, null, null, privilege_type, is_grantable from information_schema.user_privileges";
        let queries = [
            (
                "tables",
                format!(
                    "select json_object('kind', 'table', 'object', concat(t.table_schema, '.', t.table_name), \
                     'grantee', g.grantee, 'privilege', g.p, 'grantable', g.g) as j \
                     from information_schema.tables t join ({grants}) g \
                     on (g.s is null or g.s = t.table_schema) and (g.t is null or g.t = t.table_name) \
                     where t.table_schema not in {SYSTEM} and g.p in {table_level} and {own}"
                ),
            ),
            (
                "databases",
                format!(
                    "select json_object('kind', 'schema', 'object', d.schema_name, 'grantee', g.grantee, \
                     'privilege', g.p, 'grantable', g.g) as j from information_schema.schemata d \
                     join ({grants}) g on g.t is null and (g.s is null or g.s = d.schema_name) \
                     where d.schema_name not in {SYSTEM} and g.p in {table_level} and {own}"
                ),
            ),
            (
                "columns",
                format!(
                    "select json_object('kind', 'column', 'object', concat(table_schema, '.', table_name, '.', \
                     column_name), 'grantee', grantee, 'privilege', privilege_type, 'grantable', is_grantable) as j \
                     from information_schema.column_privileges where table_schema not in {SYSTEM} and {own}"
                ),
            ),
            (
                // One row per object to say it exists: an object only root holds rights on has no other.
                "objects",
                format!(
                    "select json_object('kind', 'table', 'object', concat(table_schema, '.', table_name), \
                     'grantee', '', 'privilege', '', 'grantable', 'NO') as j from information_schema.tables \
                     where table_schema not in {SYSTEM} union all \
                     select json_object('kind', 'schema', 'object', schema_name, 'grantee', '', 'privilege', '', \
                     'grantable', 'NO') from information_schema.schemata where schema_name not in {SYSTEM}"
                ),
            ),
        ];
        let mut out = BTreeSet::new();
        for rows in self.0.lists(&queries)?.into_values() {
            for r in rows {
                let privilege = |p: String| migate_core::privilege::Privilege {
                    kind: s(&r, "kind").into(),
                    object: s(&r, "object").into(),
                    grantee: s(&r, "grantee").into(),
                    privilege: p,
                };
                out.insert(privilege(s(&r, "privilege").into()));
                if s(&r, "grantable") == "YES" {
                    out.insert(privilege(format!(
                        "{}{}",
                        s(&r, "privilege"),
                        migate_core::privilege::GRANT_OPTION
                    )));
                }
            }
        }
        Ok(out)
    }

    /// Not built for MySQL: the sandbox reports lock waits as not checked.
    fn watch_locks(&self) -> Result<(), String> {
        Ok(())
    }

    fn locks_taken(&self) -> Result<Vec<migate_core::lock::Lock>, String> {
        Ok(Vec::new())
    }

    fn drop_all_but(&self, keep: &str) -> Result<(), String> {
        let kept: BTreeSet<String> = keep
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let objects = self.0.rows(format!(
            "select json_object('ns', table_schema, 'name', table_name, 'type', table_type) as j \
             from information_schema.tables where table_schema not in {SYSTEM}"
        ))?;
        let drops: Vec<String> = objects
            .iter()
            .filter(|o| !kept.contains(&s(o, "name").to_ascii_lowercase()))
            .map(|o| {
                format!(
                    "drop {} if exists {}.{};",
                    if s(o, "type") == "VIEW" {
                        "view"
                    } else {
                        "table"
                    },
                    quoted(s(o, "ns")),
                    quoted(s(o, "name"))
                )
            })
            .collect();
        if drops.is_empty() {
            return Ok(());
        }
        self.0
            .mysql(&format!("set foreign_key_checks = 0; {}", drops.concat()))
            .map(drop)
    }

    /// A dump of every database the project made, kept in the container, and the server's accounts then.
    fn set_aside(&self) -> Result<(), String> {
        let databases = self.0.databases()?;
        let mut args = vec![
            "exec".to_string(),
            self.0.name.clone(),
            "sh".into(),
            "-c".into(),
            format!(
                "mysqldump {DEFAULTS} --single-transaction --routines --triggers --events --set-gtid-purged=OFF \
                 --databases \"$@\" > {ASIDE}"
            ),
            "sh".into(),
        ];
        args.extend(databases);
        docker(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
        let accounts = self.0.account_names()?;
        // Grants belong to the server, so neither the dump nor dropping the databases undoes a migration's GRANT,
        // REVOKE or DROP USER: keep what rebuilds each account (the password hash in hex, so it reads back as written).
        let mut rebuild = Vec::new();
        for account in accounts
            .iter()
            .filter(|a| !SERVER_ACCOUNTS.contains(&a.as_str()))
        {
            let create = self.0.mysql(&format!(
                "set print_identified_with_as_hex = on; show create user {account};"
            ))?;
            let grants = self.0.mysql(&format!("show grants for {account};"))?;
            rebuild.push(format!("drop user if exists {account};"));
            rebuild.extend(
                create
                    .lines()
                    .chain(grants.lines())
                    .map(|l| format!("{l};")),
            );
        }
        *self.0.accounts.borrow_mut() = Some((accounts, rebuild));
        Ok(())
    }

    fn put_back(&self) -> Result<(), String> {
        let Some((accounts, rebuild)) = self.0.accounts.borrow().clone() else {
            return Err("nothing was set aside".into());
        };
        // Accounts belong to the server, not a database, so the dump brings none back: drop those made since it was
        // taken, or migrating again fails on CREATE USER.
        let mut sql: Vec<String> = self
            .0
            .account_names()?
            .difference(&accounts)
            .map(|a| format!("drop user if exists {a};"))
            .collect();
        sql.extend(
            self.0
                .databases()?
                .iter()
                .map(|d| format!("drop database {};", quoted(d))),
        );
        self.0.mysql(&sql.concat())?;
        docker(&[
            "exec",
            &self.0.name,
            "sh",
            "-c",
            &format!("mysql {DEFAULTS} < {ASIDE}"),
        ])?;
        // After the dump: a grant on a table needs the table.
        if !rebuild.is_empty() {
            self.0.mysql(&rebuild.concat())?;
        }
        Ok(())
    }
}

/// The accounts the server runs itself, and root, which the sandbox's commands connect as: never rebuilt.
const SERVER_ACCOUNTS: [&str; 5] = [
    "'root'@'%'",
    "'root'@'localhost'",
    "'mysql.sys'@'localhost'",
    "'mysql.session'@'localhost'",
    "'mysql.infoschema'@'localhost'",
];

/// A SQL string literal (MySQL reads a backslash in one as an escape).
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
}

fn quoted(ident: &str) -> String {
    format!("`{}`", ident.replace('`', "``"))
}

fn s<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn opt(row: &Value, key: &str) -> Option<String> {
    row[key].as_str().map(str::to_string)
}

fn number(row: &Value, key: &str) -> Option<u32> {
    row[key].as_u64().and_then(|n| u32::try_from(n).ok())
}

/// The schema of every database the project made, from `information_schema`, in one round trip.
pub fn snapshot(server: &Server) -> Result<Snapshot, String> {
    let queries = [
        (
            "namespaces",
            format!(
                "select json_object('ns', schema_name) as j from information_schema.schemata \
                 where schema_name not in {SYSTEM}"
            ),
        ),
        (
            "tables",
            format!(
                "select json_object('ns', table_schema, 'name', table_name) as j from information_schema.tables \
                 where table_type = 'BASE TABLE' and table_schema not in {SYSTEM}"
            ),
        ),
        (
            "columns",
            format!(
                "select json_object('ns', c.table_schema, 'tbl', c.table_name, 'name', c.column_name, \
                 'pos', c.ordinal_position, 'default', c.column_default, 'nullable', c.is_nullable, \
                 'type', c.data_type, 'raw', c.column_type, 'len', c.character_maximum_length, \
                 'prec', c.numeric_precision, 'scale', c.numeric_scale, 'collation', c.collation_name, \
                 'extra', c.extra, 'gen', c.generation_expression) as j from information_schema.columns c \
                 join information_schema.tables t on t.table_schema = c.table_schema and t.table_name = c.table_name \
                 where t.table_type = 'BASE TABLE' and c.table_schema not in {SYSTEM}"
            ),
        ),
        (
            // Keys and indexes alike: in MySQL a UNIQUE constraint is a unique index.
            "keys",
            format!(
                "select json_object('ns', table_schema, 'tbl', table_name, 'name', index_name, \
                 'non_unique', non_unique, 'seq', seq_in_index, 'col', column_name, 'expr', expression, \
                 'sub', sub_part, 'order', collation, 'method', index_type) as j from information_schema.statistics \
                 where table_schema not in {SYSTEM}"
            ),
        ),
        (
            "checks",
            format!(
                "select json_object('ns', t.table_schema, 'tbl', t.table_name, 'name', t.constraint_name, \
                 'clause', c.check_clause, 'enforced', t.enforced) as j from information_schema.table_constraints t \
                 join information_schema.check_constraints c on c.constraint_schema = t.constraint_schema \
                 and c.constraint_name = t.constraint_name \
                 where t.constraint_type = 'CHECK' and t.table_schema not in {SYSTEM}"
            ),
        ),
        (
            "foreign_keys",
            format!(
                "select json_object('ns', constraint_schema, 'tbl', table_name, 'name', constraint_name, \
                 'on_delete', delete_rule, 'on_update', update_rule) as j \
                 from information_schema.referential_constraints where constraint_schema not in {SYSTEM}"
            ),
        ),
        (
            "foreign_key_parts",
            format!(
                "select json_object('ns', table_schema, 'tbl', table_name, 'name', constraint_name, \
                 'col', column_name, 'pos', ordinal_position, 'ref_ns', referenced_table_schema, \
                 'ref_tbl', referenced_table_name, 'ref_col', referenced_column_name) as j \
                 from information_schema.key_column_usage \
                 where referenced_table_name is not null and table_schema not in {SYSTEM}"
            ),
        ),
        (
            "views",
            format!(
                "select json_object('ns', table_schema, 'name', table_name, 'def', view_definition, \
                 'check', check_option, 'security', security_type) as j from information_schema.views \
                 where table_schema not in {SYSTEM}"
            ),
        ),
        (
            "triggers",
            format!(
                "select json_object('ns', trigger_schema, 'tbl', event_object_table, 'name', trigger_name, \
                 'timing', action_timing, 'event', event_manipulation, 'stmt', action_statement) as j \
                 from information_schema.triggers where trigger_schema not in {SYSTEM}"
            ),
        ),
        (
            "routines",
            format!(
                "select json_object('ns', routine_schema, 'name', routine_name, 'type', routine_type, \
                 'returns', dtd_identifier, 'security', security_type, 'digest', sha2(concat_ws(char(31), \
                 routine_definition, is_deterministic, sql_data_access, sql_mode), 256)) as j \
                 from information_schema.routines where routine_schema not in {SYSTEM}"
            ),
        ),
        (
            "parameters",
            format!(
                "select json_object('ns', specific_schema, 'name', specific_name, 'pos', ordinal_position, \
                 'mode', parameter_mode, 'param', parameter_name, 'type', dtd_identifier) as j \
                 from information_schema.parameters where ordinal_position > 0 and specific_schema not in {SYSTEM}"
            ),
        ),
        ("version", "select json_object('v', version()) as j".into()),
    ];
    let mut lists = server.lists(&queries)?;
    let mut take = |name: &str| lists.remove(name).unwrap_or_default();
    let mut objects = Vec::new();
    let top = |ns: &str, name: &str, detail| Object {
        namespace: ns.into(),
        name: name.into(),
        parent: None,
        detail,
    };
    let on = |ns: &str, table: &str, name: &str, detail| Object {
        namespace: ns.into(),
        name: name.into(),
        parent: Some(table.into()),
        detail,
    };

    for r in take("namespaces") {
        objects.push(top(s(&r, "ns"), s(&r, "ns"), Detail::Namespace {}));
    }
    for r in take("tables") {
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::Table {
                strict: false,
                without_rowid: false,
                unlogged: false,
            },
        ));
    }

    for r in take("columns") {
        let extra = s(&r, "extra").to_ascii_lowercase();
        let generated = extra.contains("generated") && !s(&r, "gen").is_empty();
        let default = opt(&r, "default").filter(|_| !generated).map(|d| {
            // A literal is rendered bare (`a` for 'a'); an expression is flagged DEFAULT_GENERATED.
            let d = if extra.contains("default_generated") {
                d
            } else {
                literal(&d)
            };
            match extra.split_once("on update ") {
                Some((_, on)) => format!("{d} ON UPDATE {}", on.trim().to_ascii_uppercase()),
                None => d,
            }
        });
        let (ns, tbl, name) = (s(&r, "ns"), s(&r, "tbl"), s(&r, "name"));
        if matches!(s(&r, "type"), "enum" | "set") {
            // An ENUM's (or SET's) values belong to its column: an enum named after it.
            objects.push(top(
                ns,
                &format!("{tbl}.{name}"),
                Detail::Enum {
                    values: enum_values(s(&r, "raw")),
                },
            ));
        }
        objects.push(on(
            ns,
            tbl,
            name,
            Detail::Column(Column {
                ordinal: number(&r, "pos").unwrap_or(1).saturating_sub(1),
                data_type: data_type(&r),
                nullable: s(&r, "nullable") == "YES",
                default,
                generated: generated.then(|| Generated {
                    expression: s(&r, "gen").into(),
                    stored: extra.contains("stored"),
                }),
                identity: extra.contains("auto_increment"),
                identity_always: false,
                collation: opt(&r, "collation"),
            }),
        ));
    }

    let mut keys: BTreeMap<(String, String, String), Vec<Value>> = BTreeMap::new();
    for r in take("keys") {
        keys.entry((
            s(&r, "ns").into(),
            s(&r, "tbl").into(),
            s(&r, "name").into(),
        ))
        .or_default()
        .push(r);
    }
    for ((ns, tbl, name), mut parts) in keys {
        parts.sort_by_key(|p| p["seq"].as_u64().unwrap_or(0));
        let unique = parts
            .first()
            .is_some_and(|p| p["non_unique"].as_u64() == Some(0));
        let index_parts: Vec<IndexPart> = parts
            .iter()
            .map(|p| {
                let descending = s(p, "order") == "D";
                match (opt(p, "expr"), number(p, "sub")) {
                    (Some(sql), _) => IndexPart::Expression { sql, descending },
                    // A prefix of the column: only its first characters are indexed (and kept unique).
                    (None, Some(n)) => IndexPart::Expression {
                        sql: format!("{}({n})", quoted(s(p, "col"))),
                        descending,
                    },
                    (None, None) => IndexPart::Column {
                        name: s(p, "col").into(),
                        descending,
                    },
                }
            })
            .collect();
        let plain: Option<Vec<String>> = index_parts
            .iter()
            .map(|p| match p {
                IndexPart::Column {
                    name,
                    descending: false,
                } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let method = parts.first().map(|p| s(p, "method").to_ascii_lowercase());
        let detail = match plain {
            Some(columns) if name == "PRIMARY" => Detail::PrimaryKey { columns },
            Some(columns) if unique => Detail::Unique {
                columns,
                nulls_not_distinct: false,
            },
            _ => Detail::Index(Index {
                unique,
                parts: index_parts,
                predicate: None,
                method,
                nulls_not_distinct: false,
            }),
        };
        objects.push(on(&ns, &tbl, &name, detail));
    }

    // A NOT ENFORCED check refuses no write at all, so it is no constraint: left out, enforcing it later reads as the
    // check added (MG301), which is when writes start to be refused. Unlike PostgreSQL's NOT VALID, which checks them.
    for r in take("checks")
        .into_iter()
        .filter(|r| s(r, "enforced") != "NO")
    {
        objects.push(on(
            s(&r, "ns"),
            s(&r, "tbl"),
            s(&r, "name"),
            Detail::Check {
                expression: s(&r, "clause").into(),
                validated: true,
            },
        ));
    }

    let mut fk_parts: BTreeMap<(String, String, String), Vec<Value>> = BTreeMap::new();
    for r in take("foreign_key_parts") {
        fk_parts
            .entry((
                s(&r, "ns").into(),
                s(&r, "tbl").into(),
                s(&r, "name").into(),
            ))
            .or_default()
            .push(r);
    }
    for r in take("foreign_keys") {
        let key = (
            s(&r, "ns").to_string(),
            s(&r, "tbl").to_string(),
            s(&r, "name").to_string(),
        );
        let mut parts = fk_parts.remove(&key).unwrap_or_default();
        parts.sort_by_key(|p| p["pos"].as_u64().unwrap_or(0));
        let first = parts.first().cloned().unwrap_or_default();
        objects.push(on(
            &key.0,
            &key.1,
            &key.2,
            Detail::ForeignKey(ForeignKey {
                columns: parts.iter().map(|p| s(p, "col").to_string()).collect(),
                ref_namespace: s(&first, "ref_ns").into(),
                ref_table: s(&first, "ref_tbl").into(),
                ref_columns: parts.iter().map(|p| s(p, "ref_col").to_string()).collect(),
                on_delete: s(&r, "on_delete").into(),
                on_update: s(&r, "on_update").into(),
                deferrable: false,
                initially_deferred: false,
                validated: true,
                match_full: false,
            }),
        ));
    }

    for r in take("views") {
        let mut definition = s(&r, "def").trim().to_string();
        if !matches!(s(&r, "check"), "" | "NONE") {
            definition.push_str(&format!(" WITH {} CHECK OPTION", s(&r, "check")));
        }
        if s(&r, "security") == "INVOKER" {
            definition.push_str(" -- SQL SECURITY INVOKER");
        }
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::View {
                definition,
                materialized: false,
            },
        ));
    }

    for r in take("triggers") {
        let (timing, event) = (s(&r, "timing"), s(&r, "event"));
        objects.push(on(
            s(&r, "ns"),
            s(&r, "tbl"),
            s(&r, "name"),
            Detail::Trigger {
                timing: timing.into(),
                events: vec![event.into()],
                definition: format!(
                    "{timing} {event} ON {} FOR EACH ROW {}",
                    s(&r, "tbl"),
                    s(&r, "stmt")
                ),
                function_sha256: String::new(),
            },
        ));
    }

    let mut params: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for r in take("parameters") {
        params
            .entry((s(&r, "ns").into(), s(&r, "name").into()))
            .or_default()
            .push(r);
    }
    for r in take("routines") {
        let (ns, name) = (s(&r, "ns"), s(&r, "name"));
        let procedure = s(&r, "type") == "PROCEDURE";
        let mut list = params
            .remove(&(ns.to_string(), name.to_string()))
            .unwrap_or_default();
        list.sort_by_key(|p| p["pos"].as_u64().unwrap_or(0));
        let arguments: Vec<&str> = list.iter().map(|p| s(p, "type")).collect();
        let signature: Vec<String> = list
            .iter()
            .map(|p| {
                let named = format!("{} {}", s(p, "param"), s(p, "type"));
                if procedure {
                    format!("{} {named}", s(p, "mode"))
                } else {
                    named
                }
            })
            .collect();
        // No overloading in MySQL: a routine is its name, and new arguments are a change to it (MG505).
        objects.push(top(
            ns,
            name,
            Detail::Routine {
                arguments: arguments.join(", "),
                definition_sha256: s(&r, "digest").into(),
                signature: signature.join(", "),
                returns: if procedure {
                    String::new()
                } else {
                    s(&r, "returns").into()
                },
                security_definer: s(&r, "security") == "DEFINER",
            },
        ));
    }

    let version = take("version")
        .first()
        .map(|r| s(r, "v").to_string())
        .filter(|v| !v.is_empty());
    Snapshot::new(
        "mysql",
        version,
        CAPABILITIES.into_iter().collect(),
        objects,
    )
    .map_err(|e| e.0)
}

/// A column's type: the engine's own rendering (`varchar(200)`, `int unsigned`), a family the rules compare, and the
/// size limits MySQL enforces.
fn data_type(r: &Value) -> DataType {
    let family = match s(r, "type") {
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => TypeFamily::Integer,
        "decimal" => TypeFamily::Decimal,
        "float" | "double" => TypeFamily::Float,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => TypeFamily::Text,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
            TypeFamily::Binary
        }
        "date" => TypeFamily::Date,
        "time" => TypeFamily::Time,
        "datetime" | "timestamp" => TypeFamily::Timestamp,
        "json" => TypeFamily::Json,
        "enum" => TypeFamily::Enum,
        _ => TypeFamily::Other,
    };
    let (length, precision, scale) = match family {
        TypeFamily::Text | TypeFamily::Binary => (number(r, "len"), None, None),
        TypeFamily::Decimal => (None, number(r, "prec"), number(r, "scale")),
        _ => (None, None, None),
    };
    DataType {
        raw: s(r, "raw").into(),
        family,
        length,
        precision,
        scale,
    }
}

/// The values of an `enum('a','it''s')` or `set(...)` column type, unquoted.
fn enum_values(raw: &str) -> Vec<String> {
    let body = raw
        .find('(')
        .map_or("", |i| raw[i + 1..].trim_end().trim_end_matches(')'));
    let (mut values, mut current, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (false, '\'') => quoted = true,
            (false, ',') => values.push(std::mem::take(&mut current)),
            (false, _) => {}
            (true, '\'') if chars.peek() == Some(&'\'') => {
                chars.next();
                current.push('\'');
            }
            (true, '\'') => quoted = false,
            (true, '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (true, _) => current.push(c),
        }
    }
    if !body.trim().is_empty() {
        values.push(current);
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_values_are_unquoted_whatever_they_hold() {
        assert_eq!(
            enum_values(r"enum('it''s','b,c','x\\y','')"),
            ["it's", "b,c", r"x\y", ""]
        );
        assert_eq!(enum_values("set('p','q')"), ["p", "q"]);
        assert!(enum_values("enum()").is_empty());
    }

    #[test]
    fn literals_escape_quotes_and_backslashes() {
        assert_eq!(literal(r"it's a \ b"), r"'it''s a \\ b'");
        assert_eq!(quoted("a`b"), "`a``b`");
    }

    #[test]
    fn versions_read_as_major_and_minor() {
        assert_eq!(release("8.4.13"), Ok((8, Some(4))));
        assert_eq!(release("8"), Ok((8, None)));
        assert!(release("eight").is_err());
    }
}
