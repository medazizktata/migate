//! migate's PostgreSQL engine, behind the engine port: a throwaway local server per run, and a reader that turns the
//! catalog into the canonical [`Snapshot`].
//!
//! The server is the machine's own Postgres (`initdb`, then `postgres` started as a child in its own process group, so
//! an interrupted run can stop it). The reader talks to it through `psql`, which ships with those programs, asking for
//! JSON: one catalog query per object kind (`docs/research/architecture.md` section 4).

use rustix::process::Signal;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use migate_core::engine;
use migate_core::engine::category::{
    INCLUDE_INDEX, PARTITION, POLICY, ROW_LEVEL_SECURITY, VIEW_INDEX,
};
use migate_core::schema::{
    Column, DataType, Detail, ForeignKey, Generated, Index, IndexPart, Kind, Object, Snapshot,
    TypeFamily,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Postgres has every kind the model knows.
pub const CAPABILITIES: [Kind; 13] = [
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
    Kind::Sequence,
];

const DATABASE: &str = "migate";
/// The throwaway server's superuser: `postgres`, as in a default install, Supabase and most managed services, since
/// real migrations name it (`GRANT ... TO postgres`, `ALTER DEFAULT PRIVILEGES FOR ROLE postgres`).
const USER: &str = "postgres";

/// The file in a run's folder that names its container, written before the container exists.
const CONTAINER: &str = "container";

/// The file in a run's folder that holds an external copy's `destroy` command and URL, written once the copy exists,
/// so a run stopped from then on still removes the copy (`stop_left_server`).
const EXTERNAL: &str = "external";

/// The commands that manage a database migate did not make (a copy of production for a rehearsal), each run by `sh`
/// with `MIGATE_URL` set to the copy's URL. Without `set_aside` and `put_back`, migate copies the database itself,
/// which needs a superuser's URL.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    pub set_aside: Option<String>,
    pub put_back: Option<String>,
    pub destroy: Option<String>,
    /// Where the commands run: the project's root, as its `copy` command did, so relative paths mean the same.
    pub root: PathBuf,
}

/// A throwaway Postgres: a fresh cluster in `dir`, or a container from an image, served on a free local port until
/// dropped.
#[derive(Debug)]
pub struct Server {
    bin: PathBuf,
    /// migate's own connection, as a superuser.
    url: String,
    /// The project's commands' connection (`{url}`): the same, except in an image whose `postgres` is not a superuser.
    project_url: String,
    process: Process,
    /// `pg_stat_statements` is loaded, so the statements the old version's tests run can be recorded.
    records: bool,
}

#[derive(Debug)]
enum Process {
    Local(Child),
    /// The container's name.
    Container(String),
    /// A database someone else made, managed through these commands; the flag says `destroy` has run.
    External(Hooks, std::sync::atomic::AtomicBool),
}

impl Server {
    /// `initdb` a cluster under `dir`, start it, create the `migate` database. The server process is started by
    /// `spawn`, so the caller can start and record it in one step that an interrupt's clean-up cannot fall between.
    /// `target` is production's version (`target_version`): its major's installed server is used when there is one.
    /// `install_dirs` are where package managers put the server programs, as patterns such as
    /// `/opt/homebrew/opt/postgresql@{major}/bin`. `settings` (name, value) apply to every session, as production's
    /// settings on a role or a connection do.
    pub fn start(
        dir: &Path,
        target: Option<&str>,
        install_dirs: &[String],
        settings: &BTreeMap<String, String>,
        spawn: &mut dyn FnMut(&mut Command) -> std::io::Result<Child>,
    ) -> Result<Server, String> {
        Self::start_on(dir, target, install_dirs, settings, spawn, &mut free_port)
    }

    /// [`Server::start`] on the ports `next_port` gives. `spawn` runs again when a port was taken before the server
    /// bound it, after the server it started has exited.
    fn start_on(
        dir: &Path,
        target: Option<&str>,
        install_dirs: &[String],
        settings: &BTreeMap<String, String>,
        spawn: &mut dyn FnMut(&mut Command) -> std::io::Result<Child>,
        next_port: &mut dyn FnMut() -> Result<u16, String>,
    ) -> Result<Server, String> {
        let bin = bindir(target.map(major).transpose()?, install_dirs)?;
        let data = dir.join("pgdata");
        // The server listens on 127.0.0.1, where any local user can connect, so the superuser has a password only
        // this run knows.
        let password = random_password()?;
        let pwfile = dir.join("pwfile");
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&pwfile)
                .and_then(|mut f| f.write_all(password.as_bytes()))
                .map_err(|e| format!("{}: {e}", pwfile.display()))?;
        }
        let out = Command::new(bin.join("initdb"))
            .env_clear()
            .env("LC_ALL", "C")
            .args([
                "-D",
                &data.to_string_lossy(),
                "-U",
                USER,
                "--auth=scram-sha-256",
                &format!("--pwfile={}", pwfile.display()),
                "-E",
                "UTF8",
                "--no-locale",
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run initdb: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "initdb failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        // The statements the old version's tests run are recorded (MG814) where the extension is installed, unless the
        // project names its own preloaded libraries.
        let records = !settings.contains_key("shared_preload_libraries")
            && bin.parent().is_some_and(|prefix| {
                ["lib/postgresql", "lib"].iter().any(|lib| {
                    ["so", "dylib"].iter().any(|ext| {
                        prefix
                            .join(lib)
                            .join(format!("pg_stat_statements.{ext}"))
                            .is_file()
                    })
                })
            });
        let log_path = dir.join("postgres.log");
        let mut tries = 0;
        let (server, admin) = loop {
            let port = next_port()?;
            let log = std::fs::File::create(&log_path)
                .map_err(|e| format!("{}: {e}", log_path.display()))?;
            let mut command = Command::new(bin.join("postgres"));
            command
                .env_clear()
                // macOS refuses to start a postmaster with no locale set ("became multithreaded during startup").
                .env("LC_ALL", "C")
                .args(["-D", &data.to_string_lossy(), "-p", &port.to_string()])
                // TCP only: a Unix socket under the run's folder can pass the OS path limit (about 103 bytes on macOS)
                // when TMPDIR is long, and then the server never starts.
                .args(["-c", "unix_socket_directories="])
                // Throwaway data: durability settings only cost time.
                .args([
                    "-c",
                    "listen_addresses=127.0.0.1",
                    "-c",
                    "fsync=off",
                    "-c",
                    "synchronous_commit=off",
                ])
                .args(["-c", "full_page_writes=off"])
                .args(if records {
                    vec!["-c", "shared_preload_libraries=pg_stat_statements"]
                } else {
                    vec![]
                })
                .args(
                    settings
                        .iter()
                        .flat_map(|(k, v)| ["-c".to_string(), format!("{k}={v}")]),
                )
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log);
            let child = spawn(&mut command).map_err(|e| format!("cannot start postgres: {e}"))?;
            let admin = format!("postgresql://{USER}:{password}@127.0.0.1:{port}/postgres");
            let url = format!("postgresql://{USER}:{password}@127.0.0.1:{port}/{DATABASE}");
            let mut server = Server {
                project_url: url.clone(),
                url,
                bin: bin.clone(),
                process: Process::Local(child),
                records,
            };
            let exited = |p: &mut Process| {
                let Process::Local(child) = p else {
                    return None;
                };
                let status = child.try_wait().ok()??;
                let log = std::fs::read_to_string(&log_path).unwrap_or_default();
                let tail: Vec<&str> = log.lines().rev().take(5).collect();
                Some(format!(
                    "the throwaway postgres exited at start ({status}):\n{}",
                    tail.into_iter().rev().collect::<Vec<_>>().join("\n")
                ))
            };
            match server.wait_ready(&admin, Duration::from_secs(30), exited) {
                Ok(()) => break (server, admin),
                // The port is free only until postgres binds it: another process (often an outgoing connection's local
                // port) can take it first, and the server exits at once. Another port then.
                Err(_)
                    if tries < 3
                        && std::fs::read_to_string(&log_path)
                            .is_ok_and(|l| l.contains("Address already in use")) =>
                {
                    tries += 1
                }
                Err(e) => return Err(e),
            }
        };
        psql(&server.bin, &admin, &format!("create database {DATABASE}"))?;
        Ok(server)
    }

    /// A throwaway server from `image`, through the `docker` command (podman, Colima and OrbStack provide one), on a
    /// free local port until dropped. The image's own configuration is kept, so its preloaded extensions load; the
    /// `settings` apply to its database instead (`ALTER DATABASE ... SET`). migate reads as the image's superuser
    /// (`POSTGRES_USER`); the project's commands connect as `postgres`, which an image such as Supabase's makes a
    /// non-superuser. The client programs (`psql`) are the machine's own, found as for [`Server::start`].
    pub fn container(
        dir: &Path,
        image: &str,
        install_dirs: &[String],
        settings: &BTreeMap<String, String>,
    ) -> Result<Server, String> {
        let bin = bindir(None, install_dirs)?;
        sweep_containers();
        let inspect = || {
            docker(&[
                "image",
                "inspect",
                "--format",
                "{{range .Config.Env}}{{println .}}{{end}}",
                image,
            ])
        };
        let env = match inspect() {
            Ok(env) => env,
            Err(_) => {
                eprintln!("migate: pulling {image}");
                docker(&["pull", "--quiet", image])?;
                inspect()?
            }
        };
        let var = |name: &str| {
            env.lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
                .map(str::to_string)
        };
        // The official image's defaults: `postgres`, and a database named after the user.
        let superuser = var("POSTGRES_USER").unwrap_or_else(|| USER.into());
        let database = var("POSTGRES_DB").unwrap_or_else(|| superuser.clone());
        let password = random_password()?;
        let name = format!(
            "migate-{}-{}",
            std::process::id(),
            &random_password()?[..12]
        );
        // Named before it exists, so that a run stopped from here on still removes it (`stop_left_server`).
        let record = dir.join(CONTAINER);
        std::fs::write(&record, &name).map_err(|e| format!("{}: {e}", record.display()))?;
        let mut server = Server {
            bin,
            url: String::new(),
            project_url: String::new(),
            process: Process::Container(name.clone()),
            records: false,
        };
        // shortcut: the ~1 s `docker run` takes to create the container is not covered by an interrupt arriving
        // through SIGTERM to migate alone (Ctrl-C reaches docker too); a label lets `docker ps -a --filter
        // label=migate` find one left.
        docker(&[
            "run",
            "--detach",
            "--name",
            &name,
            "--label",
            "migate=sandbox",
            "--env",
            &format!("POSTGRES_PASSWORD={password}"),
            "--publish",
            "127.0.0.1::5432",
            image,
        ])?;
        let published = docker(&["port", &name, "5432/tcp"])?;
        let port = published
            .lines()
            .find_map(|l| l.strip_prefix("127.0.0.1:"))
            .ok_or_else(|| format!("docker port {name}: no local port in `{published}`"))?;
        let at = |user: &str| format!("postgresql://{user}:{password}@127.0.0.1:{port}/{database}");
        server.url = at(&superuser);
        server.project_url = at(USER);
        let admin = server.url.clone();
        // An image runs its own set-up first (Supabase's, dozens of scripts) on a Unix socket only, then restarts.
        server.wait_ready(&admin, Duration::from_secs(180), |_| {
            let running = docker(&["inspect", "--format", "{{.State.Running}}", &name]);
            (running.as_deref() == Ok("false")).then(|| {
                let logs = Command::new("docker")
                    .args(["logs", "--tail", "5", &name])
                    .output()
                    .map(|o| String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned())
                    .unwrap_or_default();
                format!(
                    "the container from {image} exited at start:\n{}",
                    logs.trim()
                )
            })
        })?;
        for (key, value) in settings {
            let quoted = |s: &str, q: char| format!("{q}{}{q}", s.replace(q, &format!("{q}{q}")));
            psql(
                &server.bin,
                &admin,
                &format!(
                    "alter database {} set {} = {}",
                    quoted(&database, '"'),
                    quoted(key, '"'),
                    quoted(value, '\'')
                ),
            )
            .map_err(|e| {
                format!("[sandbox] settings: {key} cannot be set on the image's database: {e}")
            })?;
        }
        Ok(server)
    }

    /// A database migate did not make, at `url` (a copy of production for a rehearsal), managed through `hooks`; the
    /// client programs are the machine's own. Its `destroy` is recorded in `dir` first, so an interrupted run still
    /// removes the copy.
    pub fn external(
        dir: &Path,
        url: &str,
        install_dirs: &[String],
        hooks: Hooks,
    ) -> Result<Server, String> {
        let bin = bindir(None, install_dirs)?;
        if let Some(destroy) = &hooks.destroy {
            // The URL may hold a password: readable by this user only.
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let record = dir.join(EXTERNAL);
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&record)
                .and_then(|mut f| {
                    f.write_all(format!("{url}\n{}\n{destroy}", hooks.root.display()).as_bytes())
                })
                .map_err(|e| format!("{}: {e}", record.display()))?;
        }
        let server = Server {
            bin,
            url: url.to_string(),
            project_url: url.to_string(),
            process: Process::External(hooks, std::sync::atomic::AtomicBool::new(false)),
            records: false,
        };
        psql(&server.bin, &server.url, "select 1")
            .map_err(|e| format!("the copy at its URL does not accept connections: {e}"))?;
        Ok(server)
    }

    /// Wait until the server started accepts connections, for up to `within`; `exited` says why when the server has
    /// already stopped, which a server that failed at start (a busy port, a bad setting) has, so it is said at once.
    fn wait_ready(
        &mut self,
        admin: &str,
        within: Duration,
        mut exited: impl FnMut(&mut Process) -> Option<String>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + within;
        loop {
            if psql(&self.bin, admin, "select 1").is_ok() {
                return Ok(());
            }
            if let Some(why) = exited(&mut self.process) {
                return Err(why);
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "the throwaway postgres did not accept connections within {} s",
                    within.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The server's process id (also its process group), when it runs as a local process.
    pub fn pid(&self) -> Option<u32> {
        match &self.process {
            Process::Local(child) => Some(child.id()),
            Process::Container(_) | Process::External(..) => None,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn version(&self) -> Result<String, String> {
        psql(
            &self.bin,
            &self.url,
            "select current_setting('server_version')",
        )
    }

    /// The schema of the `migate` database.
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        snapshot(&self.bin, &self.url)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let child = match &mut self.process {
            Process::Local(child) => child,
            Process::Container(name) => return remove_container(name),
            Process::External(hooks, done) => {
                if let Some(destroy) = &hooks.destroy
                    && !done.swap(true, std::sync::atomic::Ordering::SeqCst)
                    && let Err(e) = run_hook("destroy", destroy, &self.url, &hooks.root)
                {
                    eprintln!(
                        "migate: the copy was not destroyed ({e}); remove it with its destroy command"
                    );
                }
                return;
            }
        };
        // Exited already (at start): its pid may belong to another process by now.
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        // SIGINT is Postgres's fast shutdown, SIGQUIT its immediate one, which still frees the server's shared memory
        // segment; SIGKILL does not, and a few dozen such segments stop every PostgreSQL on macOS from starting.
        for (sig, seconds) in [(Signal::INT, 10), (Signal::QUIT, 10)] {
            signal(child.id(), sig);
            let deadline = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Remove a run's container and its anonymous data volume (the official image declares one), running or not.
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

/// `sig` to process `pid`, through the kernel: no `kill` command, which slim images lack. A process gone is no error.
fn signal(pid: u32, sig: Signal) {
    if let Some(p) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(p, sig);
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
        .map_err(|e| format!("cannot run docker (needed for [sandbox] image): {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "docker {} failed: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Stop the server a killed run left running in `dir` (the folder [`Server::start`] or [`Server::container`] was
/// given), if any. A container is removed by the name the run recorded. A local server's data folder names its process
/// id; that process is signalled only if it is still that very server, since process ids are reused.
pub fn stop_left_server(dir: &Path) -> bool {
    if let Ok(name) = std::fs::read_to_string(dir.join(CONTAINER)) {
        remove_container(name.trim());
        return true;
    }
    if let Ok(record) = std::fs::read_to_string(dir.join(EXTERNAL)) {
        let mut lines = record.splitn(3, '\n');
        let (Some(url), Some(root), Some(destroy)) = (lines.next(), lines.next(), lines.next())
        else {
            return false;
        };
        return match run_hook("destroy", destroy, url, Path::new(root)) {
            Ok(()) => true,
            Err(e) => {
                eprintln!(
                    "migate: a stopped rehearsal's copy was not destroyed ({e}); its record is kept for the next run"
                );
                false
            }
        };
    }
    let data = dir.join("pgdata");
    let Some(pid) = std::fs::read_to_string(data.join("postmaster.pid"))
        .ok()
        .and_then(|text| text.lines().next()?.trim().parse::<u32>().ok())
    else {
        return true;
    };
    let number = pid;
    let pid = pid.to_string();
    let command = Command::new("ps")
        .args(["-p", &pid, "-o", "command="])
        .output();
    let is_that_server = command.is_ok_and(|out| {
        let line = String::from_utf8_lossy(&out.stdout);
        line.contains("postgres") && line.contains(&*data.to_string_lossy())
    });
    if !is_that_server {
        return true;
    }
    // Fast shutdown, then immediate, then SIGKILL, as `Server`'s drop does.
    for (sig, seconds) in [(Signal::INT, 10), (Signal::QUIT, 10)] {
        signal(number, sig);
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            if !alive(number) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    signal(number, Signal::KILL);
    true
}

impl engine::Sandbox for Server {
    fn placeholders(&self) -> Vec<(&'static str, String)> {
        vec![
            ("url", self.project_url.clone()),
            ("psql", self.bin.join("psql").to_string_lossy().into_owned()),
        ]
    }

    fn open(&self, _history: &str) -> Result<Box<dyn engine::Database + '_>, String> {
        Ok(Box::new(Db(self)))
    }

    /// The server's default, which a session's own `SET` still overrides; never on a server migate did not create.
    fn set_time_zone(&self, zone: &str) -> Result<(), String> {
        if matches!(self.process, Process::External(..)) {
            return Ok(());
        }
        // ALTER SYSTEM runs outside a transaction, so on its own; the reload reaches new sessions a moment later.
        psql(
            &self.bin,
            &self.url,
            &format!("alter system set timezone = {}", literal(zone)),
        )?;
        psql(&self.bin, &self.url, "select pg_reload_conf()")?;
        for _ in 0..50 {
            if psql(&self.bin, &self.url, "show timezone")? == zone {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!(
            "the throwaway server did not take the time zone {zone}"
        ))
    }

    fn finish(&self) -> Result<(), String> {
        let Process::External(hooks, done) = &self.process else {
            return Ok(());
        };
        match &hooks.destroy {
            Some(destroy) if !done.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                run_hook("destroy", destroy, &self.url, &hooks.root)
            }
            _ => Ok(()),
        }
    }

    /// None to find by reading: the migrations run on production's major when it is installed, and when it is not,
    /// [`engine::Database::target_gap`] says so.
    fn newer_syntax(
        &self,
        _sql: &str,
        target: &str,
    ) -> Result<Option<migate_core::engine::Syntax>, String> {
        major(target).map(|_| None)
    }
}

/// The major version in `target` (`15`, `15.4`).
fn major(target: &str) -> Result<u32, String> {
    target
        .split('.')
        .next()
        .and_then(|m| m.trim().parse().ok())
        .ok_or_else(|| {
            format!("target_version `{target}` is not a PostgreSQL version such as 15 or 15.4")
        })
}

struct Db<'a>(&'a Server);

impl engine::Database for Db<'_> {
    fn snapshot(&self) -> Result<Snapshot, String> {
        self.0.snapshot()
    }

    fn count_rows(&self, sql: &str) -> Result<usize, String> {
        let n = psql(
            &self.0.bin,
            &self.0.url,
            &format!("select count(*) from ({sql}) q"),
        )?;
        n.trim().parse().map_err(|e| format!("count `{n}`: {e}"))
    }

    fn first_column(&self, sql: &str) -> Result<Vec<String>, String> {
        let sql = format!("select c from ({sql}) q(c) where c is not null");
        Ok(psql(&self.0.bin, &self.0.url, &sql)?
            .lines()
            .filter(|v| !v.is_empty())
            .map(String::from)
            .collect())
    }

    fn row_counts(&self) -> Result<BTreeMap<String, u64>, String> {
        let rows = rows(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select n.nspname as ns, c.relname as name, \
             (xpath('/row/n/text()', query_to_xml(format('select count(*) as n from %I.%I', n.nspname, c.relname), \
             false, true, '')))[1]::text::bigint as n \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace \
             where {TABLE} and {USER_SCHEMA}"
            ),
        )?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    format!("{}.{}", s(r, "ns"), s(r, "name")),
                    r["n"].as_u64().unwrap_or(0),
                )
            })
            .collect())
    }

    fn value_counts(&self) -> Result<BTreeMap<String, u64>, String> {
        let columns = rows(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select n.nspname as ns, c.relname as tbl, a.attname as col \
             from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace \
             where {TABLE} and a.attnum > 0 and not a.attisdropped and {USER_SCHEMA} order by 1, 2, a.attnum"
            ),
        )?;
        let mut by_table: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for c in &columns {
            by_table
                .entry((s(c, "ns").into(), s(c, "tbl").into()))
                .or_default()
                .push(s(c, "col").into());
        }
        if by_table.is_empty() {
            return Ok(BTreeMap::new());
        }
        // One query for every table: per table, a JSON object of column -> non-NULL count.
        let parts: Vec<String> = by_table
            .iter()
            .map(|((ns, tbl), cols)| {
                let fields: Vec<String> = cols
                    .iter()
                    .map(|c| format!("count({0}) as {0}", quoted(c)))
                    .collect();
                // A column named like the row would be read in its place.
                let mut row = String::from("r");
                while cols.contains(&row) {
                    row.push('_');
                }
                format!(
                    // A row, not json_build_object: a function takes at most 100 arguments, two per column.
                    "select {} as ns, {} as tbl, (select row_to_json({row}) from (select {} from {}.{}) {row}) as counts",
                    literal(ns),
                    literal(tbl),
                    fields.join(", "),
                    quoted(ns),
                    quoted(tbl),
                    row = quoted(&row),
                )
            })
            .collect();
        let mut counts = BTreeMap::new();
        for r in rows(&self.0.bin, &self.0.url, &parts.join(" union all "))? {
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
        let columns = rows(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select n.nspname as ns, c.relname as tbl, a.attname as col \
             from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace \
             where {TABLE} and a.attnum > 0 and not a.attisdropped and {USER_SCHEMA} order by 1, 2, a.attnum"
            ),
        )?;
        let mut digests = BTreeMap::new();
        // One query per column: its values as text, sorted, hashed by the server.
        for c in &columns {
            let (ns, tbl, col) = (s(c, "ns"), s(c, "tbl"), s(c, "col"));
            let digest = psql(
                &self.0.bin,
                &self.0.url,
                &format!(
                    "select md5(coalesce(string_agg(v, chr(31) order by v), '')) from (select {}::text as v from {}.{} \
                     where {} is not null) x",
                    quoted(col),
                    quoted(ns),
                    quoted(tbl),
                    quoted(col)
                ),
            )?;
            digests.insert(format!("{ns}.{tbl}.{col}"), digest.trim().to_string());
        }
        Ok(digests)
    }

    /// The server reads its own files: there is no separate reader to be older.
    fn newer_writer(&self) -> Option<String> {
        None
    }

    fn probe_trigger(&self, _table: &str, _trigger: &str) -> Result<engine::TriggerProbe, String> {
        Ok(engine::TriggerProbe::Unknown(
            "not built for PostgreSQL yet".into(),
        ))
    }

    fn target_gap(&self, target: &str) -> Result<Option<migate_core::Finding>, String> {
        let want = major(target)?;
        let running = self.0.version()?;
        if major(&running)? == want {
            return Ok(None);
        }
        Ok(Some(migate_core::Finding::new(
            "MG806",
            migate_core::Severity::Warning,
            "sandbox",
            format!(
                "the migrations ran on PostgreSQL {running}, production runs PostgreSQL {target}: syntax and \
                 behaviour that differ between the two were not checked (PostgreSQL has no MG701 list); install \
                 PostgreSQL {want} (or point MIGATE_PG_BIN at it) so they run on production's version"
            ),
        )))
    }

    /// None needed: the migrations run on production's own major version.
    fn schema_sql(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
    fn wal_position(&self) -> Result<Option<u64>, String> {
        // The insert position, not the written one: a statement's records count before they are flushed.
        let n = psql(
            &self.0.bin,
            &self.0.url,
            "select pg_current_wal_insert_lsn() - '0/0'::pg_lsn",
        )?;
        n.parse::<f64>()
            .map(|b| Some(b as u64))
            .map_err(|e| format!("write-ahead log position `{n}`: {e}"))
    }
    fn table_bytes(&self) -> Result<Option<u64>, String> {
        let n = psql(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select coalesce(sum(pg_total_relation_size(c.oid)), 0) from pg_class c \
                 join pg_namespace n on n.oid = c.relnamespace where c.relkind = 'r' and {USER_SCHEMA}"
            ),
        )?;
        n.parse::<f64>()
            .map(|b| Some(b as u64))
            .map_err(|e| format!("table sizes `{n}`: {e}"))
    }
    fn table_storage(&self) -> Result<BTreeMap<String, String>, String> {
        // The files of the table (its partitions, if partitioned) and of every index on it, by name: a rebuilt index
        // can keep its file under a new oid, and a new collation rebuilds one where the table keeps its own.
        let parts = "select relid from pg_partition_tree(c.oid) where isleaf union select c.oid";
        let query = format!(
            "select n.nspname || '.' || c.relname as tbl, (select string_agg(r.relname || '=' || \
             pg_relation_filenode(r.oid), ',' order by r.relname) from pg_class r where r.oid in ({parts} \
             union select i.indexrelid from pg_index i where i.indrelid in ({parts}))) as storage \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace where {TABLE} and {USER_SCHEMA}"
        );
        Ok(rows(&self.0.bin, &self.0.url, &query)?
            .iter()
            .map(|r| (s(r, "tbl").to_string(), s(r, "storage").to_string()))
            .collect())
    }
    fn replication(&self) -> Result<Vec<migate_core::engine::Replication>, String> {
        // DEFAULT identifies a row by the primary key, USING INDEX by that index: either one gone leaves none, as
        // NOTHING does. FULL needs no index. A partitioned table published by its root is judged by each partition's
        // own identity.
        let query = "with published as (select distinct pt.relid, p.pubname, p.pubupdate or p.pubdelete as changes, t.attnames as cols \
             from pg_publication_tables t join pg_publication p on p.pubname = t.pubname cross join lateral \
             (select (quote_ident(t.schemaname) || '.' || quote_ident(t.tablename))::regclass::oid as oid) r \
             cross join lateral (select relid from pg_partition_tree(r.oid) where isleaf union select r.oid) pt) \
             select n.nspname || '.' || c.relname as tbl, c.relreplident = 'f' as full, \
             array(select distinct pubname from published u where u.relid = c.oid order by 1) as pubs, \
             array(select distinct a from published u cross join unnest(u.cols) a where u.relid = c.oid order by 1) \
             as cols, \
             c.relreplident <> 'f' and exists (select 1 from published u where u.relid = c.oid and u.changes) \
             and not exists (select 1 from pg_index i where i.indrelid = c.oid \
             and (i.indisreplident or (c.relreplident = 'd' and i.indisprimary))) as refused \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace \
             where c.relkind = 'r' and not exists (select 1 from pg_depend e where e.objid = c.oid and e.deptype = 'e') \
             and ";
        Ok(
            rows(&self.0.bin, &self.0.url, &format!("{query}{USER_SCHEMA}"))?
                .iter()
                .map(|r| migate_core::engine::Replication {
                    table: s(r, "tbl").into(),
                    publications: names(r, "pubs"),
                    columns: names(r, "cols"),
                    full: r["full"].as_bool().unwrap_or_default(),
                    refused: r["refused"].as_bool().unwrap_or_default(),
                })
                .collect(),
        )
    }
    fn sequences_behind(&self) -> Result<Vec<migate_core::engine::SequenceBehind>, String> {
        // Sequences a column owns, by `OWNED BY` (serial) or as its identity, ascending, on an integer column.
        let owned = rows(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select quote_ident(sn.nspname) || '.' || quote_ident(s.relname) as seq_sql, \
                 sn.nspname || '.' || s.relname as seq, \
                 quote_ident(n.nspname) || '.' || quote_ident(c.relname) as tbl_sql, quote_ident(a.attname) as col_sql, \
                 n.nspname || '.' || c.relname || '.' || a.attname as col, sq.seqincrement as inc \
                 from pg_depend d join pg_class s on s.oid = d.objid and s.relkind = 'S' \
                 join pg_namespace sn on sn.oid = s.relnamespace join pg_sequence sq on sq.seqrelid = s.oid \
                 join pg_class c on c.oid = d.refobjid join pg_namespace n on n.oid = c.relnamespace \
                 join pg_attribute a on a.attrelid = c.oid and a.attnum = d.refobjsubid \
                 where d.deptype in ('a', 'i') and d.refobjsubid > 0 and sq.seqincrement > 0 \
                 and a.atttypid in ('int2'::regtype, 'int4'::regtype, 'int8'::regtype) and {TABLE} and {USER_SCHEMA}"
            ),
        )?;
        if owned.is_empty() {
            return Ok(Vec::new());
        }
        let parts: Vec<String> = owned
            .iter()
            .map(|o| {
                format!(
                    "select {seq} as seq, {col} as col, \
                     (select case when is_called then last_value + {inc} else last_value end from {seq_sql}) as next, \
                     (select max({col_sql}) from {tbl_sql}) as max",
                    seq = literal(s(o, "seq")),
                    col = literal(s(o, "col")),
                    inc = o["inc"].as_i64().unwrap_or(1),
                    seq_sql = s(o, "seq_sql"),
                    col_sql = s(o, "col_sql"),
                    tbl_sql = s(o, "tbl_sql"),
                )
            })
            .collect();
        let query = format!(
            "select * from ({}) x where next <= max",
            parts.join(" union all ")
        );
        Ok(rows(&self.0.bin, &self.0.url, &query)?
            .iter()
            .map(|r| migate_core::engine::SequenceBehind {
                sequence: s(r, "seq").into(),
                column: s(r, "col").into(),
                next: r["next"].as_i64().unwrap_or_default(),
                max: r["max"].as_i64().unwrap_or_default(),
            })
            .collect())
    }
    /// None needed: PostgreSQL drops a referenced table only with its references, which the diff reports.
    fn table_identities(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
    fn unmodelled(&self) -> Result<BTreeMap<String, String>, String> {
        let mut out = BTreeMap::new();
        for r in rows(&self.0.bin, &self.0.url, &unmodelled_query())? {
            out.insert(s(&r, "key").to_string(), s(&r, "def").to_string());
        }
        Ok(out)
    }

    fn privileges(&self) -> Result<BTreeSet<migate_core::privilege::Privilege>, String> {
        Ok(rows(&self.0.bin, &self.0.url, &privileges_query())?
            .iter()
            .map(|r| migate_core::privilege::Privilege {
                kind: s(r, "kind").into(),
                object: s(r, "object").into(),
                grantee: s(r, "grantee").into(),
                privilege: s(r, "privilege").into(),
            })
            .collect())
    }

    fn watch_locks(&self) -> Result<(), String> {
        psql(&self.0.bin, &self.0.url, &watch_locks_sql()).map(drop)
    }

    fn locks_taken(&self) -> Result<Vec<migate_core::lock::Lock>, String> {
        let locks = rows(
            &self.0.bin,
            &self.0.url,
            "select tbl, statement, mode, lock_timeout, statement_timeout from migate_watch.locks order by n",
        )?;
        psql(
            &self.0.bin,
            &self.0.url,
            "drop event trigger migate_watch_start; drop event trigger migate_watch_end; \
             drop schema migate_watch cascade;",
        )?;
        Ok(locks
            .iter()
            // The modes that conflict with ROW EXCLUSIVE, which every INSERT, UPDATE and DELETE takes.
            .filter(|r| {
                [
                    "ShareLock",
                    "ShareRowExclusiveLock",
                    "ExclusiveLock",
                    "AccessExclusiveLock",
                ]
                .contains(&s(r, "mode"))
            })
            .map(|r| migate_core::lock::Lock {
                table: s(r, "tbl").into(),
                statement: s(r, "statement").into(),
                blocks_reads: s(r, "mode") == "AccessExclusiveLock",
                // `0` turns a timeout off; a statement timeout bounds the wait too.
                timeout: s(r, "lock_timeout") != "0" || s(r, "statement_timeout") != "0",
            })
            .collect())
    }

    fn drop_all_but(&self, keep: &str) -> Result<(), String> {
        let kept: BTreeSet<String> = keep
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let objects = rows(
            &self.0.bin,
            &self.0.url,
            &format!(
                "select n.nspname as ns, c.relname as name, case c.relkind when 'v' then 'VIEW' \
             when 'm' then 'MATERIALIZED VIEW' else 'TABLE' end as kind \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace \
             where c.relkind in ('r', 'p', 'v', 'm') and not c.relispartition and {USER_SCHEMA} order by 3 desc"
            ),
        )?;
        let drops: Vec<String> = objects
            .iter()
            .filter(|o| !kept.contains(&s(o, "name").to_ascii_lowercase()))
            .map(|o| {
                format!(
                    "drop {} if exists {}.{} cascade;",
                    s(o, "kind"),
                    quoted(s(o, "ns")),
                    quoted(s(o, "name"))
                )
            })
            .collect();
        if drops.is_empty() {
            return Ok(());
        }
        psql(&self.0.bin, &self.0.url, &drops.concat()).map(|_| ())
    }

    fn set_aside(&self) -> Result<(), String> {
        if let Process::External(
            Hooks {
                set_aside: Some(command),
                root,
                ..
            },
            _,
        ) = &self.0.process
        {
            return run_hook("set_aside", command, &self.0.url, root);
        }
        let (admin, name) = self.0.maintenance();
        let bin = &self.0.bin;
        psql(bin, &admin, &format!("drop database if exists {ASIDE}"))?;
        // Fails while another session uses the database (an image's background worker): no exact copy then.
        psql(
            bin,
            &admin,
            &format!("create database {ASIDE} template {}", quoted(name)),
        )?;
        // A copy holds the template's contents, not what belongs to the database itself: owner, grants, settings.
        let name = name.replace('\'', "''");
        psql(
            bin,
            &admin,
            &format!(
                "do $$ declare o oid := (select oid from pg_database where datname = '{name}'); \
                 k oid := (select oid from pg_database where datname = '{ASIDE}'); begin \
                 execute format('alter database {ASIDE} owner to %I', \
                 (select pg_get_userbyid(datdba) from pg_database where oid = o)); \
                 update pg_database set datacl = (select datacl from pg_database where oid = o) where oid = k; \
                 insert into pg_db_role_setting select k, setrole, setconfig from pg_db_role_setting \
                 where setdatabase = o; end $$"
            ),
        )
        .map(|_| ())
    }

    fn put_back(&self) -> Result<(), String> {
        if let Process::External(
            Hooks {
                put_back: Some(command),
                root,
                ..
            },
            _,
        ) = &self.0.process
        {
            return run_hook("put_back", command, &self.0.url, root);
        }
        let (admin, name) = self.0.maintenance();
        let bin = &self.0.bin;
        psql(
            bin,
            &admin,
            &format!("drop database {} with (force)", quoted(name)),
        )?;
        psql(
            bin,
            &admin,
            &format!("alter database {ASIDE} rename to {}", quoted(name)),
        )?;
        // Roles belong to the server, not the database, so the copy brings none back: drop those made since it was
        // taken (object ids come from one server-wide counter), or migrating again fails on CREATE ROLE. They can
        // only own objects in the database just dropped.
        let name = name.replace('\'', "''");
        psql(
            bin,
            &admin,
            &format!(
                "do $$ declare r text; begin for r in select rolname from pg_roles where oid > \
                 (select oid from pg_database where datname = '{name}') loop \
                 execute format('drop role %I', r); end loop; end $$"
            ),
        )
        .map(|_| ())
    }

    fn record_statements(&self) -> Result<bool, String> {
        if !self.0.records {
            return Ok(false);
        }
        psql(
            &self.0.bin,
            &self.admin(),
            "create extension if not exists pg_stat_statements; select pg_stat_statements_reset()",
        )?;
        Ok(true)
    }

    fn hold_statements(&self) -> Result<Option<Box<dyn engine::HeldStatements>>, String> {
        use std::io::{BufRead, Write};
        if !self.0.records {
            return Ok(None);
        }
        let (_, name) = self.0.maintenance();
        let out = Command::new(self.0.bin.join("psql"))
            .args(["-X", "-A", "-t", "-q", "-0", "-v", "ON_ERROR_STOP=1", "-d", &self.admin(), "-c"])
            .arg(format!(
                "select query from pg_stat_statements where toplevel and dbid = (select oid from pg_database where \
                 datname = '{}') and query ~* '^\\s*(select|insert|update|delete|with)\\M' order by calls desc \
                 limit 500",
                name.replace('\'', "''")
            ))
            .env_clear()
            .env("PGCONNECT_TIMEOUT", "5")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run psql: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the recorded statements cannot be read: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let statements: Vec<(String, usize)> = String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .map(|q| q.trim().trim_end_matches(';').to_string())
            .filter(|q| !q.is_empty())
            .map(|q| {
                // PostgreSQL takes at most 65,535; a larger number is part of a name.
                let params = q
                    .split('$')
                    .skip(1)
                    .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
                    .filter(|n| *n <= 65_535)
                    .max()
                    .unwrap_or(0);
                (q, params)
            })
            .collect();
        if statements.is_empty() {
            return Ok(None);
        }
        let mut child = Command::new(self.0.bin.join("psql"))
            .args(["-X", "-q", "-v", "ON_ERROR_STOP=0", "-d", &self.0.url])
            .env_clear()
            .env("PGCONNECT_TIMEOUT", "5")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot run psql: {e}"))?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("psql started without its pipes".into());
        };
        let mut script = String::new();
        for (i, (q, _)) in statements.iter().enumerate() {
            script.push_str(&format!("PREPARE migate_s{i} AS {q};\n"));
        }
        script.push_str("\\echo migate_ready\n");
        stdin
            .write_all(script.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("the session preparing the statements: {e}"))?;
        // Prepared (parsed against the schema as it is) before the migrations start.
        let mut out = std::io::BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            if out.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err("the session preparing the statements ended early".into());
            }
            if line.trim() == "migate_ready" {
                break;
            }
        }
        Ok(Some(Box::new(Held {
            child,
            stdin,
            out,
            statements,
        })))
    }
}

impl Db<'_> {
    /// A superuser connection to the server's `postgres` database, where migate keeps the extension it reads.
    fn admin(&self) -> String {
        let (server, _) = self.0.url.rsplit_once('/').unwrap_or((&self.0.url, ""));
        format!("{server}/postgres")
    }
}

/// Statements a `psql` session prepared before the migrations ([`engine::Database::hold_statements`]).
struct Held {
    child: Child,
    stdin: std::process::ChildStdin,
    out: std::io::BufReader<std::process::ChildStdout>,
    /// Each statement's text and how many parameters it takes.
    statements: Vec<(String, usize)>,
}

impl engine::HeldStatements for Held {
    fn len(&self) -> usize {
        self.statements.len()
    }

    fn replan(mut self: Box<Self>) -> Result<Vec<(String, String)>, String> {
        use std::io::{BufRead, Write};
        // EXPLAIN plans again without running; the parameters are NULLs. psql's ERROR variables report each failure on
        // stdout, in order, so nothing depends on how stdout and stderr interleave.
        let mut script = String::new();
        for (i, (_, params)) in self.statements.iter().enumerate() {
            let args = if *params == 0 {
                String::new()
            } else {
                format!("({})", vec!["NULL"; *params].join(", "))
            };
            script.push_str(&format!(
                "EXPLAIN EXECUTE migate_s{i}{args} \\g /dev/null\n\\if :ERROR\n\\echo migate_err {i} :LAST_ERROR_SQLSTATE :'LAST_ERROR_MESSAGE'\n\\endif\n"
            ));
        }
        script.push_str("\\q\n");
        self.stdin
            .write_all(script.as_bytes())
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("the session holding the prepared statements: {e}"))?;
        let mut failed = Vec::new();
        for line in (&mut self.out).lines() {
            let line =
                line.map_err(|e| format!("the session holding the prepared statements: {e}"))?;
            let Some(rest) = line.strip_prefix("migate_err ") else {
                continue;
            };
            let mut parts = rest.splitn(3, ' ');
            let (Some(i), Some(state), Some(message)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            // 26000: the statement never prepared (its parameters' types could not be told); nothing to re-plan.
            if state == "26000" {
                continue;
            }
            if let Some((query, _)) = i.parse::<usize>().ok().and_then(|i| self.statements.get(i)) {
                failed.push((query.clone(), message.trim_matches('\'').replace("''", "'")));
            }
        }
        let _ = self.child.wait();
        Ok(failed)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run one of an external database's commands (`what` names it in errors) with `MIGATE_URL` set to `url`.
fn run_hook(what: &str, command: &str, url: &str, root: &Path) -> Result<(), String> {
    let out = Command::new("sh")
        .args(["-c", command])
        .current_dir(root)
        .env("MIGATE_URL", url)
        .output()
        .map_err(|e| format!("the {what} command could not start: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "the {what} command failed ({}):\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim_end()
    ))
}

/// The copy [`engine::Database::set_aside`] keeps, in the same server.
const ASIDE: &str = "migate_set_aside";

impl Server {
    /// A superuser connection to `template1`, which every server has, for commands on the database itself; and the
    /// database's name.
    fn maintenance(&self) -> (String, &str) {
        let (server, name) = self.url.rsplit_once('/').unwrap_or((&self.url, ""));
        (format!("{server}/template1"), name)
    }
}

/// Installed servers by major version, found through `install_dirs`: patterns such as
/// `/opt/homebrew/opt/postgresql@{major}/bin`, where `{major}` is the version in a folder's name.
fn installed(install_dirs: &[String]) -> Vec<(u32, PathBuf)> {
    let mut found = Vec::new();
    for pattern in install_dirs {
        let Some((before, after)) = pattern.split_once("{major}") else {
            continue;
        };
        let (parent, prefix) = before.rsplit_once('/').unwrap_or((".", before));
        for entry in std::fs::read_dir(if parent.is_empty() { "/" } else { parent })
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(major) = name
                .strip_prefix(prefix)
                .and_then(|v| v.parse::<u32>().ok())
            else {
                continue;
            };
            let bin = PathBuf::from(format!("{before}{major}{after}"));
            if bin.join("postgres").is_file() {
                found.push((major, bin));
            }
        }
    }
    found
}

/// Where the Postgres programs are: `MIGATE_PG_BIN`, then the installed server of major `want` (production's), then
/// `postgres` on PATH, then the newest in the usual install folders.
fn bindir(want: Option<u32>, install_dirs: &[String]) -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("MIGATE_PG_BIN") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(bin) = want.and_then(|w| installed(install_dirs).into_iter().find(|(v, _)| *v == w))
    {
        return Ok(bin.1);
    }
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .find(|d| d.join("postgres").is_file() && d.join("initdb").is_file());
    if let Some(dir) = on_path {
        return Ok(dir);
    }
    let mut found = installed(install_dirs);
    found.sort();
    found.pop().map(|(_, bin)| bin).ok_or_else(|| {
        "no PostgreSQL server programs found (postgres, initdb): install PostgreSQL, put its bin folder on PATH, or set \
         MIGATE_PG_BIN"
            .into()
    })
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("cannot find a free port: {e}"))
}

/// Run one statement (or several) with `psql`; its output, trimmed.
/// 32 hex digits from the OS's random source: safe inside a URL as it is.
fn random_password() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn psql(bin: &Path, url: &str, sql: &str) -> Result<String, String> {
    let out = Command::new(bin.join("psql"))
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "-d",
            url,
            "-c",
            sql,
        ])
        // Nothing from the caller's environment: a PGSSLMODE or PGDATABASE meant for a real database would point
        // these calls elsewhere or make them fail.
        .env_clear()
        .env("PGCONNECT_TIMEOUT", "5")
        .env("PGCLIENTENCODING", "UTF8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run psql: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The rows of `query` as JSON objects.
fn rows(bin: &Path, url: &str, query: &str) -> Result<Vec<Value>, String> {
    let text = psql(
        bin,
        url,
        &format!("select coalesce(json_agg(q), '[]') from ({query}) q"),
    )?;
    match serde_json::from_str(&text).map_err(|e| format!("catalog JSON: {e}"))? {
        Value::Array(rows) => Ok(rows),
        other => Err(format!("catalog JSON: expected an array, got {other}")),
    }
}

fn s<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn opt(row: &Value, key: &str) -> Option<String> {
    row[key].as_str().map(str::to_string)
}

fn names(row: &Value, key: &str) -> Vec<String> {
    row[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A SQL string literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn quoted(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// Schemas the project owns: not the system's, not another session's temporary ones.
const USER_SCHEMA: &str =
    "n.nspname not in ('pg_catalog', 'information_schema') and n.nspname not like 'pg\\_%'";

/// Objects an extension installed are the extension's, not the project's.
const NOT_EXTENSION: &str =
    "not exists (select 1 from pg_depend e where e.objid = {oid} and e.deptype = 'e')";

/// A table the project defines: ordinary or partitioned, not one partition of another, not an extension's (whose
/// columns, keys, indexes and triggers are the extension's too).
const TABLE: &str = "c.relkind in ('r', 'p') and not c.relispartition \
    and not exists (select 1 from pg_depend e where e.objid = c.oid and e.deptype = 'e')";

/// Event triggers that record, after each DDL statement, the locks it took (held at its end, not at its start) on
/// the tables there when the watch began, with the timeouts it ran under. The functions run as their owner, the
/// sandbox's superuser, so a migration connecting as another role can still write the record.
fn watch_locks_sql() -> String {
    format!(
        "create schema migate_watch; \
         create table migate_watch.tables as select c.oid, n.nspname || '.' || c.relname as name \
         from pg_class c join pg_namespace n on n.oid = c.relnamespace \
         where c.relkind in ('r', 'p', 'm', 'v', 'f') and {USER_SCHEMA}; \
         create table migate_watch.locks (n serial, tbl text, statement text, mode text, lock_timeout text, \
         statement_timeout text); \
         create function migate_watch.start() returns event_trigger language plpgsql security definer \
         set search_path = pg_catalog as $$ begin perform set_config('migate.held', coalesce((select \
         string_agg(relation::text || ' ' || mode, ',') from pg_locks where pid = pg_backend_pid() \
         and locktype = 'relation' and granted), ''), false); end $$; \
         create function migate_watch.finish() returns event_trigger language plpgsql security definer \
         set search_path = pg_catalog as $$ begin insert into migate_watch.locks \
         (tbl, statement, mode, lock_timeout, statement_timeout) \
         select t.name, tg_tag, l.mode, current_setting('lock_timeout'), current_setting('statement_timeout') \
         from pg_locks l join migate_watch.tables t on t.oid = l.relation \
         where l.pid = pg_backend_pid() and l.locktype = 'relation' and l.granted \
         and (l.relation::text || ' ' || l.mode) not in (select unnest(string_to_array( \
         current_setting('migate.held', true), ','))); end $$; \
         create event trigger migate_watch_start on ddl_command_start execute procedure migate_watch.start(); \
         create event trigger migate_watch_end on ddl_command_end execute procedure migate_watch.finish();"
    )
}

/// Every privilege on the project's tables (views, sequences and foreign tables too), columns, routines and schemas,
/// with each object's defaults filled in (`acldefault`: the owner's rights, PUBLIC's EXECUTE on a routine), for roles
/// other than superusers, which no privilege restricts (MG211), plus one row per object with an empty grantee: an object only
/// superusers hold rights on still exists. A role holds what it has through the roles it inherits
/// from (`pg_has_role` with USAGE follows the membership chain and its INHERIT settings, on every version).
fn privileges_query() -> String {
    let not_ext = NOT_EXTENSION.replace("{oid}", "p.oid");
    let table_not_ext = NOT_EXTENSION.replace("{oid}", "c.oid");
    format!(
        "with x as ( \
         select 'table' as kind, n.nspname || '.' || c.relname as object, a.grantee, a.privilege_type as privilege, \
         a.is_grantable as grantable \
         from pg_class c join pg_namespace n on n.oid = c.relnamespace, \
         aclexplode(coalesce(c.relacl, acldefault((case c.relkind when 'S' then 's' else 'r' end)::\"char\", c.relowner))) a \
         where c.relkind in ('r', 'p', 'v', 'm', 'S', 'f') and {USER_SCHEMA} and {table_not_ext} \
         union all select 'column', n.nspname || '.' || c.relname || '.' || t.attname, a.grantee, a.privilege_type, \
         a.is_grantable \
         from pg_attribute t join pg_class c on c.oid = t.attrelid join pg_namespace n on n.oid = c.relnamespace, \
         aclexplode(t.attacl) a where t.attacl is not null and t.attnum > 0 and not t.attisdropped and {USER_SCHEMA} \
         and {table_not_ext} \
         union all select 'routine', n.nspname || '.' || p.proname || '(' || pg_get_function_identity_arguments(p.oid) \
         || ')', a.grantee, a.privilege_type, a.is_grantable \
         from pg_proc p join pg_namespace n on n.oid = p.pronamespace, \
         aclexplode(coalesce(p.proacl, acldefault('f'::\"char\", p.proowner))) a where {USER_SCHEMA} and {not_ext} \
         union all select 'schema', n.nspname, a.grantee, a.privilege_type, a.is_grantable \
         from pg_namespace n, aclexplode(coalesce(n.nspacl, acldefault('n'::\"char\", n.nspowner))) a where {USER_SCHEMA} \
         ) select x.kind, x.object, coalesce(r.rolname, 'PUBLIC') as grantee, v.privilege \
         from x left join pg_roles r on x.grantee <> 0 and pg_has_role(r.oid, x.grantee, 'USAGE') \
         cross join lateral (values (x.privilege), (case when x.grantable then x.privilege || ' WITH GRANT OPTION' end)) \
         v(privilege) \
         where v.privilege is not null and (x.grantee = 0 or (r.oid is not null and not r.rolsuper)) \
         union select distinct kind, object, '', '' from x where kind <> 'column'"
    )
}

/// One query listing every catalogue object outside the model as (`key`, `def`). Where a catalogue's columns differ
/// between versions, the whole row as JSON is the definition: a before/after comparison on one server needs no more.
fn unmodelled_query() -> String {
    let not_ext = |oid: &str| NOT_EXTENSION.replace("{oid}", oid);
    let on_table = "join pg_class c on c.oid = {rel} join pg_namespace n on n.oid = c.relnamespace \
                    and not exists (select 1 from pg_depend e where e.objid = c.oid and e.deptype = 'e')";
    let rel = |r: &str| on_table.replace("{rel}", r);
    let named = "n.nspname || '.' || c.relname";
    let parts = [
        format!(
            "select 'exclusion constraint ' || {named} || '.' || k.conname, pg_get_constraintdef(k.oid) \
             from pg_constraint k {} where k.contype = 'x' and {USER_SCHEMA}",
            rel("k.conrelid")
        ),
        format!(
            "select 'domain ' || n.nspname || '.' || t.typname, format_type(t.typbasetype, t.typtypmod) \
             || case when t.typnotnull then ' not null' else '' end || coalesce(' default ' || t.typdefault, '') \
             || coalesce((select ' ' || string_agg(pg_get_constraintdef(k.oid), ' ' order by k.conname) \
             from pg_constraint k where k.contypid = t.oid), '') \
             from pg_type t join pg_namespace n on n.oid = t.typnamespace \
             where t.typtype = 'd' and {USER_SCHEMA} and {}",
            not_ext("t.oid")
        ),
        format!(
            "select 'composite type ' || n.nspname || '.' || t.typname, (select string_agg(a.attname || ' ' \
             || format_type(a.atttypid, a.atttypmod), ', ' order by a.attnum) from pg_attribute a \
             where a.attrelid = t.typrelid and a.attnum > 0 and not a.attisdropped) \
             from pg_type t join pg_namespace n on n.oid = t.typnamespace join pg_class r on r.oid = t.typrelid \
             where t.typtype = 'c' and r.relkind = 'c' and {USER_SCHEMA} and {}",
            not_ext("t.oid")
        ),
        format!(
            "select 'range type ' || n.nspname || '.' || t.typname, (row_to_json(g)::jsonb - 'rngtypid')::text \
             from pg_type t join pg_namespace n on n.oid = t.typnamespace join pg_range g on g.rngtypid = t.oid \
             where {USER_SCHEMA} and {}",
            not_ext("t.oid")
        ),
        format!(
            "select case p.prokind when 'a' then 'aggregate ' else 'window function ' end || n.nspname || '.' \
             || p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')', \
             coalesce((select (row_to_json(g)::jsonb - 'aggfnoid')::text from pg_aggregate g \
             where g.aggfnoid = p.oid), p.prosrc) \
             from pg_proc p join pg_namespace n on n.oid = p.pronamespace \
             where p.prokind in ('a', 'w') and {USER_SCHEMA} and {}",
            not_ext("p.oid")
        ),
        format!(
            "select '{VIEW_INDEX} ' || {named} || '.' || i.relname, pg_get_indexdef(x.indexrelid) \
             from pg_index x join pg_class i on i.oid = x.indexrelid {} where c.relkind = 'm' and {USER_SCHEMA}",
            rel("x.indrelid")
        ),
        format!(
            "select '{INCLUDE_INDEX} ' || {named} || '.' || i.relname, pg_get_indexdef(x.indexrelid) \
             from pg_index x join pg_class i on i.oid = x.indexrelid {} \
             where x.indnkeyatts < x.indnatts and {TABLE} and {USER_SCHEMA}",
            rel("x.indrelid")
        ),
        format!(
            "select 'trigger on a view ' || {named} || '.' || g.tgname, pg_get_triggerdef(g.oid) \
             from pg_trigger g {} where c.relkind = 'v' and not g.tgisinternal and {USER_SCHEMA}",
            rel("g.tgrelid")
        ),
        format!(
            "select 'rule ' || {named} || '.' || w.rulename, pg_get_ruledef(w.oid) \
             from pg_rewrite w {} where w.rulename <> '_RETURN' and {USER_SCHEMA}",
            rel("w.ev_class")
        ),
        format!(
            "select '{ROW_LEVEL_SECURITY} ' || {named}, \
             case when c.relforcerowsecurity then 'enabled, forced' else 'enabled' end \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace \
             where (c.relrowsecurity or c.relforcerowsecurity) and {USER_SCHEMA} and {}",
            not_ext("c.oid")
        ),
        format!(
            "select '{POLICY} ' || {named} || '.' || p.polname, p.polcmd::text || ' ' || p.polpermissive::text || ' ' \
             || array(select r::regrole::text from unnest(p.polroles) r where r <> 0)::text || ' ' \
             || coalesce(pg_get_expr(p.polqual, p.polrelid), '') || ' ' \
             || coalesce(pg_get_expr(p.polwithcheck, p.polrelid), '') \
             from pg_policy p {} where {USER_SCHEMA}",
            rel("p.polrelid")
        ),
        format!(
            "select 'statistics ' || n.nspname || '.' || x.stxname, pg_get_statisticsobjdef(x.oid) \
             from pg_statistic_ext x join pg_namespace n on n.oid = x.stxnamespace where {USER_SCHEMA}"
        ),
        format!(
            "select 'collation ' || n.nspname || '.' || k.collname, (row_to_json(k)::jsonb - 'oid')::text \
             from pg_collation k join pg_namespace n on n.oid = k.collnamespace where {USER_SCHEMA} and {}",
            not_ext("k.oid")
        ),
        format!(
            "select 'event trigger ' || v.evtname, (row_to_json(v)::jsonb - 'oid')::text from pg_event_trigger v \
             where {}",
            not_ext("v.oid")
        ),
        format!(
            "select case when c.relispartition then '{PARTITION} ' else 'inheritance ' end || {named}, \
             pns.nspname || '.' || pc.relname || coalesce(' ' || pg_get_expr(c.relpartbound, c.oid), '') \
             from pg_inherits h {} join pg_class pc on pc.oid = h.inhparent \
             join pg_namespace pns on pns.oid = pc.relnamespace where c.relkind in ('r', 'p', 'f') and {USER_SCHEMA}",
            rel("h.inhrelid")
        ),
        // Cluster-wide, outside any schema: a role's search_path or timeouts change what the running app's sessions do.
        "select 'role setting ' || coalesce(r.rolname, 'of every role') || coalesce(' in database ' || d.datname, ''), \
         array_to_string(s.setconfig, ', ') from pg_db_role_setting s left join pg_roles r on r.oid = s.setrole \
         left join pg_database d on d.oid = s.setdatabase"
            .to_string(),
        // What tables, sequences, functions and schemas created later grant: the next migration's new table, say.
        "select 'default privileges of ' || pg_get_userbyid(a.defaclrole) || coalesce(' in schema ' || n.nspname, '') \
         || ' on ' || case a.defaclobjtype when 'r' then 'tables' when 'S' then 'sequences' when 'f' then 'functions' \
         when 'T' then 'types' when 'n' then 'schemas' else a.defaclobjtype::text end, a.defaclacl::text \
         from pg_default_acl a left join pg_namespace n on n.oid = a.defaclnamespace"
            .to_string(),
        format!(
            "select 'foreign table ' || {named}, (select string_agg(a.attname || ' ' \
             || format_type(a.atttypid, a.atttypmod), ', ' order by a.attnum) from pg_attribute a \
             where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped) \
             from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relkind = 'f' and {USER_SCHEMA}"
        ),
    ];
    let all: Vec<String> = parts
        .iter()
        .map(|p| format!("select * from ({p}) u(key, def)"))
        .collect();
    all.join(" union all ")
}

/// Read the schema of the database at `url` into the canonical snapshot.
pub fn snapshot(bin: &Path, url: &str) -> Result<Snapshot, String> {
    let q = |sql: String| rows(bin, url, &sql);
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
    let not_ext = |oid: &str| NOT_EXTENSION.replace("{oid}", oid);

    for r in q(format!(
        "select n.nspname as ns from pg_namespace n where {USER_SCHEMA} and {}",
        not_ext("n.oid")
    ))? {
        objects.push(top(s(&r, "ns"), s(&r, "ns"), Detail::Namespace {}));
    }
    for r in q(format!(
        "select n.nspname as ns, c.relname as name, c.relpersistence = 'u' as unlogged from pg_class c \
         join pg_namespace n on n.oid = c.relnamespace where {TABLE} and {USER_SCHEMA} and {}",
        not_ext("c.oid")
    ))? {
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::Table {
                strict: false,
                without_rowid: false,
                unlogged: r["unlogged"].as_bool().unwrap_or_default(),
            },
        ));
    }

    let columns = q(format!(
        "select n.nspname as ns, c.relname as tbl, a.attname as name, a.attnum as num, \
         format_type(a.atttypid, a.atttypmod) as raw, t.typname, t.typcategory as cat, a.atttypmod as typmod, \
         a.attnotnull as notnull, a.attgenerated as gen, a.attidentity as ident, \
         pg_get_expr(d.adbin, d.adrelid) as expr, \
         case when a.attcollation <> t.typcollation then co.collname end as collation \
         from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace \
         join pg_type t on t.oid = a.atttypid \
         left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum \
         left join pg_collation co on co.oid = a.attcollation \
         where {TABLE} and a.attnum > 0 and not a.attisdropped and {USER_SCHEMA} and {} \
         order by 1, 2, a.attnum",
        not_ext("c.oid")
    ))?;
    let mut ordinal: BTreeMap<(String, String), u32> = BTreeMap::new();
    for r in &columns {
        let n = ordinal
            .entry((s(r, "ns").into(), s(r, "tbl").into()))
            .or_default();
        let generated = (!s(r, "gen").is_empty()).then(|| Generated {
            expression: opt(r, "expr").unwrap_or_default(),
            stored: s(r, "gen") == "s",
        });
        let default = if generated.is_some() {
            None
        } else {
            opt(r, "expr")
        };
        let serial = default
            .as_deref()
            .is_some_and(|d| d.starts_with("nextval("));
        objects.push(on(
            s(r, "ns"),
            s(r, "tbl"),
            s(r, "name"),
            Detail::Column(Column {
                ordinal: *n,
                data_type: data_type(r),
                nullable: !r["notnull"].as_bool().unwrap_or(false),
                default,
                generated,
                identity: !s(r, "ident").is_empty() || serial,
                identity_always: s(r, "ident") == "a",
                collation: opt(r, "collation"),
            }),
        ));
        *n += 1;
    }

    for r in q(format!(
        "select n.nspname as ns, c.relname as tbl, con.conname as name, con.contype as type, \
         (select json_agg(a.attname order by k.i) from unnest(con.conkey) with ordinality k(num, i) \
          join pg_attribute a on a.attrelid = con.conrelid and a.attnum = k.num) as cols, \
         pg_get_constraintdef(con.oid, true) as def, con.convalidated as validated, \
         rn.nspname as ref_ns, rc.relname as ref_table, \
         (select json_agg(a.attname order by k.i) from unnest(con.confkey) with ordinality k(num, i) \
          join pg_attribute a on a.attrelid = con.confrelid and a.attnum = k.num) as ref_cols, \
         con.confdeltype as on_delete, con.confupdtype as on_update, con.confmatchtype as match_type, \
         con.condeferrable as deferrable, con.condeferred as deferred, \
         (select (to_jsonb(ix) ->> 'indnullsnotdistinct')::boolean from pg_index ix where ix.indexrelid = con.conindid) as nnd \
         from pg_constraint con join pg_class c on c.oid = con.conrelid \
         join pg_namespace n on n.oid = c.relnamespace \
         left join pg_class rc on rc.oid = con.confrelid left join pg_namespace rn on rn.oid = rc.relnamespace \
         where con.contype in ('p', 'u', 'c', 'f') and {TABLE} and {USER_SCHEMA}"
    ))? {
        let validated = r["validated"].as_bool().unwrap_or(true);
        let detail = match s(&r, "type") {
            "p" => Detail::PrimaryKey {
                columns: names(&r, "cols"),
            },
            "u" => Detail::Unique {
                columns: names(&r, "cols"),
                nulls_not_distinct: r["nnd"].as_bool().unwrap_or(false),
            },
            "c" => Detail::Check {
                expression: check_expression(s(&r, "def")),
                validated,
            },
            _ => Detail::ForeignKey(ForeignKey {
                columns: names(&r, "cols"),
                ref_namespace: s(&r, "ref_ns").into(),
                ref_table: s(&r, "ref_table").into(),
                ref_columns: names(&r, "ref_cols"),
                on_delete: action(s(&r, "on_delete")).into(),
                on_update: action(s(&r, "on_update")).into(),
                deferrable: r["deferrable"].as_bool().unwrap_or(false),
                initially_deferred: r["deferred"].as_bool().unwrap_or(false),
                validated,
                match_full: s(&r, "match_type") == "f",
            }),
        };
        objects.push(on(s(&r, "ns"), s(&r, "tbl"), s(&r, "name"), detail));
    }

    for r in q(format!(
        "select n.nspname as ns, c.relname as tbl, i.relname as name, x.indisunique as uniq, am.amname as method, \
         (to_jsonb(x) ->> 'indnullsnotdistinct')::boolean as nnd, \
         pg_get_expr(x.indpred, x.indrelid, true) as predicate, \
         (select json_agg(json_build_object('col', a.attname, \
            'expr', case when k.num = 0 then pg_get_indexdef(x.indexrelid, k.i::int, true) end, \
            'desc', pg_index_column_has_property(x.indexrelid, k.i::int, 'desc')) order by k.i) \
          from unnest(x.indkey::int2[]) with ordinality k(num, i) \
          left join pg_attribute a on a.attrelid = x.indrelid and a.attnum = k.num \
          where k.i <= x.indnkeyatts) as parts \
         from pg_index x join pg_class i on i.oid = x.indexrelid join pg_class c on c.oid = x.indrelid \
         join pg_namespace n on n.oid = c.relnamespace join pg_am am on am.oid = i.relam \
         where {TABLE} and {USER_SCHEMA} \
         and not exists (select 1 from pg_constraint k where k.conindid = x.indexrelid and k.contype in ('p', 'u', 'x'))"
    ))? {
        let parts = r["parts"]
            .as_array()
            .map(|parts| {
                parts
                    .iter()
                    .map(|p| {
                        let descending = p["desc"].as_bool().unwrap_or(false);
                        match p["expr"].as_str() {
                            Some(sql) => IndexPart::Expression {
                                sql: sql.into(),
                                descending,
                            },
                            None => IndexPart::Column {
                                name: s(p, "col").into(),
                                descending,
                            },
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        objects.push(on(
            s(&r, "ns"),
            s(&r, "tbl"),
            s(&r, "name"),
            Detail::Index(Index {
                unique: r["uniq"].as_bool().unwrap_or(false),
                parts,
                predicate: opt(&r, "predicate"),
                method: opt(&r, "method"),
                nulls_not_distinct: r["nnd"].as_bool().unwrap_or(false),
            }),
        ));
    }

    for r in q(format!(
        "select n.nspname as ns, c.relname as name, pg_get_viewdef(c.oid, true) as def, c.relkind = 'm' as mat \
         from pg_class c join pg_namespace n on n.oid = c.relnamespace \
         where c.relkind in ('v', 'm') and {USER_SCHEMA} and {}",
        not_ext("c.oid")
    ))? {
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::View {
                definition: s(&r, "def").trim().into(),
                materialized: r["mat"].as_bool().unwrap_or(false),
            },
        ));
    }

    for r in q(format!(
        "select n.nspname as ns, c.relname as tbl, tg.tgname as name, tg.tgtype as type, \
         pg_get_triggerdef(tg.oid, true) || case tg.tgenabled when 'D' then ' -- disabled' \
         when 'R' then ' -- fires only on replicas' when 'A' then ' -- fires on replicas too' else '' end as def, \
         pg_get_functiondef(tg.tgfoid) as function \
         from pg_trigger tg join pg_class c on c.oid = tg.tgrelid join pg_namespace n on n.oid = c.relnamespace \
         where not tg.tgisinternal and {TABLE} and {USER_SCHEMA}"
    ))? {
        let (timing, events) = trigger_shape(r["type"].as_u64().unwrap_or(0));
        objects.push(on(
            s(&r, "ns"),
            s(&r, "tbl"),
            s(&r, "name"),
            Detail::Trigger {
                timing,
                events,
                definition: s(&r, "def").into(),
                function_sha256: Sha256::digest(s(&r, "function").as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            },
        ));
    }

    for r in q(format!(
        "select n.nspname as ns, p.proname as name, pg_get_function_identity_arguments(p.oid) as args, \
         pg_get_functiondef(p.oid) as def, pg_get_function_arguments(p.oid) as sig, \
         coalesce(pg_get_function_result(p.oid), '') as returns, p.prosecdef as definer \
         from pg_proc p join pg_namespace n on n.oid = p.pronamespace \
         where p.prokind in ('f', 'p') and {USER_SCHEMA} and {} \
         and not exists (select 1 from pg_depend d where d.classid = 'pg_proc'::regclass and d.objid = p.oid \
         and d.deptype = 'i')",
        not_ext("p.oid")
    ))? {
        // Overloads share a name, so the key carries the arguments.
        let args = s(&r, "args");
        let digest = Sha256::digest(s(&r, "def").as_bytes());
        objects.push(top(
            s(&r, "ns"),
            &format!("{}({args})", s(&r, "name")),
            Detail::Routine {
                arguments: args.into(),
                definition_sha256: digest.iter().map(|b| format!("{b:02x}")).collect(),
                signature: s(&r, "sig").into(),
                returns: s(&r, "returns").into(),
                security_definer: r["definer"].as_bool().unwrap_or_default(),
            },
        ));
    }

    for r in q(format!(
        "select n.nspname as ns, t.typname as name, \
         (select json_agg(e.enumlabel order by e.enumsortorder) from pg_enum e where e.enumtypid = t.oid) as vals \
         from pg_type t join pg_namespace n on n.oid = t.typnamespace \
         where t.typtype = 'e' and {USER_SCHEMA} and {}",
        not_ext("t.oid")
    ))? {
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::Enum {
                values: names(&r, "vals"),
            },
        ));
    }

    for r in q(format!(
        "select n.nspname as ns, c.relname as name, format_type(sq.seqtypid, null) as type, \
         (select oc.relname || '.' || a.attname from pg_depend d join pg_class oc on oc.oid = d.refobjid \
          join pg_attribute a on a.attrelid = d.refobjid and a.attnum = d.refobjsubid \
          where d.objid = c.oid and d.deptype = 'a' and d.refobjsubid > 0) as owned_by \
         from pg_class c join pg_namespace n on n.oid = c.relnamespace join pg_sequence sq on sq.seqrelid = c.oid \
         where c.relkind = 'S' and {USER_SCHEMA} and {} \
         and not exists (select 1 from pg_depend d where d.objid = c.oid and d.deptype = 'i')",
        not_ext("c.oid")
    ))? {
        // Identity columns' own sequences (deptype 'i') are the column's detail, not objects of their own.
        objects.push(top(
            s(&r, "ns"),
            s(&r, "name"),
            Detail::Sequence {
                data_type: s(&r, "type").into(),
                owned_by: opt(&r, "owned_by"),
            },
        ));
    }

    let version = psql(bin, url, "select current_setting('server_version')")?;
    Snapshot::new(
        "postgres",
        Some(version),
        CAPABILITIES.into_iter().collect(),
        objects,
    )
    .map_err(|e| e.0)
}

/// A column's type: the engine's own rendering, a family the rules compare, and the size limits Postgres enforces.
fn data_type(r: &Value) -> DataType {
    let typname = s(r, "typname");
    let family = match (typname, s(r, "cat")) {
        ("int2" | "int4" | "int8", _) => TypeFamily::Integer,
        ("numeric", _) => TypeFamily::Decimal,
        ("float4" | "float8", _) => TypeFamily::Float,
        ("text" | "varchar" | "bpchar" | "char" | "name" | "citext", _) => TypeFamily::Text,
        ("bytea", _) => TypeFamily::Binary,
        ("bool", _) => TypeFamily::Boolean,
        ("date", _) => TypeFamily::Date,
        ("time" | "timetz", _) => TypeFamily::Time,
        ("timestamp" | "timestamptz", _) => TypeFamily::Timestamp,
        ("uuid", _) => TypeFamily::Uuid,
        ("json" | "jsonb", _) => TypeFamily::Json,
        (_, "A") => TypeFamily::Array,
        (_, "E") => TypeFamily::Enum,
        _ => TypeFamily::Other,
    };
    // atttypmod carries the declared size: n + 4 for varchar(n) and char(n), ((p << 16) | s) + 4 for numeric(p, s).
    let typmod = r["typmod"].as_i64().unwrap_or(-1);
    let modifier = u32::try_from(typmod - 4).ok().filter(|_| typmod >= 4);
    let (length, precision, scale) = match (typname, modifier) {
        ("varchar" | "bpchar", Some(n)) => (Some(n), None, None),
        ("numeric", Some(m)) => (None, Some(m >> 16), Some(m & 0xffff)),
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

/// `CHECK ((price > 0)) NOT VALID` -> `price > 0`.
fn check_expression(def: &str) -> String {
    let body = def
        .trim_start_matches("CHECK")
        .trim()
        .trim_end_matches(" NOT VALID");
    let mut body = body.trim();
    while body.starts_with('(') && body.ends_with(')') && balanced(&body[1..body.len() - 1]) {
        body = body[1..body.len() - 1].trim();
    }
    body.to_string()
}

/// Whether parentheses balance (so outer ones wrap the whole expression), ignoring those inside quotes.
fn balanced(text: &str) -> bool {
    let mut depth = 0i32;
    let mut quote = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// pg_constraint's action letters.
fn action(code: &str) -> &'static str {
    match code {
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => "NO ACTION",
    }
}

/// pg_trigger.tgtype bits: 2 BEFORE, 64 INSTEAD OF (else AFTER); 4 INSERT, 8 DELETE, 16 UPDATE, 32 TRUNCATE.
fn trigger_shape(bits: u64) -> (String, Vec<String>) {
    let timing = match (bits & 2 != 0, bits & 64 != 0) {
        (_, true) => "INSTEAD OF",
        (true, false) => "BEFORE",
        (false, false) => "AFTER",
    };
    let events = [
        (4, "INSERT"),
        (8, "DELETE"),
        (16, "UPDATE"),
        (32, "TRUNCATE"),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, e)| e.to_string())
    .collect();
    (timing.into(), events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_expressions_lose_only_their_wrapping() {
        assert_eq!(check_expression("CHECK ((price > 0))"), "price > 0");
        assert_eq!(check_expression("CHECK (price > 0) NOT VALID"), "price > 0");
        assert_eq!(
            check_expression("CHECK ((a > 0) AND (b > 0))"),
            "(a > 0) AND (b > 0)"
        );
        assert_eq!(
            check_expression("CHECK ((name <> ')'::text))"),
            "name <> ')'::text"
        );
    }

    #[test]
    fn a_port_taken_before_the_server_binds_it_is_replaced() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let busy = taken.local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("migate-busy-port-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ports = vec![busy];
        let mut spawned = 0;
        let server = Server::start_on(
            &dir,
            None,
            &migate_migrators::tools().postgres_bin_dirs,
            &BTreeMap::new(),
            &mut |c| {
                spawned += 1;
                c.spawn()
            },
            &mut || ports.pop().map_or_else(free_port, Ok),
        );
        let url = server
            .as_ref()
            .map(|s| s.url().to_string())
            .map_err(Clone::clone);
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
        let url = url.unwrap();
        assert!(!url.contains(&format!(":{busy}/")), "{url}");
        assert_eq!(spawned, 2);
    }

    #[test]
    fn trigger_bits_decode() {
        assert_eq!(
            trigger_shape(2 | 4 | 16 | 1),
            ("BEFORE".into(), vec!["INSERT".into(), "UPDATE".into()])
        );
        assert_eq!(trigger_shape(8), ("AFTER".into(), vec!["DELETE".into()]));
        assert_eq!(
            trigger_shape(64 | 4 | 1),
            ("INSTEAD OF".into(), vec!["INSERT".into()])
        );
    }
}
