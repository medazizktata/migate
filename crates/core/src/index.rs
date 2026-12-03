//! Indexes a change drops: whether another index still serves their queries (MG402), and whether the running
//! version's code names one in a query hint, which the engine then refuses (MG403).

use crate::diff::{Change, label};
use crate::schema::{Detail, IndexPart, Object};
use crate::{Finding, Severity};

/// MG402 for an index dropped from a table that stays becomes a warning when no index or key left on the table starts
/// with its key: the running version's queries that used it now read the whole table, and on a large table they pile
/// up until the connections run out (the cause of several public outages).
pub fn uncovered(findings: &mut [Finding], changes: &[Change], after: &[Object]) {
    for c in changes {
        let Change::Dropped(o) = c else { continue };
        let (Detail::Index(gone), Some(table)) = (&o.detail, o.parent.as_deref()) else {
            continue;
        };
        let on_table: Vec<&Object> = after
            .iter()
            .filter(|a| a.namespace == o.namespace && a.parent.as_deref() == Some(table))
            .collect();
        let columns: Vec<&str> = gone
            .parts
            .iter()
            .filter_map(|p| match p {
                IndexPart::Column { name, .. } => Some(name.as_str()),
                IndexPart::Expression { .. } => None,
            })
            .collect();
        // A dropped table or column took the index with it: its own rule says so.
        let kept = |c: &&str| {
            on_table
                .iter()
                .any(|a| matches!(a.detail, Detail::Column(_)) && a.name == *c)
        };
        let in_text = |c: &Change| {
            let Change::Dropped(col) = c else {
                return false;
            };
            let name = col.name.to_ascii_lowercase();
            matches!(col.detail, Detail::Column(_))
                && col.namespace == o.namespace
                && col.parent.as_deref() == Some(table)
                && gone
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        IndexPart::Expression { sql, .. } => Some(sql),
                        IndexPart::Column { .. } => None,
                    })
                    .chain(&gone.predicate)
                    .any(|t| whole_words(&t.to_ascii_lowercase(), &name).next().is_some())
        };
        // The leading key columns the table keeps. When a later one was dropped, the index went with it, and the
        // queries on the kept lead lost it all the same: judge that lead.
        let lead = gone
            .parts
            .iter()
            .take_while(|p| matches!(p, IndexPart::Column { name, .. } if kept(&name.as_str())))
            .count();
        let lost_with_column = !columns.iter().all(kept);
        if on_table.is_empty() || (lost_with_column && lead == 0) || changes.iter().any(in_text) {
            continue;
        }
        let key = |p: &IndexPart| match p {
            IndexPart::Column { name, .. } => (false, name.clone()),
            IndexPart::Expression { sql, .. } => (true, sql.clone()),
        };
        let wanted: Vec<_> = gone
            .parts
            .iter()
            .take(if lost_with_column {
                lead
            } else {
                gone.parts.len()
            })
            .map(key)
            .collect();
        let columns: Vec<&str> = columns.into_iter().take(wanted.len()).collect();
        let plain = columns.len() == wanted.len()
            && gone.predicate.is_none()
            && gone.method.as_deref().is_none_or(|m| m == "btree");
        let by = on_table.iter().find(|a| match &a.detail {
            Detail::Index(i) => {
                i.parts.len() >= wanted.len()
                    && i.parts
                        .iter()
                        .take(wanted.len())
                        .map(key)
                        .eq(wanted.iter().cloned())
                    && (i.predicate.is_none() || i.predicate == gone.predicate)
                    && i.method == gone.method
            }
            Detail::Unique { columns: k, .. } | Detail::PrimaryKey { columns: k } => {
                plain && k.len() >= columns.len() && k[..columns.len()] == columns[..]
            }
            _ => false,
        });
        let object = label(o);
        for f in findings
            .iter_mut()
            .filter(|f| f.rule == "MG402" && f.object == object)
        {
            match by {
                Some(by) => f
                    .message
                    .push_str(&format!("; {} starts with its key", by.name)),
                None => {
                    f.severity = Severity::Warning;
                    f.message.push_str(&format!(
                        ": no index left on {table} starts with its key, so the running version's queries that used \
                         it read the whole table; on a large table they pile up until the connections run out"
                    ));
                }
            }
        }
    }
}

/// An error (MG403) for each index the change drops that the running version's code (`code`: path and text, without
/// the migrations) names in a query hint: SQLite's `INDEXED BY`, MySQL's `FORCE`, `USE` or `IGNORE INDEX`. The engine
/// refuses such a query once the index is gone. A table the change drops has its own error.
pub fn hinted(code: &[(String, String)], changes: &[Change]) -> Vec<Finding> {
    let table_dropped = |o: &Object| {
        changes.iter().any(|c| {
            matches!(c, Change::Dropped(t) if matches!(t.detail, Detail::Table { .. })
                && t.namespace == o.namespace && Some(t.name.as_str()) == o.parent.as_deref())
        })
    };
    let mut out = Vec::new();
    for c in changes {
        let Change::Dropped(o) = c else { continue };
        if !matches!(o.detail, Detail::Index(_)) || table_dropped(o) {
            continue;
        }
        let at: Vec<String> = code
            .iter()
            .flat_map(|(path, text)| {
                hints(text, &o.name)
                    .into_iter()
                    .map(move |l| format!("{path}:{l}"))
            })
            .collect();
        if at.is_empty() {
            continue;
        }
        let more = if at.len() > 3 {
            format!(" and {} more", at.len() - 3)
        } else {
            String::new()
        };
        out.push(Finding::new(
            "MG403",
            Severity::Error,
            label(o),
            format!(
                "index dropped, but the running version's code names it in a query hint ({}{more}): the engine \
                 refuses that query once the index is gone",
                at[..at.len().min(3)].join(", ")
            ),
        ));
    }
    out
}

/// The 1-based lines of `text` where `name` is the index of a query hint.
fn hints(text: &str, name: &str) -> Vec<u32> {
    // ASCII lowering keeps every byte offset.
    let lower = text.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    whole_words(&lower, &name)
        .filter(|at| is_hint(&lower[..*at], word))
        .map(|at| u32::try_from(lower[..at].matches('\n').count() + 1).unwrap_or(u32::MAX))
        .collect()
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// The byte offsets where `name` stands as a whole identifier in `text`.
fn whole_words<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !name.is_empty()
                && !text[..at].chars().next_back().is_some_and(word)
                && !text[at + name.len()..].chars().next().is_some_and(word)
        })
}

/// Whether the text before an index's name (lowercase) ends in a hint naming it.
fn is_hint(before: &str, word: impl Fn(char) -> bool + Copy) -> bool {
    let last = |s: &str, n: usize| -> Vec<String> {
        s.rsplit(|c: char| !word(c))
            .filter(|w| !w.is_empty())
            .take(n)
            .map(String::from)
            .collect()
    };
    let quote = |c: char| c.is_whitespace() || "`\"[".contains(c);
    // SQLite: ... FROM t INDEXED BY name
    if before.trim_end_matches(quote).ends_with("by") && last(before, 2) == ["by", "indexed"] {
        return true;
    }
    // MySQL: FORCE INDEX [FOR JOIN | FOR ORDER BY | FOR GROUP BY] (a, name)
    let Some(open) = before.rfind('(') else {
        return false;
    };
    if !before[open + 1..]
        .chars()
        .all(|c| word(c) || quote(c) || c == ',' || c == ']')
    {
        return false;
    }
    let w = last(&before[..open], 5);
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    let hint = |i: usize| {
        matches!(w.get(i), Some(&("index" | "key")))
            && matches!(w.get(i + 1), Some(&("force" | "use" | "ignore")))
    };
    match w.as_slice() {
        ["join", "for", ..] => hint(2),
        ["by", "order" | "group", "for", ..] => hint(3),
        _ => hint(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::diff;
    use crate::schema::{Column, DataType, Index, Kind, Snapshot, TypeFamily};

    fn object(parent: Option<&str>, name: &str, detail: Detail) -> Object {
        Object {
            namespace: "main".into(),
            parent: parent.map(String::from),
            name: name.into(),
            detail,
        }
    }

    fn column(name: &str) -> Object {
        object(
            Some("t"),
            name,
            Detail::Column(Column {
                ordinal: 0,
                data_type: DataType {
                    raw: "INTEGER".into(),
                    family: TypeFamily::Integer,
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
        )
    }

    fn index(name: &str, cols: &[&str]) -> Object {
        object(
            Some("t"),
            name,
            Detail::Index(Index {
                unique: false,
                parts: cols
                    .iter()
                    .map(|c| IndexPart::Column {
                        name: (*c).into(),
                        descending: false,
                    })
                    .collect(),
                predicate: None,
                method: None,
                nulls_not_distinct: false,
            }),
        )
    }

    fn snap(objects: Vec<Object>) -> Snapshot {
        let kinds = [Kind::Table, Kind::Column, Kind::Index, Kind::PrimaryKey].into();
        Snapshot::new("sqlite", None, kinds, objects).unwrap()
    }

    fn base() -> Vec<Object> {
        vec![
            object(
                None,
                "t",
                Detail::Table {
                    strict: false,
                    without_rowid: false,
                    unlogged: false,
                },
            ),
            column("id"),
            column("a"),
            column("b"),
            object(
                Some("t"),
                "t_pkey",
                Detail::PrimaryKey {
                    columns: vec!["id".into()],
                },
            ),
            index("t_a_idx", &["a"]),
        ]
    }

    fn judged(head: Vec<Object>) -> Vec<(&'static str, Severity, String)> {
        let (b, h) = (snap(base()), snap(head));
        let changes = diff(&b, &h);
        let mut found = crate::diff::classify(&changes);
        uncovered(&mut found, &changes, h.objects());
        found
            .into_iter()
            .map(|f| (f.rule, f.severity, f.message))
            .collect()
    }

    #[test]
    fn an_index_lost_with_a_dropped_column_is_a_warning_when_nothing_serves_its_lead() {
        // t_a_b_idx (a, b) goes with column b; queries on a lose their index unless another starts with a.
        let start: Vec<Object> = base()
            .into_iter()
            .filter(|o| o.name != "t_a_idx")
            .chain([index("t_a_b_idx", &["a", "b"])])
            .collect();
        let found = |extra: Vec<Object>| {
            let head: Vec<Object> = start
                .iter()
                .filter(|o| o.name != "b" && o.name != "t_a_b_idx")
                .cloned()
                .chain(extra)
                .collect();
            let (b, h) = (snap(start.clone()), snap(head));
            let changes = diff(&b, &h);
            let mut found = crate::diff::classify(&changes);
            uncovered(&mut found, &changes, h.objects());
            found
                .into_iter()
                .filter(|f| f.rule == "MG402")
                .map(|f| (f.severity, f.message))
                .collect::<Vec<_>>()
        };
        let lost = found(vec![]);
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].0, Severity::Warning, "{}", lost[0].1);
        assert!(lost[0].1.contains("read the whole table"), "{}", lost[0].1);
        // Another index starting with a still serves them: a note.
        let served = found(vec![index("t_a_idx", &["a"])]);
        assert_eq!(served[0].0, Severity::Note, "{}", served[0].1);
    }

    #[test]
    fn a_dropped_index_nothing_else_serves_is_a_warning() {
        let without = |extra: Vec<Object>| {
            let mut o: Vec<Object> = base().into_iter().filter(|o| o.name != "t_a_idx").collect();
            o.extend(extra);
            o
        };
        let found = judged(without(vec![]));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].1), ("MG402", Severity::Warning));
        assert!(
            found[0].2.contains("read the whole table"),
            "{}",
            found[0].2
        );
        // An index left whose key starts with the dropped one's serves its queries: a note.
        let found = judged(without(vec![index("t_a_b_idx", &["a", "b"])]));
        assert_eq!(
            found.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
            [("MG402", Severity::Note)]
        );
        assert!(
            found[0].2.ends_with("t_a_b_idx starts with its key"),
            "{}",
            found[0].2
        );
        // One on another column, or on the same columns in another order, does not.
        for other in [index("t_b_idx", &["b"]), index("t_b_a_idx", &["b", "a"])] {
            let found = judged(without(vec![other]));
            assert!(
                found
                    .iter()
                    .any(|f| f.0 == "MG402" && f.1 == Severity::Warning),
                "{found:?}"
            );
        }
        // Its column dropped too: the column's own rule speaks, the index stays a note.
        let found = judged(
            without(vec![])
                .into_iter()
                .filter(|o| o.name != "a")
                .collect(),
        );
        assert!(
            found
                .iter()
                .any(|f| f.0 == "MG402" && f.1 == Severity::Note),
            "{found:?}"
        );
    }

    #[test]
    fn an_index_whose_expression_or_predicate_used_a_dropped_column_stays_a_note() {
        let with = |idx: &str, part: IndexPart, predicate: Option<&str>| {
            let mut i = index(idx, &[]);
            if let Detail::Index(x) = &mut i.detail {
                x.parts = vec![part];
                x.predicate = predicate.map(String::from);
            }
            i
        };
        let expr = |sql: &str| IndexPart::Expression {
            sql: sql.into(),
            descending: false,
        };
        let col = |name: &str| IndexPart::Column {
            name: name.into(),
            descending: false,
        };
        let cases = [
            (
                with("t_lower_a", expr("lower((A)::text)"), None),
                Severity::Note,
            ),
            (
                with("t_b_where_a", col("b"), Some("(a > 0)")),
                Severity::Note,
            ),
            (
                with("t_lower_ab", expr("lower(ab)"), None),
                Severity::Warning,
            ),
        ];
        for (idx, want) in cases {
            let mut before = base();
            before.push(idx.clone());
            let b = snap(before);
            let h = snap(
                base()
                    .into_iter()
                    .filter(|o| o.name != "a" && o.name != "t_a_idx")
                    .collect(),
            );
            let changes = diff(&b, &h);
            let mut found = crate::diff::classify(&changes);
            uncovered(&mut found, &changes, h.objects());
            let got: Vec<_> = found
                .iter()
                .filter(|f| f.rule == "MG402" && f.object.ends_with(&idx.name))
                .map(|f| f.severity)
                .collect();
            assert_eq!(got, [want], "{}: {found:?}", idx.name);
        }
    }

    #[test]
    fn an_index_named_in_a_query_hint_is_found_and_nothing_else() {
        for text in [
            "db.prepare('SELECT * FROM users INDEXED BY users_country WHERE country = ?')",
            "SELECT * FROM users\n  indexed by \"users_country\"\n WHERE country = ?",
            "SELECT * FROM users FORCE INDEX (users_country) WHERE country = 'TN'",
            "SELECT * FROM users USE INDEX FOR ORDER BY (`id_idx`, `users_country`) ORDER BY id",
            "SELECT * FROM users IGNORE KEY FOR JOIN (users_country)",
        ] {
            assert_eq!(hints(text, "users_country").len(), 1, "{text}");
        }
        for text in [
            "CREATE INDEX users_country ON users(country)",
            "SELECT * FROM users INDEXED BY users_country_city",
            "SELECT * FROM users NOT INDEXED -- users_country was dropped",
            "-- see users_country (dropped later)",
            "SELECT * FROM users FORCE INDEX (users_city) WHERE country = (users_country)",
            "SELECT * FROM users WHERE f(users_country)",
        ] {
            assert!(hints(text, "users_country").is_empty(), "{text}");
        }
        assert_eq!(
            hints("a\nb\nSELECT 1 FROM t INDEXED BY i", "i"),
            [3],
            "the line of the hint"
        );
    }

    #[test]
    fn a_hinted_index_the_change_drops_is_an_error() {
        let head: Vec<Object> = base().into_iter().filter(|o| o.name != "t_a_idx").collect();
        let (b, h) = (snap(base()), snap(head));
        let changes = diff(&b, &h);
        let code = |text: &str| vec![("src/q.ts".to_string(), text.to_string())];
        let found = hinted(&code("x\nSELECT * FROM t INDEXED BY t_a_idx"), &changes);
        assert_eq!(
            found
                .iter()
                .map(|f| (f.rule, f.severity, f.object.as_str()))
                .collect::<Vec<_>>(),
            [("MG403", Severity::Error, "main.t.t_a_idx")]
        );
        assert!(
            found[0].message.contains("src/q.ts:2"),
            "{}",
            found[0].message
        );
        assert!(hinted(&code("SELECT * FROM t WHERE a = 1"), &changes).is_empty());
        // The table dropped with it: MG101 already says so.
        let empty = snap(vec![]);
        let gone = diff(&b, &empty);
        assert!(hinted(&code("SELECT * FROM t INDEXED BY t_a_idx"), &gone).is_empty());
    }
}
