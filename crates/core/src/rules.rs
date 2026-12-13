//! The rule catalogue: permanent IDs, a short name, a description and the risk axes of every rule the core enforces
//! today (`docs/research/architecture.md` §6). IDs are never reused or renumbered.

use crate::Severity;

/// One rule's documentation, used by reporters (SARIF needs it for every rule it mentions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// What the change risks, as letters: `B` breaks the running (old) app, `L` locks, `D` loses data, `F` may fail on
    /// rows production already has. Empty for rules about migration files and the ledger, which decide their own level.
    pub axes: &'static str,
}

impl Rule {
    /// The level a schema rule reports at (§6.2): an error if it breaks the old app or loses data, a warning if it only
    /// locks or may fail on existing rows (the sandbox is empty, so it cannot know), otherwise a note.
    pub fn severity(&self) -> Severity {
        if self.axes.contains(['B', 'D']) {
            Severity::Error
        } else if self.axes.contains(['L', 'F']) {
            Severity::Warning
        } else {
            Severity::Note
        }
    }
}

pub const RULES: &[Rule] = &[
    Rule {
        id: "MG001",
        name: "applied-migration-edited",
        description: "A migration production already ran was edited. Production keeps the old version; add a new migration instead. Where the migration tool goes by versions (Drizzle's journal times), an applied migration whose version moved after the last one run is run again.",
        axes: "",
    },
    Rule {
        id: "MG002",
        name: "applied-migration-removed",
        description: "A migration production already ran was removed from the repository. Restore its file.",
        axes: "",
    },
    Rule {
        id: "MG003",
        name: "ledger-rewritten",
        description: "A ledger entry was rewritten or removed compared with the base branch, or added with another copy of a migration than the base branch holds. The ledger is append-only.",
        axes: "",
    },
    Rule {
        id: "MG004",
        name: "migration-out-of-order",
        description: "A pending migration sorts before the last one production ran. Depending on the migration tool it runs out of order or is silently skipped forever. Where the tool runs it anyway, a SQL migration that touches no table, index, sequence or view the migrations production ran after it touch is a note: run late, it meets what it would have met in order.",
        axes: "",
    },
    Rule {
        id: "MG005",
        name: "migration-graph-inconsistent",
        description: "The migration dependency graph has several heads or a missing parent.",
        axes: "",
    },
    Rule {
        id: "MG006",
        name: "duplicate-migration-version",
        description: "Several migrations share one version; some tools treat the second as already applied.",
        axes: "",
    },
    Rule {
        id: "MG007",
        name: "applied-migration-comment-edit",
        description: "Only comments or layout appear to have changed in a migration production already ran. An error like MG001: migate's reading of comments can be wrong, and a tool that checksums the whole file refuses to migrate. Revert the edit.",
        axes: "",
    },
    Rule {
        id: "MG010",
        name: "applied-migration-missing-from-repo",
        description: "Production's history records a migration the repository has no file for: it was applied from another branch, or its file was deleted. Found at release by `migate history`.",
        axes: "",
    },
    Rule {
        id: "MG011",
        name: "applied-outside-a-release",
        description: "Production ran a migration no release recorded in the ledger: someone migrated by hand, or a release forgot to record it. Found at release by `migate history`.",
        axes: "",
    },
    Rule {
        id: "MG012",
        name: "recorded-but-not-applied",
        description: "The ledger says production ran a migration its history does not hold: it was rolled back, or the ledger was written without it running. Found at release by `migate history`.",
        axes: "",
    },
    Rule {
        id: "MG101",
        name: "drop-table",
        description: "A table was dropped. The running app still reads and writes it, and its rows are gone. A note when it was renamed and a view under its old name selects all its columns unchanged from the new table, which PostgreSQL reads and writes through; the sandbox then counts the rows through the view (MG105).",
        axes: "BD",
    },
    Rule {
        id: "MG104",
        name: "rebuild-cascades",
        description: "The migration rebuilt a table (dropped it and renamed a copy into its place) that other tables reference with ON DELETE CASCADE or SET NULL. Wherever foreign keys are enforced during the migration, as Cloudflare D1 always does, dropping the original deletes or blanks every child row. Seen on any database, rows or not, when the copy is renamed into place; a rebuild that drops the table and creates it again under its own name (as Rails does) leaves no trace without rows, and only MG105 on a seeded database catches it. Tools that rebuild with foreign keys really off (Django) are exempt in their migrator file.",
        axes: "D",
    },
    Rule {
        id: "MG105",
        name: "rows-lost",
        description: "A table has fewer rows after the migration than before, on a database holding the rows the seed and the base version's tests wrote. With neither, MG801 says lost data was not checked. A rebuild of a parent table with ON DELETE CASCADE children deletes the children this way.",
        axes: "D",
    },
    Rule {
        id: "MG106",
        name: "values-lost",
        description: "A column holds fewer values after the migration than before, though no row was lost: an UPDATE that blanks it, or a parent rebuild whose ON DELETE SET NULL children lose their reference.",
        axes: "D",
    },
    Rule {
        id: "MG107",
        name: "delete-all-rows",
        description: "A migration deletes every row of a table (a DELETE with no WHERE, or a TRUNCATE), or replaces a column's value in every row with one literal (an UPDATE with no WHERE). Read from the migration's text, so it is seen even when the sandbox's database holds no rows there (MG105 counts rows, and an empty table loses none). A table the same migration creates is exempt. Accept a deliberate emptying with a marker naming why.",
        axes: "D",
    },
    Rule {
        id: "MG108",
        name: "time-zone-dependent",
        description: "The migrations leave different data when run in another session time zone: the same rows, migrated once in production's zone (or UTC) and once in a distant one, differ in a column's values or a table's rows. Production, staging and replicas in other regions would each get their own data. A timestamp converted to timestamptz without USING ... AT TIME ZONE, or a default of current_date, are typical. Set the zone in the migration (SET LOCAL TimeZone, SET time_zone) or convert with an explicit zone. Seen only on rows the sandbox holds: a seed, or the base version's tests' rows.",
        axes: "D",
    },
    Rule {
        id: "MG201",
        name: "drop-column",
        description: "A column was dropped. The running app still selects or inserts it, and its values are gone. Stop using it in one release, drop it in the next.",
        axes: "BLD",
    },
    Rule {
        id: "MG211",
        name: "privilege-revoked",
        description: "A role lost a privilege on an object that is still there (REVOKE, or a table created again without its grants). The version still serving traffic fails there if it connects as that role. A warning when PUBLIC loses one that named roles still hold: narrowing it to the app's own role is common. A warning, too, when a role keeps a privilege but loses its grant option: only a version that grants it on fails. Grant first, then revoke in a later release.",
        axes: "B",
    },
    Rule {
        id: "MG212",
        name: "dropped-column-still-used",
        description: "A dropped (or renamed) column the version still serving traffic uses, by its ORM's own rule (a model field, a schema entry, a raw query naming it; Rails: any column not in ignored_columns). No contract marker can accept it: stop using the column in one release, drop it in the next.",
        axes: "BLD",
    },
    Rule {
        id: "MG213",
        name: "published-without-replica-identity",
        description: "A table in a publication that publishes updates or deletes has no replica identity: REPLICA IDENTITY NOTHING, its primary key or the identity index dropped, or a table without one added to the publication. PostgreSQL refuses every UPDATE and DELETE on it. Give it a primary key or REPLICA IDENTITY FULL first.",
        axes: "B",
    },
    Rule {
        id: "MG214",
        name: "publication-narrowed",
        description: "A table that stays left a publication, or its replica identity is no longer FULL. The app is unaffected, but what logical replication delivers shrinks: the publication's subscribers stop receiving the table's changes, or change-data capture gets only the key of an updated or deleted row's old version. A warning: either is often deliberate.",
        axes: "",
    },
    Rule {
        id: "MG215",
        name: "table-made-unlogged",
        description: "A table was made UNLOGGED (PostgreSQL). Its changes are no longer written to the write-ahead log: a crash empties it, and replicas, the standby a failover promotes included, hold none of its rows. It also rewrites the table.",
        axes: "D",
    },
    Rule {
        id: "MG216",
        name: "partition-attached-or-detached",
        description: "A table was attached as a partition, or a partition detached (PostgreSQL). ATTACH scans every row of the table to check the partition bound, holding a lock that blocks writes to it, unless a CHECK matching the bound already exists (a warning without one, a note with one). A detached partition's rows no longer show in queries on the parent (a warning). Neither is a drop: the table and its rows stay.",
        axes: "",
    },
    Rule {
        id: "MG217",
        name: "column-fill-changed",
        description: "A column stopped or started being filled by the database. Its generated expression or its identity was dropped: the running app never writes it, so the rows it inserts now hold NULL (or fail on NOT NULL). Or it became a generated column: the running app's inserts and updates that write it fail.",
        axes: "B",
    },
    Rule {
        id: "MG218",
        name: "published-column-added",
        description: "A table that stays published now sends a column it did not: one the migrations add, or one added to a publication's column list. Logical replication copies no DDL, so a PostgreSQL subscriber whose table lacks the column stops applying changes until it is added there. Migrate the subscribers first. A warning: a subscriber that is not PostgreSQL, such as a change-data-capture service, may take the new column as it comes.",
        axes: "",
    },
    Rule {
        id: "MG219",
        name: "drop-not-null",
        description: "A column is no longer NOT NULL. The running app never met a NULL there; rows the head version writes with one reach it during the deploy, and after a rollback. A warning: only those rows break it.",
        axes: "B",
    },
    Rule {
        id: "MG220",
        name: "add-json-column",
        description: "A PostgreSQL json column (not jsonb) was added to an existing table. json has no equality operator, so the running app's queries comparing whole rows of the table, SELECT DISTINCT *, UNION, GROUP BY the row, fail. A warning: other queries are unaffected. jsonb has one.",
        axes: "B",
    },
    Rule {
        id: "MG203",
        name: "add-required-column-without-default",
        description: "A NOT NULL column without a default was added. Inserts from the running app, which does not know the column, fail; on a table with rows the migration itself can fail.",
        axes: "BF",
    },
    Rule {
        id: "MG204",
        name: "set-not-null",
        description: "A column became NOT NULL. Writes of NULL from the running app fail, and the migration fails if production has NULLs.",
        axes: "BLF",
    },
    Rule {
        id: "MG205",
        name: "narrow-type",
        description: "A column's type or size narrowed. Values production holds may not fit (the migration fails or truncates), and the running app may write values that no longer fit.",
        axes: "BLDF",
    },
    Rule {
        id: "MG206",
        name: "change-type",
        description: "A column's type or collation changed without narrowing. It can rewrite the table. A new collation changes how the running app's queries sort and compare the column, so it stays a warning. A note on PostgreSQL when the sandbox saw the table and its indexes keep their storage; timestamp to timestamptz stays a warning unless the migration or `settings` gives the session's zone, which decides it.",
        axes: "L",
    },
    Rule {
        id: "MG207",
        name: "drop-default",
        description: "A column lost its default. Inserts from the running app that omit the column now fail or write NULL.",
        axes: "B",
    },
    Rule {
        id: "MG208",
        name: "change-generated-or-identity",
        description: "A generated or identity column was added, a generated expression changed, or a column made an identity. It can rewrite the table. A note on PostgreSQL when the sandbox saw the table and its indexes keep their storage (a virtual generated column), except a column made GENERATED ALWAYS AS IDENTITY: the running app's inserts that give it a value fail. A column that stops or starts being filled by the database is MG217.",
        axes: "L",
    },
    Rule {
        id: "MG209",
        name: "change-default",
        description: "A column's default changed, or a nullable column gained one. The running app, and anything with a cached schema, may rely on the old value. A first default on a nullable column is a warning: the running app's inserts that leave the column out store it where they stored NULL, and none is refused.",
        axes: "B",
    },
    Rule {
        id: "MG210",
        name: "add-column",
        description: "A column was added. Usually safe; the mixed-version test decides whether the running app copes.",
        axes: "",
    },
    Rule {
        id: "MG301",
        name: "add-check",
        description: "A CHECK constraint was added or changed. Writes from the running app may violate it, and existing rows may already.",
        axes: "BLF",
    },
    Rule {
        id: "MG302",
        name: "add-unique",
        description: "A UNIQUE constraint or unique index was added or changed. Writes from the running app may collide, and existing rows may already. A note when a whole-table unique key the same change dropped already covered some of its columns (ADD CONSTRAINT ... UNIQUE USING INDEX).",
        axes: "BLF",
    },
    Rule {
        id: "MG303",
        name: "add-foreign-key",
        description: "A foreign key was added or changed. Writes from the running app may break it, and existing rows may already. A warning when only its ON DELETE action changed and nothing in the schema can refuse a delete it let through before: the running app's deletes may now take the rows that reference the deleted one along, or clear their reference.",
        axes: "BLF",
    },
    Rule {
        id: "MG304",
        name: "drop-constraint",
        description: "A constraint was dropped. Not a breaking change, but data it used to guard can now go wrong. A warning for a foreign key, a primary key or a unique constraint, unless its column is dropped too or the same key is added back: the running app may rely on it to refuse a row whose reference is missing, to cascade a delete or update, or to resolve an upsert (ON CONFLICT).",
        axes: "",
    },
    Rule {
        id: "MG305",
        name: "change-primary-key",
        description: "A primary key was added or changed. Existing rows may break it, and the running app may rely on the old key.",
        axes: "BLF",
    },
    Rule {
        id: "MG402",
        name: "drop-index",
        description: "An index was dropped or changed. Queries that used it may slow down. A warning when an index is dropped from a table that stays and no index or key left there starts with its key: the running version's queries that used it read the whole table, and on a large table they pile up until the connections run out.",
        axes: "",
    },
    Rule {
        id: "MG403",
        name: "drop-hinted-index",
        description: "An index was dropped that the running version's code names in a query hint (SQLite's INDEXED BY, MySQL's FORCE, USE or IGNORE INDEX). The engine refuses such a query once the index is gone, so the running app's query fails. Drop the hint in one release and the index in the next.",
        axes: "B",
    },
    Rule {
        id: "MG411",
        name: "lock-without-timeout",
        description: "A migration statement waited for a lock that blocks the app's writes (reads too, for most ALTER TABLE forms) on a table that already held traffic, with no lock timeout set. Queued behind one long query, it holds up every query after it. Set a lock timeout first (Postgres: SET lock_timeout), in the migration or on the role that runs it (then in `settings` under `[sandbox]`), and retry the deploy when it times out.",
        axes: "L",
    },
    Rule {
        id: "MG412",
        name: "table-rewritten",
        description: "The migrations rewrote a table that already existed, or rebuilt one of its indexes, for a reason no other rule names (VACUUM FULL, CLUSTER, a column added with a volatile default, SET TABLESPACE): the sandbox saw its files replaced. On production that holds a lock that stops the app's writes, or every query, for as long as copying its rows takes.",
        axes: "L",
    },
    Rule {
        id: "MG414",
        name: "index-built-blocking-writes",
        description: "A plain CREATE INDEX (not CONCURRENTLY) on a table that already existed: PostgreSQL blocks every write to the table until the index is built, which on production's rows can take minutes. A lock timeout does not help; it bounds only the wait for the lock, not how long the build holds it. Use CREATE INDEX CONCURRENTLY, outside a transaction.",
        axes: "L",
    },
    Rule {
        id: "MG413",
        name: "heavy-write-ahead-log",
        description: "The migrations wrote at least half as much write-ahead log as the data the tables held before them (PostgreSQL, once the tables hold 1 MB or more): a backfill, a rewrite or a delete of every row. Replicas replay all of it and fall behind while they do, serving stale reads during the deploy. The ratio holds at any row count; production writes more than the sandbox, which skips full-page writes. Batch the change, or run it when replicas can lag.",
        axes: "L",
    },
    Rule {
        id: "MG501",
        name: "drop-view",
        description: "A view was dropped. The running app may still query it.",
        axes: "B",
    },
    Rule {
        id: "MG502",
        name: "change-view",
        description: "A view's definition changed. The running app may rely on its old columns or rows.",
        axes: "B",
    },
    Rule {
        id: "MG503",
        name: "add-trigger",
        description: "A trigger was added. It can reject or change writes the running app makes.",
        axes: "B",
    },
    Rule {
        id: "MG504",
        name: "drop-or-change-trigger",
        description: "A trigger was dropped or changed, on PostgreSQL through a new body for the function it executes too. The running app may rely on what it did.",
        axes: "B",
    },
    Rule {
        id: "MG505",
        name: "drop-or-change-routine",
        description: "A routine was dropped or its arguments changed. The running app may still call the old signature. A routine dropped and created again with every old argument kept in place, the new ones defaulted and the same result type is a note: the old calls still resolve. One that keeps its arguments but changes its result type, loses a default the old calls rely on, or goes from SECURITY DEFINER to SECURITY INVOKER (it then runs with the caller's privileges), is an error. What the result holds is not compared, so a JSON result that changes shape passes, as do a new body and STRICT; a new body for a function a trigger executes is MG504.",
        axes: "B",
    },
    Rule {
        id: "MG601",
        name: "remove-enum-value",
        description: "An enum value was removed or renamed. The running app may still write it, and rows that hold it no longer fit.",
        axes: "BD",
    },
    Rule {
        id: "MG605",
        name: "add-enum-value",
        description: "An enum gained a value. The running app may not know it: rows the head version writes with it reach the old code during the deploy, and after a rollback, where an enum mapped to the language's own type fails to read them. A warning; MG812 proves it when a readback command is configured.",
        axes: "B",
    },
    Rule {
        id: "MG603",
        name: "drop-sequence",
        description: "A sequence was dropped. The running app may still take values from it. A warning when it belonged to a column the same change makes an identity: inserts no longer need it, and code that names it breaks only if the identity's own sequence has another name.",
        axes: "B",
    },
    Rule {
        id: "MG604",
        name: "sequence-behind-column",
        description: "A sequence's next value is one its column already holds (a RESTART or setval below the column's values). The running app's inserts collide with existing keys.",
        axes: "B",
    },
    Rule {
        id: "MG701",
        name: "newer-than-production",
        description: "A migration uses syntax the engine version production runs (target_version) does not have. It runs in the sandbox and fails at deploy.",
        axes: "F",
    },
    Rule {
        id: "MG801",
        name: "not-checked",
        description: "A check could not judge part of the change, and says so instead of passing it: the migration changed an object the schema model does not cover (a policy, a domain, an exclusion constraint and the like), so only the base version's tests judged it (not even they, for row-level security: they connect as a superuser, which no policy restricts, unless they switch to another role). A new index that is not unique, on a materialized view or with INCLUDE columns, is a note: it cannot break the running app. Or, with target_version set, a migration that is not a SQL file could not be read for syntax newer than production's engine (MG701). An error when the change itself takes the check away: it removes the [sandbox] section or the test command from the settings (a contract marker there accepts it, with a reason), or sets base to the change itself.",
        axes: "",
    },
    Rule {
        id: "MG805",
        name: "newer-writer",
        description: "The migrations ran with a newer SQLite than the one migate reads the database with. A feature newer than migate's SQLite may be misread or unreadable; update migate.",
        axes: "",
    },
    Rule {
        id: "MG806",
        name: "sandbox-version-differs",
        description: "The migrations ran on a different engine version than production's (target_version): what differs between the two versions was not checked by running it. On PostgreSQL and MySQL, which have no list of newer syntax, the run could not check (exit 3); on SQLite it is a note beside the MG701 list.",
        axes: "",
    },
    Rule {
        id: "MG803",
        name: "head-migration-failed",
        description: "The pull request's migrations fail on a database migrated to the base branch. Deploying fails, and a tool without transactions leaves the changes made so far behind.",
        axes: "D",
    },
    Rule {
        id: "MG804",
        name: "sandbox-not-migrated",
        description: "The migrate command exited 0 without migrating the throwaway database: it wrote to another one (usually the configured variable is not the one the project reads), or the migration history it left lacks a migration the repository has. What was left out was not checked, so the run cannot pass (exit 3); findings on what did run still stand.",
        axes: "",
    },
    Rule {
        id: "MG812",
        name: "rollback-incompatible-rows",
        description: "The base version cannot read rows the head version wrote: after a rollback, or while both versions serve traffic, the old code meets them (a new enum value, a changed format). Checked by the project's `readback` command after the head version's tests wrote rows; a note when they wrote none.",
        axes: "",
    },
    Rule {
        id: "MG813",
        name: "old-version-run-invalid",
        description: "The base version's test run proves nothing: it fails on its own database, cannot start, rebuilt the database, or passes with the tables gone. The tests judged nothing; when they fail before the migrations nothing was checked, and after them the schema diff's findings still stand.",
        axes: "",
    },
    Rule {
        id: "MG814",
        name: "prepared-statement-breaks",
        description: "A statement the base version's tests ran, prepared before the migrations on a session that stays open as a running app's does, no longer plans after them (PostgreSQL, with pg_stat_statements). A statement that names what the migrations removed is an error. One whose result changed shape (SELECT * on a table that gained a column: \"cached plan must not change result type\", GitLab #5171) is a warning: it fails only an app that keeps server-side prepared statements, and some drivers prepare again.",
        axes: "",
    },
    Rule {
        id: "MG807",
        name: "migration-ends-its-transaction",
        description: "A SQL migration ends, with a top-level COMMIT (or END, ROLLBACK), the transaction its migration tool runs it in. What came before is then permanent: a statement failing after it leaves the migration half applied, and the tool records it as failed or not at all. Read from the file's text, for the tools whose definition says how they wrap a migration (each file, or the whole run), unless the file opts out the tool's way.",
        axes: "",
    },
    Rule {
        id: "MG808",
        name: "migration-leaves-a-transaction-open",
        description: "A SQL migration on PostgreSQL opens a transaction (BEGIN, START TRANSACTION) and never ends it, for a tool that runs the file in no transaction of its own. Unless the tool commits on the same connection, PostgreSQL rolls back everything after the BEGIN when the connection closes, and the migration is recorded as applied without its changes. Inside a tool's own transaction the BEGIN only draws a warning from PostgreSQL, so nothing is reported there.",
        axes: "",
    },
    Rule {
        id: "MG810",
        name: "old-version-tests-fail",
        description: "The base version's tests fail against the migrated database, twice in a row. The version still running in production would break when this deploys. A failure that passes when the same tests run again on the same database is a warning that shows it: a flaky test is not the migration's fault. Where the database cannot be copied there is no second run, and one failure is an error.",
        axes: "B",
    },
    Rule {
        id: "MG820",
        name: "imported",
        description: "A finding from another linter, run where it is installed, under its own rule's name and at its own level. Squawk lints the PostgreSQL migrations a change adds, from the project's root so its .squawk.toml applies, for target_version when set; its timeout rules are left to MG411, which sees the timeout in force. A contract marker names the source rule as the object.",
        axes: "",
    },
    Rule {
        id: "MG901",
        name: "bad-contract-marker",
        description: "A contract marker has no reason, names a rule that cannot be accepted, matches no finding, or matches several objects (name the schema). Markers accept one intended change; a stale or loose one would hide the next.",
        axes: "",
    },
];

/// The catalogue entry for a rule ID.
pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_well_formed() {
        let mut ids: Vec<&str> = RULES.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), RULES.len(), "duplicate rule id");
        for r in RULES {
            assert!(
                r.id.len() == 5
                    && r.id.starts_with("MG")
                    && r.id[2..].chars().all(|c| c.is_ascii_digit())
            );
            assert!(!r.name.is_empty() && !r.description.is_empty());
            assert!(r.axes.chars().all(|c| "BLDF".contains(c)), "{}", r.id);
        }
    }

    #[test]
    fn every_rule_the_core_emits_is_catalogued() {
        // The rules the core's modules emit outside the classifier, which lists its own.
        for id in [
            "MG001", "MG002", "MG003", "MG004", "MG005", "MG006", "MG007", "MG104", "MG105",
            "MG106", "MG213", "MG216", "MG214", "MG218", "MG220", "MG403", "MG412", "MG413",
            "MG604", "MG801", "MG807", "MG808",
        ] {
            assert!(rule(id).is_some(), "{id} missing from the catalogue");
        }
        for id in crate::contract::FINAL {
            assert!(
                rule(id).is_some(),
                "{id} is final but missing from the catalogue"
            );
        }
        for id in crate::diff::EMITTED {
            assert!(rule(id).is_some(), "{id} missing from the catalogue");
        }
        assert!(rule("MG999").is_none());
    }
}
