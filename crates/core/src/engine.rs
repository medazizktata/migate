//! The engine port: what a run needs from a database engine. Engines (SQLite, Postgres, later others) plug in by
//! implementing these traits; the runner never names one. Declarations only: the I/O lives in each engine crate.

use std::collections::BTreeMap;

use crate::Finding;
use crate::schema::Snapshot;

/// The categories of [`Database::unmodelled`] keys the core judges by name, each followed by a space and the object's
/// name; the rest it reports alike.
pub mod category {
    /// A row-level security policy, `policy <namespace.table.policy>`.
    pub const POLICY: &str = "policy";
    /// Row-level security turned on for a table, `row-level security <namespace.table>`.
    pub const ROW_LEVEL_SECURITY: &str = "row-level security";
    /// A partition of a partitioned table, `partition <namespace.table>`, defined by its parent's name first.
    pub const PARTITION: &str = "partition";
    /// An index on a materialized view, `index on a materialized view <namespace.view.index>`, defined by its
    /// `CREATE [UNIQUE] INDEX` statement.
    pub const VIEW_INDEX: &str = "index on a materialized view";
    /// An index with `INCLUDE` columns, `index with INCLUDE columns <namespace.table.index>`, defined the same way.
    pub const INCLUDE_INDEX: &str = "index with INCLUDE columns";
}

/// The SQL an engine speaks. What a migration tool writes per engine (its history query, its migrate command) is
/// chosen by it, so a flavour that speaks another engine's dialect (MariaDB, MySQL's) needs no branch of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
    Mysql,
}

/// What an engine does that the rules depend on: they ask this, never the engine's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features {
    pub dialect: Dialect,
    /// DDL runs inside the transaction a migration tool opens, so a COMMIT in a migration ends it early (MG807). Not
    /// MySQL, which commits each DDL statement on its own.
    pub transactional_ddl: bool,
    /// `json` has no equality operator, so a query comparing whole rows fails once a table has one (MG220).
    pub json_without_equality: bool,
    /// Squawk lints this engine's SQL (MG820).
    pub squawk: bool,
    /// The statements a running app keeps prepared can be planned again after the migrations (MG814).
    pub replans_prepared: bool,
    /// `migate rehearse` runs on a copy of production on this engine.
    pub rehearsal: bool,
}

/// One throwaway database for one run. Dropping it removes the database (and stops its server, if it has one).
pub trait Sandbox {
    /// Placeholders the project's commands may use, by name: `db` for a database file, `url` for a server (and
    /// `psql`, the server's own client).
    fn placeholders(&self) -> Vec<(&'static str, String)>;

    /// The database the migrate command wrote, or why there is none (it most likely wrote somewhere else). `history`
    /// is the migrator's history query, for engines that must pick the database among several candidates.
    fn open(&self, history: &str) -> Result<Box<dyn Database + '_>, String>;

    /// Syntax in a migration's `sql` that the engine version production runs (`target`, from `target_version`)
    /// rejects: (line, feature, the first version that runs it). `None` for an engine that runs the migrations on
    /// that very version instead of reading them, so no migration needs scanning. An error when `target` names no
    /// version of this engine.
    fn newer_syntax(&self, sql: &str, target: &str) -> Result<Option<Syntax>, String>;

    /// Make every session started from now on run in `zone` (an IANA name such as `UTC`). Nothing to do for an engine
    /// whose commands take the zone from their environment (`TZ`, SQLite), or a server migate did not create.
    fn set_time_zone(&self, _zone: &str) -> Result<(), String> {
        Ok(())
    }

    /// End the database's life the way its owner said (a copy's `destroy`), and say if that failed: a copy left behind
    /// may hold production's data. Dropping the sandbox does it too, as a last resort that can only warn.
    fn finish(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Syntax a target engine version rejects: (line, feature, the first version that runs it).
pub type Syntax = Vec<(u32, String, String)>;

/// A sequence a column takes its values from, whose next value is one the column already holds: the running app's
/// inserts collide with existing keys, or duplicate them where there is no key (MG604).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SequenceBehind {
    /// `namespace.sequence`.
    pub sequence: String,
    /// `namespace.table.column`.
    pub column: String,
    pub next: i64,
    pub max: i64,
}

/// A table's place in logical replication: what its subscribers receive, and whether the engine lets it change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replication {
    /// `namespace.table`.
    pub table: String,
    /// The publications that publish it, sorted.
    pub publications: Vec<String>,
    /// The columns those publications send, sorted: every column, or those a column list names.
    pub columns: Vec<String>,
    /// `REPLICA IDENTITY FULL`: a subscriber gets every column of an updated or deleted row's old version.
    pub full: bool,
    /// In a publication of updates or deletes with no replica identity: the engine refuses each UPDATE and DELETE on
    /// it (MG213).
    pub refused: bool,
}

/// What re-writing the rows a table holds, each unchanged and under its own id, shows about one of its triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerProbe {
    /// `refused` of the `checked` rows (out of `held`) were refused; `message` is the first refusal.
    Refused {
        refused: u64,
        checked: u64,
        held: u64,
        message: String,
    },
    /// None of the `checked` rows (out of `held`) was refused.
    Accepted { checked: u64, held: u64 },
    /// The table holds no row to judge it by.
    NoRows,
    /// The rows could not judge it, and why.
    Unknown(String),
}

/// The migrated database, as the run reads and changes it.
pub trait Database {
    fn snapshot(&self) -> Result<Snapshot, String>;
    /// How many rows `sql` returns (the migrator's history query).
    fn count_rows(&self, sql: &str) -> Result<usize, String>;
    /// The first column of `sql`'s rows as text, without NULLs (the migrator's history query: what ran, by name).
    fn first_column(&self, sql: &str) -> Result<Vec<String>, String>;
    /// Every table's row count, by `namespace.table`.
    fn row_counts(&self) -> Result<BTreeMap<String, u64>, String>;
    /// Every column's count of non-NULL values, by `namespace.table.column`: what a migration can blank without losing
    /// a row.
    fn value_counts(&self) -> Result<BTreeMap<String, u64>, String>;
    /// A fingerprint of every column's values, by `namespace.table.column`, that changes when any value does: what a
    /// migration overwrites in place without losing a row or a value (MG106). Empty for an engine that does not tell.
    fn value_digests(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
    /// Why this reader may misread the database, if it might: the database was last written by a newer engine
    /// version than the one reading it.
    fn newer_writer(&self) -> Option<String>;
    /// When the migrations ran on a different engine version than production's (`target`), what that leaves
    /// unchecked. Read right after the migrations, as [`Database::newer_writer`] is. A warning means nothing
    /// version-specific was checked, and the run cannot pass (exit 3); a note, that part was (SQLite's MG701 list).
    fn target_gap(&self, target: &str) -> Result<Option<Finding>, String>;
    /// What this engine never checks, whatever the migrations change: notes (MG801) on every run.
    fn not_checked(&self) -> Vec<Finding> {
        Vec::new()
    }
    /// `ident` as a quoted identifier in this engine's SQL.
    fn quote(&self, ident: &str) -> String {
        format!("\"{}\"", ident.replace('"', "\"\""))
    }
    /// Whether `trigger` on `table` would refuse any row the table holds if it were written again. Never writes to the
    /// database itself.
    fn probe_trigger(&self, table: &str, trigger: &str) -> Result<TriggerProbe, String>;
    /// Every ascending sequence a column owns whose next value is at or below that column's largest value. Empty for
    /// an engine without sequences.
    fn sequences_behind(&self) -> Result<Vec<SequenceBehind>, String>;
    /// Each table's storage, `namespace.table` -> a token that changes when the engine rewrites the table or rebuilds
    /// one of its indexes, and not when it changes the table in place. Empty for an engine that does not tell.
    fn table_storage(&self) -> Result<BTreeMap<String, String>, String>;
    /// Where the engine's write-ahead log stands, in bytes, so two readings give what was written between them. `None`
    /// for an engine without one.
    fn wal_position(&self) -> Result<Option<u64>, String>;
    /// The bytes the user tables take on disk, their indexes included. `None` for an engine that does not tell.
    fn table_bytes(&self) -> Result<Option<u64>, String>;
    /// Every table's place in logical replication. Empty for an engine without publications.
    fn replication(&self) -> Result<Vec<Replication>, String>;
    /// Each table's storage identity, `namespace.table` -> a token that changes when the table is dropped and created
    /// again (a rebuild, copy-and-swap) but not when it is altered. Empty for an engine where a rebuild cannot delete a
    /// child's rows on its own (PostgreSQL refuses to drop a referenced table without dropping the reference, which
    /// the schema diff reports).
    fn table_identities(&self) -> Result<BTreeMap<String, String>, String>;
    /// Every schema object's definition as the engine keeps it, `type name` -> its SQL text, for the syntax check on
    /// what migrations left behind when their own files cannot be read. Empty for an engine that keeps no such text
    /// or needs no such check.
    fn schema_sql(&self) -> Result<BTreeMap<String, String>, String>;
    /// Every object the schema model does not cover, as `category name` -> its definition text, so a change to one is
    /// reported as not checked rather than passing in silence.
    fn unmodelled(&self) -> Result<BTreeMap<String, String>, String>;
    /// Every privilege a non-superuser role holds on the project's objects, the engine's defaults included. Empty for
    /// an engine without privileges.
    fn privileges(&self)
    -> Result<std::collections::BTreeSet<crate::privilege::Privilege>, String>;
    /// Start recording the locks statements take on the tables there now, until [`Database::locks_taken`]. Does
    /// nothing on an engine where a waiting writer does not hold up the queries after it (SQLite).
    fn watch_locks(&self) -> Result<(), String>;
    /// The locks recorded since [`Database::watch_locks`] that block the app's writes, oldest first. Stops recording
    /// and removes what it left in the database.
    fn locks_taken(&self) -> Result<Vec<crate::lock::Lock>, String>;
    /// Drop every table and view not named in `keep` (a query, such as the history query). Throwaway databases only.
    fn drop_all_but(&self, keep: &str) -> Result<(), String>;
    /// Keep a copy of the database as it is now, for [`Database::put_back`]. Fails when it cannot copy it exactly.
    fn set_aside(&self) -> Result<(), String>;
    /// Replace the database with the copy [`Database::set_aside`] kept, undoing whatever ran since.
    fn put_back(&self) -> Result<(), String>;

    /// Start recording the statements sessions run, for [`Database::hold_statements`]. `false` when the engine cannot
    /// (nothing to record with), so the check is said not to have run.
    fn record_statements(&self) -> Result<bool, String> {
        Ok(false)
    }

    /// Prepare every statement recorded since [`Database::record_statements`] on a session that stays open, as a
    /// running app keeps its prepared statements across a deploy. `None` when nothing was recorded.
    fn hold_statements(&self) -> Result<Option<Box<dyn HeldStatements>>, String> {
        Ok(None)
    }
}

/// Statements a session prepared before the migrations, kept for re-planning after them.
pub trait HeldStatements {
    /// How many statements are held.
    fn len(&self) -> usize;
    /// Whether none is.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Plan each held statement again without running it: (statement, the engine's error) for each that no longer
    /// plans. Ends the session.
    fn replan(self: Box<Self>) -> Result<Vec<(String, String)>, String>;
}
