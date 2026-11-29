//! A parent table rebuilt in place takes its cascading children with it when it is dropped (MG104, drizzle-orm#4938):
//! a tool that rebuilds a table by dropping it and renaming a copy into its place fires every `ON DELETE` action on
//! the children, when foreign keys are enforced during the migration.

use std::collections::{BTreeMap, BTreeSet};

use crate::schema::{Detail, Kind, Snapshot};
use crate::{Finding, Severity};

/// `identities_*` map `namespace.table` to a token that changes when the table is dropped and created again (empty for
/// an engine where a rebuild cannot delete a child's rows on its own). An error per rebuilt parent and per child that
/// stays and references it `ON DELETE CASCADE`, `SET NULL` or `SET DEFAULT`, unless the migration tool turns foreign
/// keys off for its rebuilds (`foreign_keys_off`).
pub fn cascaded(
    identities_before: &BTreeMap<String, String>,
    identities_after: &BTreeMap<String, String>,
    before: &Snapshot,
    after: &Snapshot,
    foreign_keys_off: bool,
) -> Vec<Finding> {
    let rebuilt: BTreeSet<&String> = identities_before
        .iter()
        .filter(|(table, page)| identities_after.get(*table).is_some_and(|now| now != *page))
        .map(|(table, _)| table)
        .collect();
    let mut findings = Vec::new();
    for o in before.objects() {
        let Detail::ForeignKey(fk) = &o.detail else {
            continue;
        };
        let parent = format!("{}.{}", fk.ref_namespace, fk.ref_table);
        let what = match fk.on_delete.to_ascii_uppercase().as_str() {
            "CASCADE" => "deletes",
            "SET NULL" | "SET DEFAULT" => "blanks the reference in",
            _ => continue,
        };
        // A child the same change drops has no rows left to lose (its drop is MG101).
        let child_stays = o.parent.as_deref().is_some_and(|child| {
            after
                .objects()
                .iter()
                .any(|t| t.kind() == Kind::Table && t.namespace == o.namespace && t.name == child)
        });
        if rebuilt.contains(&parent) && child_stays && !foreign_keys_off {
            let child = format!("{}.{}", o.namespace, o.parent.as_deref().unwrap_or("?"));
            findings.push(Finding::new(
                "MG104",
                Severity::Error,
                parent.clone(),
                format!(
                    "rebuilt (dropped, then a copy renamed into its place); with foreign keys enforced during the \
                     migration, as D1 always does, dropping it {what} every row of {child} (ON DELETE {})",
                    fk.on_delete
                ),
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ForeignKey, Object};

    fn table(name: &str) -> Object {
        Object {
            namespace: "main".into(),
            name: name.into(),
            parent: None,
            detail: Detail::Table {
                strict: false,
                without_rowid: false,
                unlogged: false,
            },
        }
    }

    fn snap(child: bool, on_delete: &str) -> Snapshot {
        let mut objects = vec![table("parent")];
        if child {
            objects.push(table("child"));
            objects.push(Object {
                namespace: "main".into(),
                name: "child_parent_fkey".into(),
                parent: Some("child".into()),
                detail: Detail::ForeignKey(ForeignKey {
                    columns: vec!["parent_id".into()],
                    ref_namespace: "main".into(),
                    ref_table: "parent".into(),
                    ref_columns: vec!["id".into()],
                    on_delete: on_delete.into(),
                    on_update: "NO ACTION".into(),
                    deferrable: false,
                    initially_deferred: false,
                    validated: true,
                    match_full: false,
                }),
            });
        }
        Snapshot::new(
            "test",
            None,
            [Kind::Table, Kind::ForeignKey].into_iter().collect(),
            objects,
        )
        .unwrap()
    }

    fn ids(parent: &str) -> BTreeMap<String, String> {
        [
            ("main.parent".to_string(), parent.to_string()),
            ("main.child".to_string(), "9".to_string()),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn a_rebuilt_parent_deletes_its_cascading_children() {
        let f = cascaded(
            &ids("1"),
            &ids("2"),
            &snap(true, "CASCADE"),
            &snap(true, "CASCADE"),
            false,
        );
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].rule, f[0].object.as_str()), ("MG104", "main.parent"));
        assert!(
            f[0].message.contains("deletes every row of main.child"),
            "{}",
            f[0].message
        );
        let blanks = cascaded(
            &ids("1"),
            &ids("2"),
            &snap(true, "SET NULL"),
            &snap(true, "SET NULL"),
            false,
        );
        assert!(
            blanks[0].message.contains("blanks the reference in"),
            "{}",
            blanks[0].message
        );
    }

    #[test]
    fn no_rebuild_no_action_foreign_keys_off_or_the_child_gone_is_no_loss() {
        let (b, a) = (snap(true, "CASCADE"), snap(true, "CASCADE"));
        assert!(cascaded(&ids("1"), &ids("1"), &b, &a, false).is_empty());
        assert!(cascaded(&ids("1"), &ids("2"), &b, &a, true).is_empty());
        let restrict = snap(true, "RESTRICT");
        assert!(cascaded(&ids("1"), &ids("2"), &restrict, &restrict, false).is_empty());
        assert!(cascaded(&ids("1"), &ids("2"), &b, &snap(false, "CASCADE"), false).is_empty());
    }
}
