//! Locks the migrations wait for with no timeout (MG411). A statement that needs a lock the app's queries conflict with
//! queues behind any long query on the table, and every query after it queues behind the statement: a lock timeout
//! turns that outage into a failed deploy, to retry.

use crate::{Finding, Severity};

/// One lock a migration statement took on a table that existed before the migrations, of a kind that blocks the app's
/// writes. Tables the same migrations create hold no traffic yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    /// `namespace.table`.
    pub table: String,
    /// The statement's command, such as `ALTER TABLE` or `CREATE INDEX`.
    pub statement: String,
    /// The lock blocks reads too, not only writes.
    pub blocks_reads: bool,
    /// A lock or statement timeout was set when the statement ran.
    pub timeout: bool,
}

/// One finding per table that a statement locked with no timeout, naming the lock that blocks the most.
pub fn unguarded(locks: &[Lock]) -> Vec<Finding> {
    let severity = crate::rules::rule("MG411").map_or(Severity::Warning, |r| r.severity());
    let mut worst: Vec<&Lock> = Vec::new();
    for l in locks.iter().filter(|l| !l.timeout) {
        match worst.iter_mut().find(|w| w.table == l.table) {
            Some(w) if l.blocks_reads && !w.blocks_reads => *w = l,
            Some(_) => {}
            None => worst.push(l),
        }
    }
    worst
        .into_iter()
        .map(|l| {
            Finding::new(
                "MG411",
                severity,
                l.table.clone(),
                format!(
                    "{} waits for a lock on this table with no lock timeout: queued behind a long query, it holds up \
                     every {} after it. Set a lock timeout before it, and retry the deploy when it times out{}",
                    l.statement,
                    if l.blocks_reads { "query" } else { "write" },
                    if l.blocks_reads {
                        ". A streaming standby replays the lock too, and cancels the read queries holding the table \
                         there once max_standby_streaming_delay (30 s by default) passes"
                    } else {
                        ""
                    }
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(table: &str, statement: &str, blocks_reads: bool, timeout: bool) -> Lock {
        Lock {
            table: table.into(),
            statement: statement.into(),
            blocks_reads,
            timeout,
        }
    }

    #[test]
    fn a_lock_taken_without_a_timeout_is_a_warning_naming_the_worst_lock() {
        let f = unguarded(&[
            lock("public.users", "CREATE INDEX", false, false),
            lock("public.users", "ALTER TABLE", true, false),
            lock("public.users", "ALTER TABLE", true, false),
        ]);
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].severity, f[0].object.as_str()),
            (Severity::Warning, "public.users")
        );
        assert_eq!(
            f[0].message,
            "ALTER TABLE waits for a lock on this table with no lock timeout: queued behind a long query, it holds up \
             every query after it. Set a lock timeout before it, and retry the deploy when it times out. A streaming \
             standby replays the lock too, and cancels the read queries holding the table there once \
             max_standby_streaming_delay (30 s by default) passes"
        );
    }

    #[test]
    fn only_a_lock_that_blocks_reads_says_standbys_replay_it() {
        let write = unguarded(&[lock("public.users", "CREATE INDEX", false, false)]);
        assert!(
            !write[0].message.contains("standby"),
            "{}",
            write[0].message
        );
        let read = unguarded(&[lock("public.users", "ALTER TABLE", true, false)]);
        assert!(
            read[0]
                .message
                .contains("A streaming standby replays the lock too"),
            "{}",
            read[0].message
        );
    }

    #[test]
    fn a_lock_taken_with_a_timeout_is_not_reported() {
        let f = unguarded(&[
            lock("public.users", "ALTER TABLE", true, true),
            lock("public.posts", "CREATE INDEX", false, false),
        ]);
        assert_eq!(f.len(), 1);
        assert!(
            f[0].object == "public.posts" && f[0].message.contains("every write after it"),
            "{f:?}"
        );
    }
}
