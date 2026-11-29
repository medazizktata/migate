//! The write-ahead log the migrations write (MG413): replicas replay every byte of it, and fall behind while they do,
//! serving stale reads during the deploy. A change to the catalog alone writes a few kilobytes; one that touches
//! every row (a backfill, a rewrite, a delete) writes about the table's size or more, at any row count. So the log
//! written, against the data the tables held, says which kind a migration is even on the sandbox's small seed.

use crate::{Finding, Severity};

/// Below this much data the catalog's own few kilobytes per statement blur the ratio.
const ENOUGH_DATA: u64 = 1 << 20;

/// A warning when the migrations wrote at least half as much log as the tables held before them (`written` and
/// `tables` in bytes; `None` from an engine without a log), and the tables held enough to judge by.
pub fn heavy(written: Option<u64>, tables: Option<u64>) -> Option<Finding> {
    let (written, tables) = (written?, tables?);
    (tables >= ENOUGH_DATA && written * 2 >= tables).then(|| {
        Finding::new(
            "MG413",
            Severity::Warning,
            "the migrations",
            format!(
                "{} of write-ahead log written, {:.1} times the {} the tables held: replicas replay all of it and \
                 fall behind while they do, and production writes more (the sandbox skips full-page writes)",
                size(written),
                written as f64 / tables as f64,
                size(tables)
            ),
        )
    })
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} kB", b.div_ceil(1 << 10)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn log_at_least_half_the_data_is_a_warning_once_there_is_data() {
        let f = heavy(Some(5 * MB), Some(2 * MB)).unwrap();
        assert_eq!((f.rule, f.severity), ("MG413", Severity::Warning));
        assert!(
            f.message
                .starts_with("5.0 MB of write-ahead log written, 2.5 times the 2.0 MB"),
            "{}",
            f.message
        );
        assert!(heavy(Some(MB), Some(2 * MB)).is_some(), "exactly half");
        assert!(heavy(Some(MB - 1), Some(2 * MB)).is_none());
        // Too little data to tell a backfill from the catalog's own writes; no log at all.
        assert!(heavy(Some(5 * MB), Some(MB - 1)).is_none());
        assert!(heavy(None, Some(2 * MB)).is_none());
        assert!(heavy(Some(5 * MB), None).is_none());
    }
}
