//! Rows and values the migrations lost (MG105, MG106), or left differently in another time zone (MG108), counted in the sandbox's database before and after: what the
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

/// An error per column (`namespace.table.column`) whose values changed while its table kept its rows and the column
/// kept its non-NULL count and its type (`retyped` lists those whose type changed, reported by their own rules): an
/// UPDATE overwrote what the running app wrote. `digests_*` fingerprint each column's values; a column with no
/// fingerprint before or after (added, dropped, an engine that does not tell) is not judged.
pub fn overwritten(
    rows_before: &BTreeMap<String, u64>,
    rows_after: &BTreeMap<String, u64>,
    values_before: &BTreeMap<String, u64>,
    values_after: &BTreeMap<String, u64>,
    digests_before: &BTreeMap<String, String>,
    digests_after: &BTreeMap<String, String>,
    retyped: &BTreeSet<String>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (column, now) in digests_after {
        let table = column.rsplit_once('.').map_or(column.as_str(), |(t, _)| t);
        let same = |a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>, k: &str| {
            a.get(k).is_some_and(|x| b.get(k) == Some(x))
        };
        if digests_before.get(column).is_some_and(|was| was != now)
            && same(rows_before, rows_after, table)
            && same(values_before, values_after, column)
            && !retyped.contains(column)
        {
            findings.push(Finding::new(
                "MG106",
                Severity::Error,
                column.clone(),
                format!(
                    "values overwritten: the table kept its {} rows and the column its non-NULL count, but they hold \
                     other values after the migrations (an UPDATE replaced what the running app wrote)",
                    rows_after.get(table).copied().unwrap_or(0)
                ),
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_replaced_in_place_are_overwritten_and_nothing_else_is() {
        let n = |pairs: &[(&str, u64)]| {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect::<BTreeMap<_, _>>()
        };
        let d = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<BTreeMap<_, _>>()
        };
        let rows = n(&[("public.t", 3)]);
        let values = n(&[("public.t.a", 3), ("public.t.b", 3)]);
        let before = d(&[("public.t.a", "x1"), ("public.t.b", "y1")]);
        let found = |after: BTreeMap<String, String>, retyped: &[&str]| {
            let retyped = retyped.iter().map(|s| (*s).to_string()).collect();
            overwritten(&rows, &rows, &values, &values, &before, &after, &retyped)
                .into_iter()
                .map(|f| f.object)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found(d(&[("public.t.a", "x2"), ("public.t.b", "y1")]), &[]),
            ["public.t.a"]
        );
        assert!(found(before.clone(), &[]).is_empty(), "unchanged");
        assert!(
            found(
                d(&[("public.t.a", "x2"), ("public.t.b", "y1")]),
                &["public.t.a"]
            )
            .is_empty(),
            "retyped"
        );
        assert!(
            found(
                d(&[
                    ("public.t.a", "x1"),
                    ("public.t.b", "y1"),
                    ("public.t.c", "z")
                ]),
                &[]
            )
            .is_empty(),
            "added"
        );
    }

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

/// What one migration of the same rows left: each column's value digest and non-NULL count, each table's rows.
pub type Migrated<'a> = (
    &'a BTreeMap<String, String>,
    &'a BTreeMap<String, u64>,
    &'a BTreeMap<String, u64>,
);

/// An error per column (`namespace.table.column`) or table whose values or rows differ between the same rows migrated
/// in `zone` (production's: `here`) and in `other` (`elsewhere`, `None` when the migrations failed there only), read by
/// the same reader in the same zone. `again` migrated them once more in `zone`: what differs between `here` and
/// `again` follows the clock (`now()`), not the zone, and is left out.
pub fn zone_dependent(
    zone: &str,
    other: &str,
    here: Migrated,
    elsewhere: Option<Migrated>,
    again: Migrated,
) -> Vec<Finding> {
    let why = format!(
        "when the migrations run in {other} instead of {zone}: the result depends on the session's time zone, so \
         production, staging and replicas in other zones get different data. Set the zone in the migration (SET LOCAL \
         TimeZone, SET time_zone) or convert with an explicit one (AT TIME ZONE 'UTC')"
    );
    let Some(there) = elsewhere else {
        return vec![Finding::new(
            "MG108",
            Severity::Error,
            "head migrations",
            format!("fail {why}"),
        )];
    };
    let differ = |a: Migrated, b: Migrated, k: &String| {
        a.0.get(k) != b.0.get(k) || a.1.get(k) != b.1.get(k) || a.2.get(k) != b.2.get(k)
    };
    let mut keys: BTreeSet<&String> = here.0.keys().chain(here.2.keys()).collect();
    keys.extend(there.0.keys().chain(there.2.keys()));
    keys.into_iter()
        .filter(|k| differ(here, there, k) && !differ(here, again, k))
        .map(|k| {
            let what = if here.2.contains_key(k) || there.2.contains_key(k) {
                "rows"
            } else {
                "values"
            };
            Finding::new(
                "MG108",
                Severity::Error,
                k.clone(),
                format!("{what} differ {why}"),
            )
        })
        .collect()
}

#[cfg(test)]
mod zone_tests {
    use super::*;

    fn map<V: Clone>(pairs: &[(&str, V)]) -> BTreeMap<String, V> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn values_or_rows_that_differ_by_zone_are_named_and_the_clock_is_not() {
        let digests = map(&[
            ("public.t.at", "a".to_string()),
            ("public.t.made", "m1".to_string()),
        ]);
        let values = map(&[("public.t.at", 2u64), ("public.t.made", 2)]);
        let rows = map(&[("public.t", 2u64)]);
        let here = (&digests, &values, &rows);
        let z = |there: Option<Migrated>, again: Migrated| {
            zone_dependent("UTC", "Pacific/Chatham", here, there, again)
        };
        assert!(z(Some(here), here).is_empty());
        // `at` moved with the zone; `made` (a now() default) moved with the clock, in the second UTC run too.
        let shifted = map(&[
            ("public.t.at", "b".to_string()),
            ("public.t.made", "m2".to_string()),
        ]);
        let later = map(&[
            ("public.t.at", "a".to_string()),
            ("public.t.made", "m3".to_string()),
        ]);
        let found = z(Some((&shifted, &values, &rows)), (&later, &values, &rows));
        assert_eq!(
            found
                .iter()
                .map(|f| (f.rule, f.severity, f.object.as_str()))
                .collect::<Vec<_>>(),
            [("MG108", Severity::Error, "public.t.at")]
        );
        assert!(found[0].message.starts_with(
            "values differ when the migrations run in Pacific/Chatham instead of UTC"
        ));
        let fewer = map(&[("public.t", 1u64)]);
        let found = z(Some((&digests, &values, &fewer)), here);
        assert_eq!(
            found.iter().map(|f| f.object.as_str()).collect::<Vec<_>>(),
            ["public.t"]
        );
        assert_eq!(z(None, here)[0].object, "head migrations");
    }
}
