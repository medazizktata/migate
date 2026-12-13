//! Against a real throwaway MySQL container: every kind the reader claims, read from a schema built to exercise each
//! one, and what the sandbox counts, copies and lists outside the model.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use migate_core::engine::Sandbox;
use migate_core::schema::{Detail, IndexPart, Kind, Object, Snapshot, TypeFamily};
use migate_engine_mysql::{IMAGE, Server};

/// A run folder removed when the test ends (after the server, which is declared later and dropped first).
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "migate-mysql-test-{}-{}",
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

/// Run `sql` with the server's own client, as a project's command would through `{mysql}`.
fn mysql(server: &Server, sql: &str) {
    let mut child = Command::new("sh")
        .args(["-c", &server.client()])
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), sql.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const SCHEMA: &str = r#"
create table users (
  id int unsigned auto_increment primary key,
  email varchar(200) not null collate utf8mb4_bin,
  bio text,
  mood enum('sad', 'it''s ok', 'happy') default 'sad',
  tags set('a', 'b'),
  price decimal(10, 2) check (price >= 0),
  data json,
  seen datetime(3) default current_timestamp(3) on update current_timestamp(3),
  twice decimal(12, 2) generated always as (price * 2) stored,
  shout varchar(200) as (upper(email)) virtual,
  unique key users_email (email),
  unique key bio_prefix (bio(10)),
  key by_shout_desc (shout desc),
  key by_lower ((lower(email))),
  fulltext key bio_words (bio),
  constraint loose check (char_length(email) > 0) not enforced
);
create table posts (
  id bigint primary key,
  author int unsigned,
  title varchar(100) not null,
  constraint posts_author foreign key (author) references users (id) on delete cascade on update restrict
);
create view recent as select id, title from posts where id > 10 with check option;
create trigger lower_email before insert on users for each row set new.email = lower(new.email);
create function plus(a int, b int) returns int deterministic return a + b;
create procedure touch(in p_id int, out p_n int) select count(*) into p_n from users where id = p_id;
create database other;
create table other.notes (id int primary key);
"#;

fn find<'a>(snap: &'a Snapshot, kind: Kind, parent: Option<&str>, name: &str) -> &'a Object {
    snap.objects()
        .iter()
        .find(|o| o.kind() == kind && o.parent.as_deref() == parent && o.name == name)
        .unwrap_or_else(|| panic!("no {kind:?} {name} under {parent:?} in {snap:#?}"))
}

#[test]
fn every_kind_the_reader_claims_is_read() {
    let dir = Dir::new();
    let server = Server::container(&dir.0, IMAGE).unwrap();
    mysql(&server, SCHEMA);
    let snap = server.snapshot().unwrap();
    assert_eq!(snap.engine(), "mysql");
    assert!(
        snap.engine_version().unwrap().starts_with("8.4"),
        "{snap:?}"
    );

    for ns in ["migate", "other"] {
        assert_eq!(find(&snap, Kind::Namespace, None, ns).namespace, ns);
    }
    assert_eq!(find(&snap, Kind::Table, None, "notes").namespace, "other");
    let column = |name: &str| match &find(&snap, Kind::Column, Some("users"), name).detail {
        Detail::Column(c) => c.clone(),
        _ => unreachable!(),
    };
    let id = column("id");
    assert!(id.identity && !id.nullable && id.ordinal == 0);
    assert_eq!(id.data_type.raw, "int unsigned");
    assert_eq!(id.data_type.family, TypeFamily::Integer);
    let email = column("email");
    assert_eq!(
        (email.data_type.family, email.data_type.length),
        (TypeFamily::Text, Some(200))
    );
    assert_eq!(email.collation.as_deref(), Some("utf8mb4_bin"));
    let price = column("price");
    assert_eq!(
        (price.data_type.precision, price.data_type.scale),
        (Some(10), Some(2))
    );
    // A literal default is quoted, an expression kept, and ON UPDATE goes with it.
    assert_eq!(column("mood").default.as_deref(), Some("'sad'"));
    assert_eq!(column("mood").data_type.family, TypeFamily::Enum);
    assert_eq!(
        column("seen").default.as_deref(),
        Some("CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3)")
    );
    assert_eq!(column("data").data_type.family, TypeFamily::Json);
    let twice = column("twice").generated.unwrap();
    assert!(
        twice.stored && twice.expression.contains("price"),
        "{twice:?}"
    );
    assert!(!column("shout").generated.unwrap().stored);
    assert_eq!(column("bio").default, None);

    for (name, values) in [
        ("users.mood", vec!["sad", "it's ok", "happy"]),
        ("users.tags", vec!["a", "b"]),
    ] {
        assert_eq!(
            find(&snap, Kind::Enum, None, name).detail,
            Detail::Enum {
                values: values.into_iter().map(String::from).collect()
            }
        );
    }

    assert_eq!(
        find(&snap, Kind::PrimaryKey, Some("users"), "PRIMARY").detail,
        Detail::PrimaryKey {
            columns: vec!["id".into()]
        }
    );
    assert_eq!(
        find(&snap, Kind::Unique, Some("users"), "users_email").detail,
        Detail::Unique {
            columns: vec!["email".into()],
            nulls_not_distinct: false
        }
    );
    // A unique key on a prefix constrains less than the column: an index, its part an expression.
    let Detail::Index(prefix) = &find(&snap, Kind::Index, Some("users"), "bio_prefix").detail
    else {
        unreachable!()
    };
    assert!(prefix.unique);
    assert_eq!(
        prefix.parts,
        [IndexPart::Expression {
            sql: "`bio`(10)".into(),
            descending: false
        }]
    );
    let index = |name: &str| match &find(&snap, Kind::Index, Some("users"), name).detail {
        Detail::Index(i) => i.clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        index("by_shout_desc").parts,
        [IndexPart::Column {
            name: "shout".into(),
            descending: true
        }]
    );
    assert!(
        matches!(&index("by_lower").parts[..], [IndexPart::Expression { sql, .. }] if sql.contains("lower"))
    );
    assert_eq!(index("bio_words").method.as_deref(), Some("fulltext"));
    // MySQL indexes a foreign key's columns itself.
    assert!(
        snap.objects()
            .iter()
            .any(|o| o.kind() == Kind::Index && o.parent.as_deref() == Some("posts")),
        "{snap:#?}"
    );

    // NOT ENFORCED: MySQL refuses no write against it, so it is no constraint and not in the snapshot.
    assert!(
        !snap
            .objects()
            .iter()
            .any(|o| o.kind() == Kind::Check && o.name == "loose"),
        "{snap:#?}"
    );
    assert!(
        snap.objects().iter().any(|o| matches!(
            &o.detail,
            Detail::Check { expression, validated: true } if expression.contains("price")
        )),
        "{snap:#?}"
    );
    let Detail::ForeignKey(fk) =
        &find(&snap, Kind::ForeignKey, Some("posts"), "posts_author").detail
    else {
        unreachable!()
    };
    assert_eq!(
        (
            &fk.columns[..],
            fk.ref_table.as_str(),
            &fk.ref_columns[..],
            fk.on_delete.as_str(),
            fk.on_update.as_str()
        ),
        (
            &["author".to_string()][..],
            "users",
            &["id".to_string()][..],
            "CASCADE",
            "RESTRICT"
        )
    );
    let Detail::View { definition, .. } = &find(&snap, Kind::View, None, "recent").detail else {
        unreachable!()
    };
    assert!(
        definition.contains("`posts`") && definition.ends_with("WITH CASCADED CHECK OPTION"),
        "{definition}"
    );
    let Detail::Trigger {
        timing,
        events,
        definition,
        ..
    } = &find(&snap, Kind::Trigger, Some("users"), "lower_email").detail
    else {
        unreachable!()
    };
    assert_eq!(
        (timing.as_str(), &events[..]),
        ("BEFORE", &["INSERT".to_string()][..])
    );
    assert!(definition.contains("lower(new.email)"), "{definition}");
    let Detail::Routine {
        arguments,
        signature,
        returns,
        security_definer,
        definition_sha256,
    } = &find(&snap, Kind::Routine, None, "plus").detail
    else {
        unreachable!()
    };
    assert_eq!(
        (arguments.as_str(), signature.as_str(), returns.as_str()),
        ("int, int", "a int, b int", "int")
    );
    assert!(*security_definer && definition_sha256.len() == 64);
    let Detail::Routine {
        signature, returns, ..
    } = &find(&snap, Kind::Routine, None, "touch").detail
    else {
        unreachable!()
    };
    assert_eq!(
        (signature.as_str(), returns.as_str()),
        ("IN p_id int, OUT p_n int", "")
    );

    // Read twice, the same: a before/after diff on one server sees only what changed.
    assert_eq!(server.snapshot().unwrap(), snap);
}

#[test]
fn rows_values_and_the_copy_put_back() {
    let dir = Dir::new();
    let server = Server::container(&dir.0, IMAGE).unwrap();
    mysql(
        &server,
        "create table t (id int primary key, a varchar(10) collate utf8mb4_0900_ai_ci, b int);\n\
         insert into t values (1, 'x', null), (2, 'X', 5), (3, null, null);\n\
         create table kept (id int);\ncreate view v as select id from t;",
    );
    let db = server.open("").unwrap();
    let rows = db.row_counts().unwrap();
    assert_eq!(rows.get("migate.t"), Some(&3), "{rows:?}");
    let values = db.value_counts().unwrap();
    assert_eq!(
        (
            values["migate.t.id"],
            values["migate.t.a"],
            values["migate.t.b"]
        ),
        (3, 2, 1)
    );
    let digests = db.value_digests().unwrap();
    assert_eq!(digests.len(), 4, "{digests:?}");
    assert_eq!(db.count_rows("select id from t where id > 1").unwrap(), 2);

    db.set_aside().unwrap();
    // 'x' and 'X' compare equal here: a value replaced by its equal still changes the digest.
    mysql(
        &server,
        "update t set a = 'X' where id = 1;\ndelete from t where id = 3;\ncreate table extra (id int);\n\
         create user app identified by 'app-secret';",
    );
    let changed = db.value_digests().unwrap();
    assert_ne!(changed["migate.t.a"], digests["migate.t.a"]);
    assert_eq!(db.row_counts().unwrap()["migate.t"], 2);
    db.put_back().unwrap();
    assert_eq!(db.row_counts().unwrap()["migate.t"], 3);
    assert_eq!(db.value_digests().unwrap(), digests);
    assert!(!db.row_counts().unwrap().contains_key("migate.extra"));
    // The account made since the copy is gone, so migrating again can create it again.
    mysql(&server, "create user app identified by 'app-secret';");

    db.drop_all_but("SELECT id FROM kept").unwrap();
    let left: BTreeSet<String> = db.row_counts().unwrap().into_keys().collect();
    assert_eq!(left, BTreeSet::from(["migate.kept".to_string()]));
    assert!(
        !server
            .snapshot()
            .unwrap()
            .objects()
            .iter()
            .any(|o| o.kind() == Kind::View),
        "the view stayed"
    );
}

#[test]
fn what_the_model_does_not_cover_privileges_and_the_target_version() {
    let dir = Dir::new();
    let server = Server::container(&dir.0, IMAGE).unwrap();
    mysql(
        &server,
        "create table t (id int primary key, at timestamp null on update current_timestamp, \
         key k (id) invisible) engine = MyISAM;\n\
         create event nightly on schedule every 1 day do delete from t;\n\
         create user app identified by 'app-secret';\n\
         grant select, insert on migate.t to app;\ngrant select on migate.* to app;\n\
         grant update (id) on migate.t to app;",
    );
    let db = server.open("").unwrap();
    let unmodelled = db.unmodelled().unwrap();
    for key in [
        "event migate.nightly",
        "table options migate.t",
        "invisible index migate.t.k",
        "on update migate.t.at",
        "database options migate",
    ] {
        assert!(unmodelled.contains_key(key), "{key}: {unmodelled:#?}");
    }
    assert!(unmodelled["table options migate.t"].contains("MyISAM"));

    let privileges = db.privileges().unwrap();
    let held = |kind: &str, object: &str, privilege: &str| {
        privileges.iter().any(|p| {
            p.kind == kind
                && p.object == object
                && p.grantee == "'app'@'%'"
                && p.privilege == privilege
        })
    };
    assert!(held("table", "migate.t", "INSERT"), "{privileges:#?}");
    assert!(held("schema", "migate", "SELECT"), "{privileges:#?}");
    assert!(held("column", "migate.t.id", "UPDATE"), "{privileges:#?}");
    assert!(!privileges.iter().any(|p| p.grantee.contains("root")));
    // A table-level revoke leaves the database-level grant: still allowed, so not lost.
    mysql(&server, "revoke select, insert on migate.t from app;");
    let after = db.privileges().unwrap();
    let lost: Vec<_> = privileges.difference(&after).collect();
    assert_eq!(lost.len(), 1, "{lost:#?}");
    assert_eq!(lost[0].privilege, "INSERT");
    assert!(
        after
            .iter()
            .any(|p| p.kind == "table" && p.object == "migate.t" && p.privilege == "SELECT")
    );

    assert_eq!(db.target_gap("8.4").unwrap(), None);
    assert_eq!(db.target_gap("8").unwrap(), None);
    let gap = db.target_gap("8.0").unwrap().unwrap();
    assert_eq!(gap.rule, "MG806");
    assert!(gap.message.contains("mysql:8.0"), "{}", gap.message);
    assert!(db.target_gap("eight").is_err());
    assert_eq!(server.newer_syntax("select 1", "8.0").unwrap(), None);
}
