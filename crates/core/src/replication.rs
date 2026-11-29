//! Logical replication the migrations narrow or break (MG213, MG214, MG218): a table PostgreSQL refuses UPDATE and
//! DELETE on, one whose subscribers receive less, or one sending a column its subscribers may not have.

use crate::engine::Replication;
use crate::{Finding, Severity};

/// One finding per table that newly refuses UPDATE and DELETE (an error), left a publication it was in, lost
/// `REPLICA IDENTITY FULL`, or stays published and sends a new column (warnings). A table gone after the migrations is
/// the schema diff's to report.
pub fn changed(before: &[Replication], after: &[Replication]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for now in after {
        let was = before.iter().find(|b| b.table == now.table);
        if now.refused && !was.is_some_and(|b| b.refused) {
            findings.push(Finding::new(
                "MG213",
                Severity::Error,
                &now.table,
                "published with its updates or deletes, but with no replica identity (no primary key, the index \
                 named dropped, or NOTHING): UPDATE and DELETE on it fail",
            ));
        }
        let Some(was) = was else { continue };
        let new: Vec<&str> = now
            .columns
            .iter()
            .filter(|c| !was.columns.contains(c))
            .map(String::as_str)
            .collect();
        if !new.is_empty() && !was.publications.is_empty() && !now.publications.is_empty() {
            findings.push(Finding::new(
                "MG218",
                Severity::Warning,
                &now.table,
                format!(
                    "published, and now sends {}: a PostgreSQL subscriber whose table lacks it stops applying \
                     changes; migrate the subscribers first",
                    new.join(", ")
                ),
            ));
        }
        for p in was
            .publications
            .iter()
            .filter(|p| !now.publications.contains(p))
        {
            findings.push(Finding::new(
                "MG214",
                Severity::Warning,
                &now.table,
                format!("left publication {p}: its subscribers stop receiving its changes"),
            ));
        }
        if was.full && !now.full {
            findings.push(Finding::new(
                "MG214",
                Severity::Warning,
                &now.table,
                "replica identity no longer FULL: subscribers get only the key of an updated or deleted row's old \
                 version",
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(publications: &[&str], full: bool, refused: bool) -> Replication {
        Replication {
            table: "public.users".into(),
            publications: publications.iter().map(|p| (*p).into()).collect(),
            columns: vec!["id".into()],
            full,
            refused,
        }
    }

    fn found(
        before: &[Replication],
        after: &[Replication],
    ) -> Vec<(&'static str, Severity, String)> {
        changed(before, after)
            .into_iter()
            .map(|f| (f.rule, f.severity, f.message))
            .collect()
    }

    #[test]
    fn a_table_newly_refusing_updates_is_an_error_once() {
        let f = found(
            &[table(&["changes"], false, false)],
            &[table(&["changes"], false, true)],
        );
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].0, f[0].1), ("MG213", Severity::Error));
        // Refused before as well: nothing new. A table the migrations create refused: new.
        assert!(
            found(
                &[table(&["changes"], false, true)],
                &[table(&["changes"], false, true)]
            )
            .is_empty()
        );
        assert_eq!(found(&[], &[table(&["changes"], false, true)]).len(), 1);
    }

    #[test]
    fn subscribers_receiving_less_is_a_warning() {
        let f = found(
            &[table(&["changes", "more"], true, false)],
            &[table(&["more"], false, false)],
        );
        assert_eq!(
            f,
            [
                (
                    "MG214",
                    Severity::Warning,
                    "left publication changes: its subscribers stop receiving its changes".to_string()
                ),
                (
                    "MG214",
                    Severity::Warning,
                    "replica identity no longer FULL: subscribers get only the key of an updated or deleted row's \
                     old version"
                        .to_string()
                ),
            ]
        );
        // Added to a publication, made FULL, or gone: nothing narrowed.
        assert!(
            found(
                &[table(&["changes"], false, false)],
                &[table(&["changes", "more"], true, false)]
            )
            .is_empty()
        );
        assert!(found(&[table(&["changes"], true, false)], &[]).is_empty());
    }

    #[test]
    fn a_published_table_sending_a_new_column_is_a_warning() {
        let with = |publications: &[&str], columns: &[&str]| Replication {
            columns: columns.iter().map(|c| (*c).into()).collect(),
            ..table(publications, false, false)
        };
        assert_eq!(
            found(&[with(&["changes"], &["id"])], &[with(&["changes"], &["email", "id"])]),
            [(
                "MG218",
                Severity::Warning,
                "published, and now sends email: a PostgreSQL subscriber whose table lacks it stops applying \
                 changes; migrate the subscribers first"
                    .to_string()
            )]
        );
        // Unpublished before or after, a column no longer sent, or none new: no subscriber is behind.
        for (was, now) in [
            (with(&[], &["id"]), with(&["changes"], &["email", "id"])),
            (with(&["changes"], &["id"]), with(&[], &["email", "id"])),
            (
                with(&["changes"], &["email", "id"]),
                with(&["changes"], &["id"]),
            ),
            (
                with(&["changes"], &["id"]),
                with(&["changes", "more"], &["id"]),
            ),
        ] {
            let f = found(std::slice::from_ref(&was), std::slice::from_ref(&now));
            assert!(f.iter().all(|f| f.0 != "MG218"), "{was:?} -> {now:?}");
        }
    }
}
