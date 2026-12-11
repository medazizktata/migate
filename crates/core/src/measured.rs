//! What a sandbox measured before and after the head migrations, judged in one place. The caller gathers it (the
//! I/O); this turns it into findings, in the order that the rules amending earlier findings need.

use std::collections::{BTreeMap, BTreeSet};

use crate::diff::{Change, classify_with, diff};
use crate::engine::{Replication, SequenceBehind};
use crate::lock::Lock;
use crate::privilege::Privilege;
use crate::schema::{Detail, Kind, Snapshot};
use crate::{
    Finding, emptied, index, lock, partition, privilege, rebuild, replication, rewrite, rows,
    sequence,
};
use crate::{unmodelled, wal};

/// What the database held at one moment. `None`: not measured on this run (a rehearsal reads fewer), so the rules
/// that need it are not run.
#[derive(Debug, Clone)]
pub struct Measured {
    pub snapshot: Snapshot,
    /// Rows per table (`ns.table`); after the migrations, a table a view now stands in for counts through the view.
    pub rows: BTreeMap<String, u64>,
    /// Non-null values per column (`ns.table.column`).
    pub values: BTreeMap<String, u64>,
    pub identities: BTreeMap<String, String>,
    pub privileges: BTreeSet<Privilege>,
    pub storage: BTreeMap<String, String>,
    pub digests: Option<BTreeMap<String, String>>,
    pub sequences_behind: Option<Vec<SequenceBehind>>,
    pub replication: Option<Vec<Replication>>,
    pub unmodelled: Option<BTreeMap<String, String>>,
}

/// What the head migrations did, beside what they left behind.
#[derive(Debug)]
pub struct Migration<'a> {
    /// The migrations the change adds: (path, text).
    pub added: &'a [(String, String)],
    pub locks: &'a [Lock],
    pub wal_written: Option<u64>,
    pub table_bytes: Option<u64>,
    /// The session's time zone is set (by the settings, or a migration): a timestamp rewrite then depends on it.
    pub zone_given: bool,
    pub foreign_keys_off_for_rebuilds: bool,
    /// The engine's `json` has no equality operator (engine::Features), so a json column added is a warning (MG220).
    pub json_without_equality: bool,
}

/// `findings` (what the caller found first, which the rules below may amend) with what `before` and `after` show,
/// and the schema changes, for the caller's own rules that read source files or probe the database.
pub fn judge<'s>(
    mut findings: Vec<Finding>,
    before: &'s Measured,
    after: &'s Measured,
    m: &Migration,
) -> (Vec<Finding>, Vec<Change<'s>>) {
    findings.extend(lock::unguarded(m.locks));
    findings.extend(lock::index_builds(m.locks));
    findings.extend(wal::heavy(m.wal_written, m.table_bytes));
    findings.extend(rebuild::cascaded(
        &before.identities,
        &after.identities,
        &before.snapshot,
        &after.snapshot,
        m.foreign_keys_off_for_rebuilds,
    ));
    let filled = after
        .values
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(k, _)| k.clone())
        .collect();
    let changes = diff(&before.snapshot, &after.snapshot);
    findings.extend(classify_with(&changes, &filled));
    if m.json_without_equality {
        crate::diff::json_columns(&mut findings, &changes);
    }
    crate::diff::delete_actions(&mut findings, &changes, after.snapshot.objects());
    index::uncovered(&mut findings, &changes, after.snapshot.objects());
    let column = |o: &crate::schema::Object| {
        format!(
            "{}.{}.{}",
            o.namespace,
            o.parent.as_deref().unwrap_or_default(),
            o.name
        )
    };
    let columns_after = after
        .snapshot
        .objects()
        .iter()
        .filter(|o| o.kind() == Kind::Column)
        .map(column)
        .collect();
    findings.extend(privilege::lost(
        &before.privileges,
        &after.privileges,
        &columns_after,
    ));
    if let (Some(was), Some(now)) = (&before.sequences_behind, &after.sequences_behind) {
        findings.extend(sequence::behind(was, now));
    }
    if let (Some(was), Some(now)) = (&before.replication, &after.replication) {
        findings.extend(replication::changed(was, now));
    }
    if let (Some(was), Some(now)) = (&before.unmodelled, &after.unmodelled) {
        findings.extend(unmodelled::changed(was, now));
        partition::judge(&mut findings, was, now, &before.snapshot);
    }
    findings.extend(rows::lost(
        &before.rows,
        &after.rows,
        &before.values,
        &after.values,
    ));
    if let (Some(was), Some(now)) = (&before.digests, &after.digests) {
        // Values overwritten in place, in the columns that kept their type (a new type's text differs by itself) and
        // are not generated (their values follow their expression, MG208's subject, not data the running app wrote).
        let generated = after
            .snapshot
            .objects()
            .iter()
            .filter(|o| matches!(&o.detail, Detail::Column(c) if c.generated.is_some()));
        let retyped: BTreeSet<String> = changes
            .iter()
            .filter_map(|c| match c {
                Change::Changed { base, head } => match (&base.detail, &head.detail) {
                    (Detail::Column(a), Detail::Column(b)) if a.data_type != b.data_type => {
                        Some(column(head))
                    }
                    _ => None,
                },
                _ => None,
            })
            .chain(generated.map(column))
            .collect();
        let now: BTreeMap<String, String> = now
            .iter()
            .filter(|(k, _)| after.values.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        findings.extend(rows::overwritten(
            &before.rows,
            &after.rows,
            &before.values,
            &after.values,
            was,
            &now,
            &retyped,
        ));
    }
    let dropped: Vec<String> = m
        .added
        .iter()
        .filter(|(p, _)| p.ends_with(".sql"))
        .flat_map(|(_, sql)| emptied::dropped_by_name(sql))
        .collect();
    rewrite::judge(
        &mut findings,
        &before.storage,
        &after.storage,
        &before.snapshot,
        &after.snapshot,
        m.zone_given,
        &dropped,
    );
    (findings, changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Severity;

    fn measured(rows: &[(&str, u64)], unmodelled: Option<&[(&str, &str)]>) -> Measured {
        let map = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        Measured {
            snapshot: Snapshot::new(
                "test",
                None,
                [Kind::Namespace].into_iter().collect(),
                vec![],
            )
            .unwrap(),
            rows: rows.iter().map(|(k, n)| (k.to_string(), *n)).collect(),
            values: BTreeMap::new(),
            identities: BTreeMap::new(),
            privileges: BTreeSet::new(),
            storage: BTreeMap::new(),
            digests: None,
            sequences_behind: None,
            replication: None,
            unmodelled: unmodelled.map(map),
        }
    }

    fn rules(findings: &[Finding]) -> Vec<(&'static str, Severity, String)> {
        findings
            .iter()
            .map(|f| (f.rule, f.severity, f.object.clone()))
            .collect()
    }

    const NOTHING: Migration<'static> = Migration {
        added: &[],
        locks: &[],
        wal_written: None,
        table_bytes: None,
        zone_given: false,
        foreign_keys_off_for_rebuilds: false,
        json_without_equality: false,
    };

    #[test]
    fn rows_a_migration_deletes_are_lost_data() {
        let (found, _) = judge(
            vec![],
            &measured(&[("main.t", 3)], None),
            &measured(&[("main.t", 1)], None),
            &NOTHING,
        );
        assert_eq!(
            rules(&found),
            [("MG105", Severity::Error, "main.t".to_string())]
        );
    }

    #[test]
    fn what_was_not_measured_is_not_judged() {
        let before = measured(&[], Some(&[("policy p on main.t", "using (true)")]));
        let changed = measured(&[], Some(&[("policy p on main.t", "using (false)")]));
        let (found, _) = judge(vec![], &before, &changed, &NOTHING);
        assert_eq!(
            rules(&found).first().map(|r| r.0),
            Some("MG801"),
            "{found:?}"
        );
        // The same change, read on a run that did not measure unmodelled objects (a rehearsal): nothing to judge.
        let (found, _) = judge(vec![], &measured(&[], None), &measured(&[], None), &NOTHING);
        assert!(found.is_empty(), "{found:?}");
    }
}
