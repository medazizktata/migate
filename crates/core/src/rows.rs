//! Rows and values the migrations lost (MG105, MG106), counted in the sandbox's database before and after: what the
//! schema diff cannot see, since a migration can delete rows or blank a column and leave the schema as it was.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Finding, Severity};

/// An error per table (`namespace.table`) holding fewer rows after the migrations, and per column
/// (`namespace.table.column`) holding fewer non-NULL values in a table that kept its rows.
pub fn lost(
    rows_before: &BTreeMap<String, u64>,
    rows_after: &BTreeMap<String, u64>,
    values_before: &BTreeMap<String, u64>,
    values_after: &BTreeMap<String, u64>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut lost_rows = BTreeSet::new();
    for (table, &now) in rows_after {
        if let Some(&was) = rows_before.get(table)
            && now < was
        {
            findings.push(Finding::new(
                "MG105",
                Severity::Error,
                table.clone(),
                format!("{was} rows before the migrations, {now} after"),
            ));
            lost_rows.insert(table.as_str());
        }
    }
    // Values a migration blanked without losing a row; a table that lost rows is already reported.
    for (column, &now) in values_after {
        let table = column.rsplit_once('.').map_or(column.as_str(), |(t, _)| t);
        if let Some(&was) = values_before.get(column)
            && now < was
            && !lost_rows.contains(table)
        {
            findings.push(Finding::new(
                "MG106",
                Severity::Error,
                column.clone(),
                format!("{was} values before the migrations, {now} after"),
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
    }

    fn found(
        rb: &[(&str, u64)],
        ra: &[(&str, u64)],
        vb: &[(&str, u64)],
        va: &[(&str, u64)],
    ) -> Vec<(&'static str, String)> {
        lost(&counts(rb), &counts(ra), &counts(vb), &counts(va))
            .into_iter()
            .map(|f| (f.rule, f.object))
            .collect()
    }

    #[test]
    fn fewer_rows_or_values_are_errors_and_a_table_is_reported_once() {
        assert_eq!(
            found(
                &[("public.t", 3)],
                &[("public.t", 1)],
                &[("public.t.a", 3)],
                &[("public.t.a", 1)]
            ),
            [("MG105", "public.t".to_string())]
        );
        assert_eq!(
            found(
                &[("public.t", 3)],
                &[("public.t", 3)],
                &[("public.t.a", 3)],
                &[("public.t.a", 1)]
            ),
            [("MG106", "public.t.a".to_string())]
        );
        // More rows, a new table, a dropped one (the diff's to report): nothing lost here.
        assert!(
            found(
                &[("public.t", 3)],
                &[("public.t", 5), ("public.n", 0)],
                &[],
                &[]
            )
            .is_empty()
        );
        assert!(found(&[("public.t", 3)], &[], &[], &[]).is_empty());
    }
}
