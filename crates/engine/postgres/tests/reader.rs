//! Against a real throwaway Postgres: every kind the reader claims, read from a schema built to exercise each one.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use migate_core::engine::Sandbox;
use migate_core::schema::{Detail, IndexPart, Kind, Object, Snapshot, TypeFamily};
use migate_engine_postgres::Server;

/// A run folder removed when the test ends (after the server, which is declared later and dropped first).
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "migate-pg-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn psql(server: &Server, sql: &str) {
    let out = Command::new("psql")
        .args([
            "-X",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "-d",
            server.url(),
            "-c",
            sql,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const SCHEMA: &str = r#"
create schema shop;
create type shop.mood as enum ('sad', 'ok', 'happy');
create sequence shop.invoice_no;
create table shop.users (
  id bigint generated always as identity primary key,
  email varchar(320) not null unique,
  name text collate "C",
  price numeric(10, 2) check (price > 0),
  mood shop.mood default 'ok',
  slug text generated always as (lower(name)) stored
);
create table shop.orders (
  id serial primary key,
  user_id bigint references shop.users (id) on delete cascade deferrable initially deferred,
  total numeric,
  note text
);
alter table shop.orders add constraint orders_total_check check (total >= 0) not valid;
alter table shop.orders add constraint orders_user_strict foreign key (user_id) references shop.users (id) match full not valid;
create index orders_note_lower on shop.orders (lower(note) desc, id) where note is not null;
create unique index orders_note_strict on shop.orders (note) nulls not distinct;
alter table shop.orders add constraint orders_id_note_strict unique nulls not distinct (id, note);
create view shop.big_orders as select id, total from shop.orders where total > 100;
create materialized view shop.order_totals as select user_id, sum(total) as s from shop.orders group by user_id;
create function shop.touch() returns trigger language plpgsql as $$ begin new.note := coalesce(new.note, ''); return new; end $$;
create function shop.add(a int, b int) returns int language sql as 'select a + b';
create function shop.add(a int, b int, c int default 0) returns int language sql as 'select a + b + c';
create trigger orders_touch before insert or update on shop.orders for each row execute function shop.touch();
"#;

fn get<'a>(s: &'a Snapshot, kind: Kind, parent: Option<&str>, name: &str) -> &'a Object {
    s.get(kind, "shop", parent, name)
        .unwrap_or_else(|| panic!("missing {kind:?} {parent:?}.{name}"))
}

fn col(s: &Snapshot, table: &str, name: &str) -> migate_core::schema::Column {
    match &get(s, Kind::Column, Some(table), name).detail {
        Detail::Column(c) => c.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_server_refuses_a_connection_without_its_password() {
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    let connect = |url: &str| {
        Command::new("psql")
            .args(["-X", "-A", "-t", "-d", url, "-c", "select 1"])
            .env_remove("PGPASSWORD")
            .env("PGPASSFILE", "/dev/null")
            .output()
            .unwrap()
    };
    assert!(connect(server.url()).status.success());
    let host = server.url().split_once('@').unwrap().1;
    let without = format!("postgresql://postgres@{host}");
    let refused = connect(&without);
    assert!(!refused.status.success(), "{without} connected");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("password"), "{said}");
}

#[test]
fn every_kind_is_read_from_a_real_server() {
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    psql(&server, SCHEMA);
    let s = server.snapshot().unwrap();
    assert_eq!(s.engine(), "postgres");
    let version = s.engine_version().unwrap();
    assert!(
        version.split('.').next().unwrap().parse::<u32>().unwrap() >= 15,
        "{version}"
    );

    let id = col(&s, "users", "id");
    assert!(id.identity && !id.nullable);
    let email = col(&s, "users", "email");
    assert_eq!(
        (email.data_type.family, email.data_type.length),
        (TypeFamily::Text, Some(320))
    );
    assert_eq!(col(&s, "users", "name").collation.as_deref(), Some("C"));
    let price = col(&s, "users", "price");
    assert_eq!(
        (price.data_type.precision, price.data_type.scale),
        (Some(10), Some(2))
    );
    let mood = col(&s, "users", "mood");
    assert_eq!(mood.data_type.family, TypeFamily::Enum);
    assert_eq!(mood.default.as_deref(), Some("'ok'::shop.mood"));
    let slug = col(&s, "users", "slug");
    let generated = slug.generated.unwrap();
    assert!(
        generated.stored && generated.expression.contains("lower"),
        "{generated:?}"
    );
    assert!(
        col(&s, "orders", "id").identity,
        "serial counts as identity"
    );
    assert_eq!(col(&s, "orders", "note").ordinal, 3);

    assert!(
        matches!(&get(&s, Kind::PrimaryKey, Some("users"), "users_pkey").detail,
        Detail::PrimaryKey { columns } if columns == &["id"])
    );
    assert!(
        matches!(&get(&s, Kind::Unique, Some("users"), "users_email_key").detail,
        Detail::Unique { columns, nulls_not_distinct: false } if columns == &["email"])
    );
    assert!(matches!(
        &get(&s, Kind::Unique, Some("orders"), "orders_id_note_strict").detail,
        Detail::Unique {
            nulls_not_distinct: true,
            ..
        }
    ));
    assert!(matches!(
        &get(&s, Kind::Index, Some("orders"), "orders_note_strict").detail,
        Detail::Index(i) if i.unique && i.nulls_not_distinct
    ));
    match &get(&s, Kind::Check, Some("orders"), "orders_total_check").detail {
        Detail::Check {
            expression,
            validated,
        } => {
            assert_eq!(
                (expression.as_str(), *validated),
                ("total >= 0::numeric", false)
            );
        }
        other => panic!("{other:?}"),
    }
    match &get(&s, Kind::ForeignKey, Some("orders"), "orders_user_id_fkey").detail {
        Detail::ForeignKey(fk) => {
            assert_eq!(
                (
                    fk.ref_namespace.as_str(),
                    fk.ref_table.as_str(),
                    fk.ref_columns.as_slice(),
                    fk.on_delete.as_str()
                ),
                ("shop", "users", &["id".to_string()][..], "CASCADE")
            );
            assert!(fk.deferrable && fk.initially_deferred && fk.validated && !fk.match_full);
        }
        other => panic!("{other:?}"),
    }
    match &get(&s, Kind::ForeignKey, Some("orders"), "orders_user_strict").detail {
        Detail::ForeignKey(fk) => assert!(!fk.validated && !fk.deferrable && fk.match_full),
        other => panic!("{other:?}"),
    }
    match &get(&s, Kind::Index, Some("orders"), "orders_note_lower").detail {
        Detail::Index(i) => {
            assert!(!i.unique);
            assert_eq!(i.method.as_deref(), Some("btree"));
            assert_eq!(i.predicate.as_deref(), Some("note IS NOT NULL"));
            assert_eq!(
                i.parts,
                vec![
                    IndexPart::Expression {
                        sql: "lower(note)".into(),
                        descending: true
                    },
                    IndexPart::Column {
                        name: "id".into(),
                        descending: false
                    },
                ]
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(
        s.get(Kind::Index, "shop", Some("users"), "users_email_key")
            .is_none(),
        "constraint indexes are the constraint"
    );
    assert!(matches!(
        &get(&s, Kind::View, None, "big_orders").detail,
        Detail::View {
            materialized: false,
            ..
        }
    ));
    assert!(matches!(
        &get(&s, Kind::View, None, "order_totals").detail,
        Detail::View {
            materialized: true,
            ..
        }
    ));
    match &get(&s, Kind::Trigger, Some("orders"), "orders_touch").detail {
        Detail::Trigger { timing, events, .. } => {
            assert_eq!(
                (timing.as_str(), events.as_slice()),
                ("BEFORE", &["INSERT".to_string(), "UPDATE".to_string()][..])
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(
        s.get(Kind::Routine, "shop", None, "add(a integer, b integer)")
            .is_some()
    );
    assert!(matches!(
        &get(&s, Kind::Routine, None, "add(a integer, b integer, c integer)").detail,
        Detail::Routine { signature, returns, .. }
            if signature == "a integer, b integer, c integer DEFAULT 0" && returns == "integer"
    ));
    assert!(matches!(&get(&s, Kind::Enum, None, "mood").detail,
        Detail::Enum { values } if values == &["sad", "ok", "happy"]));
    assert!(matches!(
        &get(&s, Kind::Sequence, None, "invoice_no").detail,
        Detail::Sequence { owned_by: None, .. }
    ));
    assert!(
        matches!(&get(&s, Kind::Sequence, None, "orders_id_seq").detail,
        Detail::Sequence { owned_by: Some(o), .. } if o == "orders.id")
    );
    assert!(
        s.get(Kind::Sequence, "shop", None, "users_id_seq")
            .is_none(),
        "an identity's own sequence is the column's"
    );
}

#[test]
fn the_database_port_counts_and_empties_a_real_server() {
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    psql(
        &server,
        "create table history (name text); insert into history values ('0001'), ('0002');
                   create table users (id int); insert into users values (1), (2), (3);
                   create view v as select id from users;",
    );
    let db = server.open("select name from history").unwrap();
    assert_eq!(db.count_rows("select name from history").unwrap(), 2);
    let counts = db.row_counts().unwrap();
    assert_eq!(
        (counts.get("public.users"), counts.get("public.history")),
        (Some(&3), Some(&2))
    );
    assert!(db.count_rows("select * from missing").is_err());
    db.drop_all_but("select name from history").unwrap();
    let left = server.snapshot().unwrap();
    let tables: Vec<&str> = left
        .objects()
        .iter()
        .filter(|o| o.kind() == Kind::Table)
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(tables, ["history"]);
    assert!(left.objects().iter().all(|o| o.kind() != Kind::View));
    assert_eq!(server.placeholders()[0].0, "url");
}

#[test]
fn a_dropped_server_is_gone() {
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    let pid = server.pid().unwrap();
    drop(server);
    let alive = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .unwrap()
        .success();
    assert!(!alive, "postgres {pid} still running");
}

#[test]
fn a_stale_pid_file_never_stops_another_process() {
    // A killed run's folder whose recorded server is gone, its process id now someone else's.
    let dir = Dir::new();
    let mut other = Command::new("sleep").arg("30").spawn().unwrap();
    std::fs::create_dir_all(dir.0.join("pgdata")).unwrap();
    std::fs::write(
        dir.0.join("pgdata/postmaster.pid"),
        format!("{}\n", other.id()),
    )
    .unwrap();
    migate_engine_postgres::stop_left_server(&dir.0);
    assert!(
        other.try_wait().unwrap().is_none(),
        "an unrelated process was stopped"
    );
    other.kill().unwrap();
    other.wait().unwrap();
}

#[test]
fn objects_outside_the_model_are_listed_not_dropped() {
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    psql(
        &server,
        "create extension if not exists btree_gist;
         create table rooms (id int primary key, during tstzrange, owner text,
           exclude using gist (id with =, during with &&));
         create domain email as text check (value like '%@%');
         create type pair as (a int, b int);
         create type floatrange as range (subtype = float8);
         create aggregate total(int) (sfunc = int4pl, stype = int);
         create materialized view busy as select id from rooms;
         create index busy_id on busy (id);
         create view rooms_v as select * from rooms;
         create function noop() returns trigger language plpgsql as $$ begin return null; end $$;
         create trigger rooms_v_ins instead of insert on rooms_v for each row execute function noop();
         create rule rooms_log as on update to rooms do also select 1;
         create policy own on rooms using (owner = current_user);
         alter table rooms enable row level security;
         create statistics rooms_st on id, owner from rooms;
         create collation ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
         create table child () inherits (rooms);
         create index rooms_owner_inc on rooms (owner) include (during);
         create role reader_role; grant select on rooms to reader_role;
         create role member_role; grant reader_role to member_role;
         create role via_member; grant member_role to via_member;
         create role no_inherit noinherit; grant reader_role to no_inherit;",
    );
    let db = server.open("select 1").unwrap();
    let got = db.unmodelled().unwrap();
    for key in [
        "exclusion constraint public.rooms.rooms_id_during_excl",
        "domain public.email",
        "composite type public.pair",
        "range type public.floatrange",
        "aggregate public.total(integer)",
        "index on a materialized view public.busy.busy_id",
        "trigger on a view public.rooms_v.rooms_v_ins",
        "rule public.rooms.rooms_log",
        "row-level security public.rooms",
        "policy public.rooms.own",
        "statistics public.rooms_st",
        "collation public.ci",
        "inheritance public.child",
        "index with INCLUDE columns public.rooms.rooms_owner_inc",
    ] {
        assert!(
            got.contains_key(key),
            "missing {key}: {:#?}",
            got.keys().collect::<Vec<_>>()
        );
    }
    // Grants are judged (MG211), not listed: each privilege with the defaults filled in, superusers left out.
    assert!(!got.keys().any(|k| k.starts_with("grants")), "{got:#?}");
    let privileges = db.privileges().unwrap();
    let has = |kind: &str, object: &str, grantee: &str, privilege: &str| {
        privileges.iter().any(|p| {
            p.kind == kind && p.object == object && p.grantee == grantee && p.privilege == privilege
        })
    };
    assert!(
        has("table", "public.rooms", "reader_role", "SELECT"),
        "{privileges:#?}"
    );
    // Inherited through one membership or two; a NOINHERIT member must SET ROLE first, so it holds nothing itself.
    assert!(
        has("table", "public.rooms", "member_role", "SELECT")
            && has("table", "public.rooms", "via_member", "SELECT")
            && !has("table", "public.rooms", "no_inherit", "SELECT"),
        "{privileges:#?}"
    );
    assert!(
        has("routine", "public.noop()", "PUBLIC", "EXECUTE"),
        "{privileges:#?}"
    );
    assert!(
        has("schema", "public", "PUBLIC", "USAGE"),
        "{privileges:#?}"
    );
    assert!(
        !privileges.iter().any(|p| p.grantee == "postgres"),
        "{privileges:#?}"
    );
    let s = server.snapshot().unwrap();
    let routines: Vec<&str> = s
        .objects()
        .iter()
        .filter(|o| o.kind() == Kind::Routine)
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(
        routines,
        ["noop()"],
        "a range type's constructors are the type's, not the project's"
    );
    let _ = Command::new("psql")
        .args([
            "-X",
            "-q",
            "-d",
            server.url(),
            "-c",
            "drop owned by reader_role; drop role reader_role",
        ])
        .output();
}

#[test]
fn an_extensions_tables_and_what_hangs_off_them_are_the_extensions() {
    // pg_cron's cron.job has keys, a trigger, a policy and grants: none of it is the project's. ALTER EXTENSION ADD
    // makes a table an extension's member as an extension's install script does.
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    psql(
        &server,
        "create table jobs (id int primary key, name text unique, owner text check (owner <> ''));
         create index jobs_owner on jobs (owner) include (name);
         create function noop() returns trigger language plpgsql as $$ begin return null; end $$;
         create trigger jobs_changed after insert on jobs execute function noop();
         alter table jobs enable row level security;
         create policy own on jobs using (owner = current_user);
         create role job_reader; grant select on jobs to job_reader; grant select (name) on jobs to job_reader;
         insert into jobs values (1, 'nightly', 'me');
         alter extension plpgsql add table jobs;",
    );
    let db = server.open("select 1").unwrap();
    let snapshot = format!("{:?}", server.snapshot().unwrap());
    assert!(snapshot.contains("noop()"), "{snapshot}");
    assert!(!snapshot.contains("jobs"), "{snapshot}");
    let unmodelled = db.unmodelled().unwrap();
    assert!(
        !unmodelled.keys().any(|k| k.contains("jobs")),
        "{unmodelled:#?}"
    );
    let privileges = db.privileges().unwrap();
    assert!(
        !privileges.iter().any(|p| p.object.contains("jobs")),
        "{privileges:#?}"
    );
    let counts = db.row_counts().unwrap();
    assert!(!counts.keys().any(|k| k.contains("jobs")), "{counts:#?}");
}

#[test]
fn a_server_slow_to_stop_is_stopped_without_leaving_its_shared_memory() {
    // A fast shutdown that hangs (its checkpointer stopped) ends in an immediate one, which still frees the server's
    // segment; SIGKILL would leave it behind, and macOS allows 32 in all.
    let dir = Dir::new();
    let server = Server::start(
        &dir.0,
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &Default::default(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    let pid_file = std::fs::read_to_string(dir.0.join("pgdata/postmaster.pid")).unwrap();
    let segment = pid_file
        .lines()
        .nth(6)
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap()
        .to_string();
    let ps = Command::new("ps")
        .args(["-Ao", "pid=,ppid=,command="])
        .output()
        .unwrap();
    let postmaster = server.pid().unwrap().to_string();
    let checkpointer = String::from_utf8_lossy(&ps.stdout)
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|f| f.get(1) == Some(&postmaster.as_str()) && f.contains(&"checkpointer"))
        .map(|f| f[0].to_string())
        .expect("the server's checkpointer");
    assert!(
        Command::new("kill")
            .args(["-STOP", &checkpointer])
            .status()
            .unwrap()
            .success()
    );
    let started = std::time::Instant::now();
    drop(server);
    assert!(
        started.elapsed() >= std::time::Duration::from_secs(10),
        "the fast shutdown did not hang"
    );
    let ipcs = Command::new("ipcs").arg("-m").output().unwrap();
    assert!(
        !String::from_utf8_lossy(&ipcs.stdout)
            .split_whitespace()
            .any(|w| w == segment),
        "segment {segment} left behind"
    );
}
