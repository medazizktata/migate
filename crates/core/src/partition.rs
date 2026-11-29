//! Partitions attached or detached (MG216). The schema snapshot leaves partitions out (they repeat their parent's
//! columns), so the engine lists each as a catalogue entry outside the model: `partition <namespace.table>`, whose
//! definition starts with its parent's name. A table attached as a partition leaves the snapshot without being
//! dropped, and a column change on a partitioned table locks each partition as well as the parent.

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::category::PARTITION;
use crate::schema::{Kind, Snapshot};
use crate::{Finding, Severity};

/// `unmodelled_*` are the engine's entries outside the model before and after the migrations; `before` is the base
/// version's schema. Replaces the drop (MG101) and the "not checked" (MG801) a table attached or detached would
/// otherwise get with one MG216, and keeps one MG411 per partitioned table.
pub fn judge(
    findings: &mut Vec<Finding>,
    unmodelled_before: &BTreeMap<String, String>,
    unmodelled_after: &BTreeMap<String, String>,
    before: &Snapshot,
) {
    let parents = |m: &BTreeMap<String, String>| -> BTreeMap<String, String> {
        m.iter()
            .filter_map(|(key, def)| {
                Some((
                    key.strip_prefix(PARTITION)?.strip_prefix(' ')?.to_string(),
                    def.split(' ').next()?.to_string(),
                ))
            })
            .collect()
    };
    let (was, now) = (parents(unmodelled_before), parents(unmodelled_after));
    let moved = |child: &str| was.contains_key(child) != now.contains_key(child);
    let checked = |child: &str| {
        let (ns, name) = child.split_once('.').unwrap_or(("", child));
        before.objects().iter().any(|o| {
            o.kind() == Kind::Check && o.namespace == ns && o.parent.as_deref() == Some(name)
        })
    };
    // An attached table's drop, and the "not checked" of a partition attached or detached: MG216 below says more.
    let replaced = |f: &Finding| {
        let attached =
            f.rule == "MG101" && now.contains_key(&f.object) && !was.contains_key(&f.object);
        let listed = f.rule == "MG801"
            && f.object
                .strip_prefix(PARTITION)
                .and_then(|r| r.strip_prefix(' '))
                .is_some_and(moved);
        attached || listed
    };
    findings.retain(|f| !replaced(f));
    let locked: BTreeSet<String> = findings
        .iter()
        .filter(|f| f.rule == "MG411")
        .map(|f| f.object.clone())
        .collect();
    findings.retain(|f| {
        !(f.rule == "MG411"
            && now
                .get(&f.object)
                .or(was.get(&f.object))
                .is_some_and(|parent| locked.contains(parent)))
    });
    for (child, parent) in now.iter().filter(|(c, _)| !was.contains_key(*c)) {
        findings.push(if checked(child) {
            Finding::new(
                "MG216",
                Severity::Note,
                child,
                format!(
                    "attached as a partition of {parent}; a CHECK on it lets ATTACH skip the scan of its rows when \
                     it matches the bound"
                ),
            )
        } else {
            Finding::new(
                "MG216",
                Severity::Warning,
                child,
                format!(
                    "attached as a partition of {parent}: ATTACH scans every row of {child} to check the partition \
                     bound, holding a lock that blocks writes to it. Add a CHECK matching the bound first (NOT VALID, \
                     then VALIDATE CONSTRAINT), and ATTACH skips the scan"
                ),
            )
        });
    }
    for (child, parent) in was.iter().filter(|(c, _)| !now.contains_key(*c)) {
        findings.push(Finding::new(
            "MG216",
            Severity::Warning,
            child,
            format!("detached from {parent}: the running app's queries on {parent} no longer see its rows"),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Detail, Object};

    fn entries(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(child, parent)| {
                (
                    format!("partition {child}"),
                    format!("{parent} FOR VALUES ..."),
                )
            })
            .collect()
    }

    fn base(check_on: Option<&str>) -> Snapshot {
        let objects = check_on
            .map(|t| Object {
                namespace: "public".into(),
                name: "bound".into(),
                parent: Some(t.into()),
                detail: Detail::Check {
                    expression: "at >= '2027-01-01'".into(),
                    validated: true,
                },
            })
            .into_iter()
            .collect();
        Snapshot::new("test", None, [Kind::Check].into_iter().collect(), objects).unwrap()
    }

    fn judged(
        findings: Vec<Finding>,
        was: &[(&str, &str)],
        now: &[(&str, &str)],
        before: &Snapshot,
    ) -> Vec<(&'static str, Severity, String)> {
        let mut findings = findings;
        judge(&mut findings, &entries(was), &entries(now), before);
        findings
            .into_iter()
            .map(|f| (f.rule, f.severity, f.object))
            .collect()
    }

    fn f(rule: &'static str, object: &str) -> Finding {
        Finding::new(rule, Severity::Warning, object, "x")
    }

    #[test]
    fn an_attached_table_is_not_dropped_and_its_scan_is_a_warning_without_a_check() {
        let attach = || vec![f("MG101", "public.e26"), f("MG801", "partition public.e26")];
        assert_eq!(
            judged(
                attach(),
                &[],
                &[("public.e26", "public.events")],
                &base(None)
            ),
            [("MG216", Severity::Warning, "public.e26".to_string())]
        );
        assert_eq!(
            judged(
                attach(),
                &[],
                &[("public.e26", "public.events")],
                &base(Some("e26"))
            ),
            [("MG216", Severity::Note, "public.e26".to_string())]
        );
    }

    #[test]
    fn a_detached_partition_is_a_warning_and_a_partitioned_table_is_locked_once() {
        assert_eq!(
            judged(
                vec![f("MG801", "partition public.e25")],
                &[("public.e25", "public.events")],
                &[],
                &base(None)
            ),
            [("MG216", Severity::Warning, "public.e25".to_string())]
        );
        let stays = [("public.e25", "public.events")];
        assert_eq!(
            judged(
                vec![f("MG411", "public.events"), f("MG411", "public.e25")],
                &stays,
                &stays,
                &base(None)
            ),
            [("MG411", Severity::Warning, "public.events".to_string())]
        );
        // A partition's own lock stays when its parent is not locked; a real drop stays a drop.
        assert_eq!(
            judged(vec![f("MG411", "public.e25")], &stays, &stays, &base(None)).len(),
            1
        );
        assert_eq!(
            judged(vec![f("MG101", "public.gone")], &[], &[], &base(None)).len(),
            1
        );
    }
}
