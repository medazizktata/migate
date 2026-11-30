//! Changes to what the schema model does not cover (MG801): a policy, a domain, an exclusion constraint, a role's
//! settings and the like, read by the engine as a key and a definition. migate says it did not judge them rather than
//! passing them in silence.

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::category::{INCLUDE_INDEX, POLICY, ROW_LEVEL_SECURITY, VIEW_INDEX};
use crate::{Finding, Severity};

/// A warning per key added, removed or with a different definition after the migrations.
pub fn changed(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for key in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let what = match (before.get(key), after.get(key)) {
            (Some(was), Some(now)) if was == now => continue,
            (None, _) => "added",
            (_, None) => "removed",
            _ => "changed",
        };
        let of = |category: &str| {
            key.strip_prefix(category)
                .is_some_and(|rest| rest.starts_with(' '))
        };
        // The tests connect as the sandbox's superuser, which row-level security never restricts.
        let judged = if of(POLICY) || of(ROW_LEVEL_SECURITY) {
            "and the tests connect as a superuser, which no policy restricts: unless they switch to another role, \
             not judged by the base version's tests either"
        } else {
            "so only the base version's tests judged it"
        };
        // A new index that enforces nothing changes no row and refuses no query: only how fast reads go.
        if what == "added"
            && (of(VIEW_INDEX) || of(INCLUDE_INDEX))
            && after
                .get(key)
                .is_some_and(|def| !def.starts_with("CREATE UNIQUE"))
        {
            findings.push(Finding::new(
                "MG801",
                Severity::Note,
                key.clone(),
                "added; migate's schema model does not cover it, but an index that is not unique cannot break the \
                 running app",
            ));
            continue;
        }
        findings.push(Finding::new(
            "MG801",
            Severity::Warning,
            key.clone(),
            format!("{what}; migate's schema model does not cover it, {judged}"),
        ));
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn each_change_outside_the_model_is_named_as_not_checked() {
        let before = map(&[
            ("domain public.email", "text"),
            ("policy public.t.own", "r"),
            ("rule public.t.r", "x"),
        ]);
        let after = map(&[
            ("domain public.email", "citext"),
            ("policy public.t.own", "r"),
            ("statistics public.s", "y"),
        ]);
        let f: Vec<(String, String)> = changed(&before, &after)
            .into_iter()
            .map(|f| {
                (
                    f.object,
                    f.message.split(';').next().unwrap_or_default().to_string(),
                )
            })
            .collect();
        assert_eq!(
            f,
            [
                ("domain public.email".to_string(), "changed".to_string()),
                ("rule public.t.r".to_string(), "removed".to_string()),
                ("statistics public.s".to_string(), "added".to_string()),
            ]
        );
        // A new index that is not unique, on a materialized view or with INCLUDE columns, is a note; a unique one can
        // refuse the running app's writes or its REFRESH, and a changed or removed one stays a warning.
        let index = |def: &str| map(&[("index on a materialized view public.v.v_i", def)]);
        let severities = |before: &BTreeMap<String, String>, after: &BTreeMap<String, String>| {
            changed(before, after)
                .into_iter()
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        let plain = "CREATE INDEX v_i ON public.v USING btree (a)";
        let unique = "CREATE UNIQUE INDEX v_i ON public.v USING btree (a)";
        assert_eq!(severities(&map(&[]), &index(plain)), [Severity::Note]);
        assert_eq!(
            severities(
                &map(&[]),
                &map(&[("index with INCLUDE columns public.t.t_i", plain)])
            ),
            [Severity::Note]
        );
        assert_eq!(severities(&map(&[]), &index(unique)), [Severity::Warning]);
        assert_eq!(severities(&index(plain), &map(&[])), [Severity::Warning]);
        assert_eq!(
            severities(&index(plain), &index(unique)),
            [Severity::Warning]
        );
        assert_eq!(
            severities(&map(&[]), &map(&[("rule public.t.r", plain)])),
            [Severity::Warning]
        );
        let policy = changed(&map(&[]), &map(&[("policy public.t.own", "r")]));
        assert!(
            policy[0].message.contains("no policy restricts"),
            "{}",
            policy[0].message
        );
    }
}
