//! A migration that ends the transaction its tool runs it in (MG807): a top-level `COMMIT` makes what came before it
//! permanent, so a statement failing after it leaves the migration half applied, and the tool records it as failed or
//! not at all.

use crate::emptied::{lex, statements};
use crate::{Finding, Severity};

/// The transaction a migration tool runs a migration file in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrapped {
    /// Each file in its own (dbmate, Payload on PostgreSQL).
    EachFile,
    /// Every pending migration in one (Drizzle).
    WholeRun,
}

/// The first top-level statement in `sql` that ends a transaction (`COMMIT`, `END`, `ROLLBACK` or `ABORT`, but not
/// `ROLLBACK TO` a savepoint), as its line and keyword. A function's or a trigger's body runs later, so it does not count.
pub fn ended(sql: &str) -> Option<(u32, String)> {
    statements(&lex(sql)).into_iter().find_map(|s| {
        let (line, first, _) = s.first()?;
        let to = s.get(1).is_some_and(|(_, t, _)| t.is("TO"))
            || s.get(2).is_some_and(|(_, t, _)| t.is("TO"));
        ["COMMIT", "END", "ROLLBACK", "ABORT"]
            .into_iter()
            .find(|kw| first.is(kw) && !(to && matches!(*kw, "ROLLBACK" | "ABORT")))
            .map(|kw| (*line, kw.to_string()))
    })
}

/// MG807 when `sql`, the migration at `path`, ends the transaction `tool` runs it in.
pub fn committed_early(path: &str, sql: &str, wrapped: Wrapped, tool: &str) -> Option<Finding> {
    let (line, keyword) = ended(sql)?;
    let scope = match wrapped {
        Wrapped::EachFile => "this migration",
        Wrapped::WholeRun => "every pending migration",
    };
    Some(
        Finding::new(
            "MG807",
            Severity::Warning,
            path,
            format!(
                "{keyword} ends the transaction {tool} runs {scope} in: a statement failing after it leaves the \
                 changes before it applied, and the migration half done. Drop it, or run the file outside {tool}'s \
                 transaction"
            ),
        )
        .at(path.to_string(), line),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_top_level_commit_or_rollback_ends_the_transaction() {
        assert_eq!(
            ended("create table a (x int);\nbegin;\ninsert into a values (1);\ncommit;\n"),
            Some((4, "COMMIT".into()))
        );
        assert_eq!(ended("END;"), Some((1, "END".into())));
        assert_eq!(ended("rollback;"), Some((1, "ROLLBACK".into())));
        assert_eq!(ended("abort;"), Some((1, "ABORT".into())));
    }

    #[test]
    fn bodies_savepoints_comments_and_strings_do_not() {
        for sql in [
            "begin;\ncreate table a (x int);",
            "rollback to savepoint s;",
            "rollback transaction to s;",
            "-- commit;\ncreate table a (x int);",
            "insert into notes values ('commit;');",
            "do $$ begin perform 1; commit; end $$;",
            "create trigger t after insert on a begin update a set x = 1; end;",
            "create function f() returns void language plpgsql as $$ begin commit; end $$;",
        ] {
            assert_eq!(ended(sql), None, "{sql}");
        }
    }

    #[test]
    fn the_finding_says_which_transaction_ends() {
        let f = committed_early(
            "migrations/2_x.sql",
            "begin;\ncommit;",
            Wrapped::WholeRun,
            "Drizzle",
        )
        .unwrap();
        assert_eq!(
            (f.rule, f.severity, f.at.as_ref().map(|a| a.1)),
            ("MG807", Severity::Warning, Some(2))
        );
        assert!(
            f.message
                .starts_with("COMMIT ends the transaction Drizzle runs every pending migration in"),
            "{}",
            f.message
        );
        assert!(
            committed_early(
                "m.sql",
                "create table a (x int);",
                Wrapped::EachFile,
                "dbmate"
            )
            .is_none()
        );
    }
}
