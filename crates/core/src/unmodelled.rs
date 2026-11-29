//! Changes to what the schema model does not cover (MG801): a policy, a domain, an exclusion constraint, a role's
//! settings and the like, read by the engine as a key and a definition. migate says it did not judge them rather than
//! passing them in silence.

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::category::{POLICY, ROW_LEVEL_SECURITY};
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
        // The tests connect as the sandbox's superuser, which row-level security never restricts.
        let judged = if [POLICY, ROW_LEVEL_SECURITY].iter().any(|p| {
            key.strip_prefix(p)
                .is_some_and(|rest| rest.starts_with(' '))
        }) {
            "and the tests connect as a superuser, which no policy restricts: unless they switch to another role, \
             not judged by the base version's tests either"
        } else {
            "so only the base version's tests judged it"
        };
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
        let policy = changed(&map(&[]), &map(&[("policy public.t.own", "r")]));
        assert!(
            policy[0].message.contains("no policy restricts"),
            "{}",
            policy[0].message
        );
    }
}
