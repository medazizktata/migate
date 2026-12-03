//! Whether the migrations rewrote a table (MG412), and what that says of the diff's "it can rewrite the table"
//! (MG206, MG208): the sandbox compares the files of each table and its indexes before and after.

use std::collections::{BTreeMap, BTreeSet};

use crate::schema::{Detail, Kind, Snapshot};
use crate::{Finding, Severity};

/// `storage_*` maps `namespace.table` to its files and its indexes', `name=file` joined by commas (empty maps for an
/// engine that does not tell). A table kept its storage when no table or index there before and after got a new file;
/// a new index is not a rewrite. A kept table turns MG206's type change and MG208's new generated column into notes.
/// Not a new collation, which changes how values sort and compare, nor a column made GENERATED ALWAYS AS IDENTITY,
/// which refuses the running app's explicit values; and not timestamp to timestamptz, which is in place
/// only in a UTC session, unless `zone_given` (the migration or the project's settings give the session's zone). A
/// rewritten table that no type change or emptying explains is MG412.
pub fn judge(
    findings: &mut Vec<Finding>,
    storage_before: &BTreeMap<String, String>,
    storage_after: &BTreeMap<String, String>,
    before: &Snapshot,
    after: &Snapshot,
    zone_given: bool,
    dropped: &[String],
) {
    fn files(s: &str) -> BTreeMap<&str, &str> {
        s.split(',').filter_map(|e| e.split_once('=')).collect()
    }
    // An index the migrations dropped by name and built again has a new file of their own making, not a rewrite's.
    // shortcut: one a later ALTER in the same change rebuilds as well is excused too; tell them apart if seen.
    let rebuilt_by_name = |table: &str, rel: &str| {
        table.rsplit_once('.').is_none_or(|(_, t)| t != rel)
            && dropped.iter().any(|d| d == &rel.to_lowercase())
    };
    let rewritten: BTreeSet<&String> = storage_before
        .iter()
        .filter(|(table, was)| {
            storage_after.get(*table).is_some_and(|now| {
                let now = files(now);
                files(was).iter().any(|(rel, file)| {
                    now.get(rel).is_some_and(|f| f != file) && !rebuilt_by_name(table, rel)
                })
            })
        })
        .map(|(table, _)| table)
        .collect();
    // Per table, the indexes the migrations dropped by name and built again: excused from a rewrite, not storage kept.
    let rebuilt = |table: &str| -> Vec<&str> {
        let (Some(was), Some(now)) = (storage_before.get(table), storage_after.get(table)) else {
            return Vec::new();
        };
        let now = files(now);
        files(was)
            .into_iter()
            .filter(|(rel, file)| {
                now.get(rel).is_some_and(|f| f != file) && rebuilt_by_name(table, rel)
            })
            .map(|(rel, _)| rel)
            .collect()
    };
    let column = |snap: &Snapshot, label: &str| {
        snap.objects()
            .iter()
            .find(|o| {
                o.kind() == Kind::Column
                    && label
                        == format!(
                            "{}.{}.{}",
                            o.namespace,
                            o.parent.as_deref().unwrap_or_default(),
                            o.name
                        )
            })
            .and_then(|o| match &o.detail {
                Detail::Column(c) => Some(c.data_type.raw.clone()),
                _ => None,
            })
    };
    for f in findings
        .iter_mut()
        .filter(|f| matches!(f.rule, "MG206" | "MG208") && f.severity == Severity::Warning)
        .filter(|f| !(f.rule == "MG206" && f.message.starts_with("collation")))
        .filter(|f| !(f.rule == "MG208" && f.message.starts_with("now GENERATED ALWAYS")))
    {
        let table = f.object.rsplit_once('.').map_or("", |(t, _)| t);
        let zoned = column(before, &f.object)
            .is_some_and(|t| t.starts_with("timestamp") && !t.contains("with time zone"))
            && column(after, &f.object).is_some_and(|t| t.contains("with time zone"));
        if (!zoned || zone_given)
            && storage_before.contains_key(table)
            && storage_after.contains_key(table)
            && !rewritten.iter().any(|t| *t == table)
        {
            f.severity = Severity::Note;
            let again = rebuilt(table);
            if again.is_empty() {
                f.message.push_str(
                    "; the table and its indexes kept their storage in the sandbox: changed in place, no rewrite",
                );
            } else {
                f.message.push_str(&format!(
                    "; the table kept its storage in the sandbox (changed in place, no rewrite); {}, dropped and \
                     built again by the migrations, is a new index, whose build locks the table and takes time on \
                     production's rows",
                    again.join(", ")
                ));
            }
        }
    }
    for table in rewritten {
        let explained = findings.iter().any(|f| {
            matches!(f.rule, "MG205" | "MG206" | "MG208" | "MG217" | "MG107")
                && (f.object == *table || f.object.starts_with(&format!("{table}.")))
        });
        if !explained {
            findings.push(Finding::new(
                "MG412",
                Severity::Warning,
                table,
                "rewritten in the sandbox: its files or an index's were replaced (VACUUM FULL, CLUSTER, a volatile \
                 default, SET TABLESPACE), and production's copy blocks the app's writes for as long as its rows take \
                 to copy",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, DataType, Object, TypeFamily};

    fn snap(columns: &[(&str, &str)]) -> Snapshot {
        let mut objects = vec![
            Object {
                namespace: "public".into(),
                name: "public".into(),
                parent: None,
                detail: Detail::Namespace {},
            },
            Object {
                namespace: "public".into(),
                name: "t".into(),
                parent: None,
                detail: Detail::Table {
                    strict: false,
                    without_rowid: false,
                    unlogged: false,
                },
            },
        ];
        for (i, (name, raw)) in columns.iter().enumerate() {
            objects.push(Object {
                namespace: "public".into(),
                name: (*name).into(),
                parent: Some("t".into()),
                detail: Detail::Column(Column {
                    ordinal: i as u32,
                    data_type: DataType {
                        raw: (*raw).into(),
                        family: TypeFamily::Text,
                        length: None,
                        precision: None,
                        scale: None,
                    },
                    nullable: true,
                    default: None,
                    generated: None,
                    identity: false,
                    identity_always: false,
                    collation: None,
                }),
            });
        }
        Snapshot::new(
            "test",
            None,
            [Kind::Namespace, Kind::Table, Kind::Column]
                .into_iter()
                .collect(),
            objects,
        )
        .unwrap()
    }

    fn storage(files: &str) -> BTreeMap<String, String> {
        [("public.t".to_string(), files.to_string())]
            .into_iter()
            .collect()
    }

    fn warn(rule: &'static str, object: &str, message: &str) -> Finding {
        Finding::new(rule, Severity::Warning, object, message)
    }

    /// The (rule, severity) of each finding after judging `findings` with the table's files going from `was` to `now`.
    fn judged(
        mut findings: Vec<Finding>,
        was: &str,
        now: &str,
        before: &Snapshot,
        after: &Snapshot,
        zone: bool,
    ) -> Vec<(&'static str, Severity)> {
        judge(
            &mut findings,
            &storage(was),
            &storage(now),
            before,
            after,
            zone,
            &[],
        );
        findings.into_iter().map(|f| (f.rule, f.severity)).collect()
    }

    #[test]
    fn an_index_rebuilt_by_name_is_not_said_to_have_kept_its_storage() {
        // The migration dropped t_i and built it again: the note must not claim the indexes kept their storage.
        let (b, a) = (
            snap(&[("c", "character varying(20)")]),
            snap(&[("c", "text")]),
        );
        let mut findings = vec![warn("MG206", "public.t.c", "type changed")];
        judge(
            &mut findings,
            &storage("t=1,t_i=2"),
            &storage("t=1,t_i=3"),
            &b,
            &a,
            false,
            &["t_i".to_string()],
        );
        assert_eq!(findings[0].severity, Severity::Note);
        assert!(
            !findings[0].message.contains("its indexes kept"),
            "{}",
            findings[0].message
        );
        assert!(
            findings[0].message.contains("t_i, dropped and built again"),
            "{}",
            findings[0].message
        );
    }

    #[test]
    fn a_change_the_table_kept_its_files_through_is_a_note() {
        let (b, a) = (
            snap(&[("c", "character varying(20)")]),
            snap(&[("c", "text")]),
        );
        let change = || vec![warn("MG206", "public.t.c", "type changed")];
        assert_eq!(
            judged(change(), "t=1,t_i=2", "t=1,t_i=2", &b, &a, false),
            [("MG206", Severity::Note)]
        );
        // A new index beside it is not a rewrite.
        assert_eq!(
            judged(change(), "t=1", "t=1,t_new=9", &b, &a, false),
            [("MG206", Severity::Note)]
        );
        // The table or an index got new files: the warning stands, and MG206 explains the rewrite.
        assert_eq!(
            judged(change(), "t=1,t_i=2", "t=1,t_i=3", &b, &a, false),
            [("MG206", Severity::Warning)]
        );
        // An index the migrations dropped by name and built again: their own new file, not a rewrite. The table's
        // own file is never excused.
        for (was, now, want) in [
            ("t=1,t_i=2", "t=1,t_i=3", Severity::Note),
            ("t=1,t_i=2", "t=4,t_i=3", Severity::Warning),
        ] {
            let mut f = change();
            judge(
                &mut f,
                &storage(was),
                &storage(now),
                &b,
                &a,
                false,
                &["t_i".into(), "t".into()],
            );
            assert_eq!(f[0].severity, want, "{was} -> {now}");
        }
        // No storage told (another engine): nothing changes.
        let mut f = change();
        judge(
            &mut f,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &b,
            &a,
            false,
            &[],
        );
        assert_eq!(f[0].severity, Severity::Warning);
    }

    #[test]
    fn what_is_not_only_a_rewrite_keeps_its_warning() {
        let same = snap(&[("c", "text")]);
        assert_eq!(
            judged(
                vec![warn("MG206", "public.t.c", "collation changed")],
                "t=1",
                "t=1",
                &same,
                &same,
                false
            ),
            [("MG206", Severity::Warning)]
        );
        // An identity that refuses given values. Any other MG208 kept in place is a note.
        assert_eq!(
            judged(
                vec![warn(
                    "MG208",
                    "public.t.c",
                    "now GENERATED ALWAYS AS IDENTITY: ..."
                )],
                "t=1",
                "t=1",
                &same,
                &same,
                false
            ),
            [("MG208", Severity::Warning)]
        );
        let (none, new) = (snap(&[]), snap(&[("c", "text")]));
        assert_eq!(
            judged(
                vec![warn("MG208", "public.t.c", "added")],
                "t=1",
                "t=1",
                &none,
                &new,
                false
            ),
            [("MG208", Severity::Note)]
        );
    }

    #[test]
    fn timestamp_to_timestamptz_needs_the_zone_given() {
        let b = snap(&[("at", "timestamp without time zone")]);
        let a = snap(&[("at", "timestamp with time zone")]);
        let change = || vec![warn("MG206", "public.t.at", "type changed")];
        assert_eq!(
            judged(change(), "t=1", "t=1", &b, &a, false),
            [("MG206", Severity::Warning)]
        );
        assert_eq!(
            judged(change(), "t=1", "t=1", &b, &a, true),
            [("MG206", Severity::Note)]
        );
    }

    #[test]
    fn a_rewrite_nothing_explains_is_mg412() {
        let s = snap(&[("c", "text")]);
        assert_eq!(
            judged(vec![], "t=1", "t=2", &s, &s, false),
            [("MG412", Severity::Warning)]
        );
        assert_eq!(
            judged(
                vec![Finding::new(
                    "MG107",
                    Severity::Error,
                    "public.t",
                    "emptied"
                )],
                "t=1",
                "t=2",
                &s,
                &s,
                false
            ),
            [("MG107", Severity::Error)]
        );
        // A narrowing type change already says what rewrote it.
        assert_eq!(
            judged(
                vec![Finding::new(
                    "MG205",
                    Severity::Error,
                    "public.t.c",
                    "type narrowed"
                )],
                "t=1",
                "t=2",
                &s,
                &s,
                false
            ),
            [("MG205", Severity::Error)]
        );
        assert!(judged(vec![], "t=1", "t=1,t_new=9", &s, &s, false).is_empty());
    }
}
