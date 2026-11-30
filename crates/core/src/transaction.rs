//! A migration that ends the transaction its tool runs it in (MG807): a top-level `COMMIT` makes what came before it
//! permanent, so a statement failing after it leaves the migration half applied, and the tool records it as failed or
//! not at all. And one that opens a transaction it never ends, where no tool's transaction commits it (MG808).

use crate::emptied::{Tok, lex, statements};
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
    statements(&lex(sql)).iter().find_map(|s| ends(s))
}

fn ends(s: &[(u32, Tok, usize)]) -> Option<(u32, String)> {
    let (line, first, _) = s.first()?;
    let to = s.get(1).is_some_and(|(_, t, _)| t.is("TO"))
        || s.get(2).is_some_and(|(_, t, _)| t.is("TO"));
    ["COMMIT", "END", "ROLLBACK", "ABORT"]
        .into_iter()
        .find(|kw| first.is(kw) && !(to && matches!(*kw, "ROLLBACK" | "ABORT")))
        .map(|kw| (*line, kw.to_string()))
}

/// The line of a top-level `BEGIN` or `START TRANSACTION` in `sql` that no later top-level statement ends.
pub fn left_open(sql: &str) -> Option<u32> {
    let mut open = None;
    for s in statements(&lex(sql)) {
        let begins = s.first().is_some_and(|(_, t, _)| t.is("BEGIN"))
            || (s.first().is_some_and(|(_, t, _)| t.is("START"))
                && s.get(1).is_some_and(|(_, t, _)| t.is("TRANSACTION")));
        if begins {
            open = open.or(s.first().map(|(line, _, _)| *line));
        } else if ends(&s).is_some() {
            open = None;
        }
    }
    open
}

/// MG808 when `sql`, the migration at `path`, opens a transaction it never ends and `tool` runs it in none of its own:
/// what follows the `BEGIN` is rolled back when the connection closes, unless the tool commits on that connection.
pub fn not_committed(path: &str, sql: &str, tool: &str) -> Option<Finding> {
    let line = left_open(sql)?;
    Some(
        Finding::new(
            "MG808",
            Severity::Warning,
            path,
            format!(
                "opens a transaction it never commits, and {tool} runs it in none of its own: unless {tool} commits \
                 on the same connection, PostgreSQL rolls back what follows when the connection closes, and the \
                 migration is recorded without its changes. End it with COMMIT"
            ),
        )
        .at(path.to_string(), line),
    )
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
    fn a_begin_no_later_statement_ends_is_left_open() {
        assert_eq!(
            left_open("begin;\nalter table a add column b int;\n"),
            Some(1)
        );
        assert_eq!(
            left_open("create table a (x int);\nstart transaction;\nselect 1;"),
            Some(2)
        );
        assert_eq!(left_open("begin;\ncommit;\nbegin;\nselect 1;"), Some(3));
        assert_eq!(left_open("begin;\nrollback to savepoint s;"), Some(1));
        for sql in [
            "begin;\ncreate table a (x int);\ncommit;",
            "BEGIN TRANSACTION;\nselect 1;\nEND;",
            "begin;\nrollback;",
            "create table a (x int);",
            "-- begin;\ncreate table a (x int);",
            "do $$ begin perform 1; end $$;",
            "create trigger t after insert on a begin update a set x = 1; end;",
        ] {
            assert_eq!(left_open(sql), None, "{sql}");
        }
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
