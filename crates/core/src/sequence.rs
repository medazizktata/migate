//! Sequences the migrations set behind the values their column holds (MG604): the running app's next insert takes a
//! number that is already there.

use crate::engine::SequenceBehind;
use crate::{Finding, Severity};

/// An error for each sequence behind its column after the migrations that was not behind before.
pub fn behind(before: &[SequenceBehind], after: &[SequenceBehind]) -> Vec<Finding> {
    after
        .iter()
        .filter(|b| !before.iter().any(|was| was.sequence == b.sequence))
        .map(|b| {
            Finding::new(
                "MG604",
                Severity::Error,
                &b.sequence,
                format!(
                    "next value {}, but {} already holds up to {}: the running app's inserts collide with existing \
                     keys",
                    b.next, b.column, b.max
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(next: i64) -> SequenceBehind {
        SequenceBehind {
            sequence: "public.users_id_seq".into(),
            column: "public.users.id".into(),
            next,
            max: 3,
        }
    }

    #[test]
    fn a_sequence_newly_behind_its_column_is_an_error() {
        let f = behind(&[], &[seq(1)]);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].rule, f[0].severity), ("MG604", Severity::Error));
        assert_eq!(
            f[0].message,
            "next value 1, but public.users.id already holds up to 3: the running app's inserts collide with \
             existing keys"
        );
        // Already behind before the migrations: not theirs to answer for.
        assert!(behind(&[seq(2)], &[seq(1)]).is_empty());
    }
}
