//! Production's migration history against the repository and the ledger (P3, at release). Pure: the release job reads
//! what production recorded and passes it in; MG010-MG012 come out.

use crate::ledger::Ledger;
use crate::order::Migration;
use crate::{Finding, Severity};

/// Whether `value`, as a history table stores it, records `m`: by version (Rails), by full name (Payload, Prisma,
/// Wrangler) or as `group/version` (Django).
fn records(value: &str, m: &Migration) -> bool {
    value == m.version
        || value == m.id
        || (!m.group.is_empty() && value == format!("{}/{}", m.group, m.version))
}

/// What a migrate run that exited 0 left out, by the history it wrote.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Migrations the tool did not run.
    pub skipped: Vec<String>,
    /// Migrations of a graph group (a Django app) the history never names: the project has not installed the app, as
    /// with a test's own, or gives it a label other than its folder's name. Which of the two, migate cannot tell.
    pub unknown: Vec<String>,
}

/// The migrations of `repo` the history does not hold after a run (`after`; `before` is what it held at the start).
pub fn left_out(before: &[String], after: &[String], repo: &[Migration]) -> LeftOut {
    let known = |group: &str| {
        group.is_empty()
            || after
                .iter()
                .any(|v| v.split_once('/').is_none_or(|(g, _)| g == group))
    };
    // This run recorded the migration's name under another app: the app's label differs from its folder's name.
    let relabelled = |m: &Migration| {
        after.iter().any(|v| {
            v.split_once('/').is_some_and(|(_, name)| name == m.version) && !before.contains(v)
        })
    };
    let mut out = LeftOut::default();
    for m in repo {
        if after.iter().any(|v| records(v, m)) {
            continue;
        }
        if known(&m.group) {
            out.skipped.push(m.id.clone());
        } else if !relabelled(m) {
            out.unknown.push(m.id.clone());
        }
    }
    out
}

/// Every difference between what production ran (`applied`, as its history table stores it), the repository's
/// migrations and the ledger the releases wrote.
pub fn compare(applied: &[String], repo: &[Migration], ledger: &Ledger) -> Vec<Finding> {
    // A graph migrator records third-party apps' migrations too (Django's auth, admin...); the project ships none of
    // their files, so only the groups it ships are compared.
    let groups: std::collections::BTreeSet<&str> = repo
        .iter()
        .map(|m| m.group.as_str())
        .filter(|g| !g.is_empty())
        .collect();
    let shipped = |value: &str| {
        groups.is_empty()
            || value
                .split_once('/')
                .is_none_or(|(group, _)| groups.contains(group))
    };
    let mut out = Vec::new();
    for value in applied.iter().filter(|v| shipped(v)) {
        match repo.iter().find(|m| records(value, m)) {
            None => out.push(Finding::new(
                "MG010",
                Severity::Error,
                value.as_str(),
                "production ran this migration, and the repository has no file for it: it came from another branch, \
                 or its file was deleted"
                    .to_string(),
            )),
            Some(m) if !ledger.contains_key(&m.id) => out.push(Finding::new(
                "MG011",
                Severity::Error,
                m.id.as_str(),
                "production ran this migration, but no release recorded it in the ledger: it ran outside a release"
                    .to_string(),
            )),
            Some(_) => {}
        }
    }
    for id in ledger.keys() {
        // With the migration's file gone, a history that stores versions still names it: the id starts with the
        // version and a separator (`20260101000000` in `20260101000000_init`).
        let names_id = |value: &str| {
            id.strip_prefix(value)
                .is_some_and(|rest| rest.starts_with(['_', '-', '.']))
        };
        let ran = applied.iter().any(|value| {
            value == id || names_id(value) || repo.iter().any(|m| &m.id == id && records(value, m))
        });
        if !ran {
            out.push(Finding::new(
                "MG012",
                Severity::Error,
                id.as_str(),
                "the ledger records this migration as run, but production has no record of it: it was rolled back, \
                 or the ledger was written without it running"
                    .to_string(),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Entry;

    fn ledger(ids: &[&str]) -> Ledger {
        ids.iter()
            .map(|id| {
                (
                    id.to_string(),
                    Entry {
                        sha256: String::new(),
                        code_sha256: String::new(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_deleted_file_is_mg010_and_production_still_ran_it() {
        // The history stores the version; the ledger the full id. With the file gone, they still name one migration.
        let found = compare(
            &["20260101000000".to_string()],
            &[],
            &ledger(&["20260101000000_init"]),
        );
        assert_eq!(rules(&found), [("MG010", "20260101000000")]);
        // A ledger id whose version production never ran is still MG012.
        let found = compare(
            &["20260101000000".to_string()],
            &[],
            &ledger(&["20260102000000_other"]),
        );
        assert!(
            rules(&found).contains(&("MG012", "20260102000000_other")),
            "{found:?}"
        );
    }

    fn rules(f: &[Finding]) -> Vec<(&str, &str)> {
        f.iter().map(|f| (f.rule, f.object.as_str())).collect()
    }

    #[test]
    fn each_difference_has_its_rule_and_agreement_has_none() {
        let repo = [
            Migration::linear("20260101_orders", "20260101"),
            Migration::linear("20260102_total", "20260102"),
        ];
        let both = ledger(&["20260101_orders", "20260102_total"]);
        let ran = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(compare(&ran(&["20260101", "20260102"]), &repo, &both).is_empty());
        assert_eq!(
            rules(&compare(
                &ran(&["20260101", "20260102", "20991231"]),
                &repo,
                &both
            )),
            [("MG010", "20991231")]
        );
        assert_eq!(
            rules(&compare(
                &ran(&["20260101", "20260102"]),
                &repo,
                &ledger(&["20260101_orders"])
            )),
            [("MG011", "20260102_total")]
        );
        assert_eq!(
            rules(&compare(&ran(&["20260101"]), &repo, &both)),
            [("MG012", "20260102_total")]
        );
    }

    #[test]
    fn a_migration_the_history_does_not_hold_was_left_out() {
        let repo = [
            Migration::linear("20260101_orders", "20260101"),
            Migration::linear("20260102_total", "20260102"),
        ];
        let ran = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // By version (Rails) or by full name (Prisma); an empty history holds none.
        for all in [
            ["20260101", "20260102"],
            ["20260101_orders", "20260102_total"],
        ] {
            assert_eq!(left_out(&[], &ran(&all), &repo), LeftOut::default());
        }
        assert_eq!(
            left_out(&[], &ran(&["20260101"]), &repo).skipped,
            ["20260102_total"]
        );
        assert_eq!(left_out(&[], &[], &repo).skipped.len(), 2);
    }

    #[test]
    fn an_app_the_history_never_names_is_unknown_not_skipped() {
        let app = |group: &str, version: &str| Migration {
            id: format!("{group}.{version}"),
            version: version.into(),
            group: group.into(),
            parents: Vec::new(),
        };
        let ran = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let repo = [app("shop", "0001_initial"), app("shop", "0002_more")];
        // Installed: a missing migration was skipped.
        let left = left_out(
            &[],
            &ran(&["auth/0001_initial", "shop/0001_initial"]),
            &repo,
        );
        assert_eq!(left.skipped, ["shop.0002_more"]);
        assert!(left.unknown.is_empty(), "{left:?}");
        // Never named. Another app's migration of the same name, there before the run, says nothing about this one.
        let before = ran(&["auth/0001_initial"]);
        let left = left_out(&before, &before, &repo);
        assert!(left.skipped.is_empty(), "{left:?}");
        assert_eq!(left.unknown, ["shop.0001_initial", "shop.0002_more"]);
        // Recorded by this run under the app's own label, `store`.
        let after = ran(&["auth/0001_initial", "store/0001_initial", "store/0002_more"]);
        assert_eq!(left_out(&before, &after, &repo), LeftOut::default());
    }

    #[test]
    fn django_history_names_app_and_migration() {
        let m = Migration {
            id: "shop.0001_initial".into(),
            version: "0001_initial".into(),
            group: "shop".into(),
            parents: Vec::new(),
        };
        let f = compare(
            &["shop/0001_initial".to_string()],
            std::slice::from_ref(&m),
            &ledger(&["shop.0001_initial"]),
        );
        assert!(f.is_empty(), "{f:?}");
        // Django's own apps (auth, admin...) record their migrations too; the project ships none of their files.
        let f = compare(
            &[
                "auth/0001_initial".to_string(),
                "shop/0001_initial".to_string(),
                "shop/0002_gone".to_string(),
            ],
            &[m],
            &ledger(&["shop.0001_initial"]),
        );
        assert_eq!(rules(&f), [("MG010", "shop/0002_gone")]);
    }
}
