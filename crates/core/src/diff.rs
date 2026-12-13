//! The schema diff and the breaking-change classifier (`docs/research/architecture.md` §6).
//!
//! [`diff`] compares two snapshots object by object; [`classify`] turns the changes into findings under the MG1xx-MG6xx
//! rules. Both are pure. What a schema diff cannot see is left to the rules that can: a rename shows as a drop plus an
//! add until an explicit marker says otherwise (MG102, MG202), and table rebuilds, index build options, data changes and
//! production's rows need statements, a seed or production itself.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::rules::rule;
use crate::schema::{Column, DataType, Detail, ForeignKey, Kind, Object, Snapshot, TypeFamily};
use crate::{Finding, Severity};

/// Every rule [`classify`] can emit.
pub const EMITTED: [&str; 27] = [
    "MG101", "MG215", "MG217", "MG201", "MG203", "MG204", "MG205", "MG206", "MG207", "MG208",
    "MG209", "MG210", "MG301", "MG302", "MG303", "MG304", "MG305", "MG402", "MG501", "MG502",
    "MG503", "MG504", "MG505", "MG601", "MG603", "MG219", "MG605",
];

/// One object that differs between the base and head snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
    Added(&'a Object),
    Dropped(&'a Object),
    Changed { base: &'a Object, head: &'a Object },
}

/// Every object added, dropped or changed from `base` to `head`, in key order.
///
/// A kind either reader cannot see is skipped: an object missing because the reader is blind to it is not a drop.
pub fn diff<'a>(base: &'a Snapshot, head: &'a Snapshot) -> Vec<Change<'a>> {
    let seen = |o: &&Object| base.sees(o.kind()) && head.sees(o.kind());
    let mut b = base.objects().iter().filter(seen).peekable();
    let mut h = head.objects().iter().filter(seen).peekable();
    let mut out = Vec::new();
    loop {
        match (b.peek(), h.peek()) {
            (None, None) => return out,
            (Some(x), None) => {
                out.push(Change::Dropped(x));
                b.next();
            }
            (None, Some(y)) => {
                out.push(Change::Added(y));
                h.next();
            }
            (Some(x), Some(y)) => match x.key().cmp(&y.key()) {
                Ordering::Less => {
                    out.push(Change::Dropped(x));
                    b.next();
                }
                Ordering::Greater => {
                    out.push(Change::Added(y));
                    h.next();
                }
                Ordering::Equal => {
                    if x != y {
                        out.push(Change::Changed { base: x, head: y });
                    }
                    b.next();
                    h.next();
                }
            },
        }
    }
}

/// The findings for a list of changes. Objects inside a table that was itself added or dropped are not reported again:
/// a new table has no running code to break, and a dropped one is already an error.
pub fn classify(changes: &[Change]) -> Vec<Finding> {
    classify_with(changes, &BTreeSet::new())
}

/// [`classify`], knowing which columns (`namespace.table.column`) hold values after the migration: a new column the
/// migration backfilled is not empty, so a constraint on it can fail on production rows.
pub fn classify_with(changes: &[Change], filled: &BTreeSet<String>) -> Vec<Finding> {
    let whole: BTreeSet<(&str, &str)> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Added(o) | Change::Dropped(o) if o.kind() == Kind::Table => {
                Some((o.namespace.as_str(), o.name.as_str()))
            }
            _ => None,
        })
        .collect();
    // Columns this change adds that start empty (no default, not generated, not identity): every existing row holds
    // NULL there and no old code writes them, so a reference on them alone, or a UNIQUE on any of them, cannot fail or
    // break anything.
    let empty_new: BTreeSet<(&str, &str, &str)> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Added(o) => match (&o.detail, &o.parent) {
                (Detail::Column(col), Some(table))
                    if col.default.is_none()
                        && col.generated.is_none()
                        && !col.identity
                        && !filled.contains(&format!("{}.{table}.{}", o.namespace, o.name)) =>
                {
                    Some((o.namespace.as_str(), table.as_str(), o.name.as_str()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    // A column dropped and one added at the same position with the same definition, in one table: perhaps a rename.
    // Both findings stand (a rename breaks the running app as surely as a drop); this only names the pairing, which
    // a schema diff cannot prove (MG202 would need an explicit marker).
    let renames: Vec<(&Object, &Object)> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Dropped(d) => Some(*d),
            _ => None,
        })
        .filter_map(|d| {
            let Detail::Column(was) = &d.detail else {
                return None;
            };
            changes.iter().find_map(|c| match c {
                Change::Added(a)
                    if a.namespace == d.namespace
                        && a.parent == d.parent
                        && matches!(&a.detail, Detail::Column(now) if now == was) =>
                {
                    Some((d, *a))
                }
                _ => None,
            })
        })
        .collect();
    let mut out = Vec::new();
    for change in changes {
        let o = match change {
            Change::Added(o) | Change::Dropped(o) => o,
            Change::Changed { head, .. } => head,
        };
        if o.parent
            .as_deref()
            .is_some_and(|p| whole.contains(&(o.namespace.as_str(), p)))
        {
            continue;
        }
        let start = out.len();
        let mut emit = |id: &'static str, message: String| out.push(finding(id, o, message));
        match change {
            Change::Added(o) => added(o, &mut emit),
            Change::Dropped(o) => dropped(o, &mut emit),
            Change::Changed { base, head } => changed(base, head, &mut emit),
        }
        let hint = match change {
            Change::Dropped(o) => renames.iter().find(|(d, _)| std::ptr::eq(*d, *o)).map(
                |(_, a)| {
                    format!(
                        "; or renamed to {}: the running app still uses the old name either way",
                        a.name
                    )
                },
            ),
            Change::Added(o) => renames
                .iter()
                .find(|(_, a)| std::ptr::eq(*a, *o))
                .map(|(d, _)| format!("; or the renamed {}", d.name)),
            Change::Changed { .. } => None,
        };
        if let Some(hint) = hint {
            for f in &mut out[start..] {
                f.message.push_str(&hint);
            }
        }
        // A type that holds another kind of value (a number now text): the running app's typed reads and writes may
        // break, whatever the database converts.
        if let Change::Changed { base, head } = change
            && let (Detail::Column(a), Detail::Column(b)) = (&base.detail, &head.detail)
            && kind_of(a.data_type.family) != kind_of(b.data_type.family)
        {
            for f in out[start..]
                .iter_mut()
                .filter(|f| f.rule == "MG206" && f.message.starts_with("type changed"))
            {
                f.severity = Severity::Error;
                f.message.push_str(
                    ": another kind of value, so the running app's typed reads and writes may break",
                );
            }
        }
        // A first default on a nullable column: the running app's inserts that leave it out store a value where they
        // stored NULL. Nothing it sends is refused, so it asks for a look rather than failing the check.
        if let Change::Changed { base, head } = change
            && let (Detail::Column(a), Detail::Column(b)) = (&base.detail, &head.detail)
            && a.nullable
            && a.default.is_none()
            && b.default.is_some()
        {
            for f in out[start..].iter_mut().filter(|f| f.rule == "MG209") {
                f.severity = Severity::Warning;
            }
        }
        if let (Change::Added(o), Some(table)) = (change, o.parent.as_deref())
            && constrained_columns(o).is_some_and(|(cols, one_enough)| {
                let empty =
                    |c: &String| empty_new.contains(&(o.namespace.as_str(), table, c.as_str()));
                !cols.is_empty()
                    && if one_enough {
                        cols.iter().any(empty)
                    } else {
                        cols.iter().all(empty)
                    }
            })
        {
            for f in &mut out[start..] {
                f.severity = Severity::Note;
                f.message
                    .push_str(" on a column this change adds, empty in every existing row");
            }
        }
        if let Change::Dropped(o) = change
            && let Some(now) = view_shim(o, changes)
        {
            for f in &mut out[start..] {
                f.severity = Severity::Note;
                f.message.push_str(&format!(
                    "; renamed to {}, and a view under the old name selects all its columns unchanged, which the \
                     running app reads and writes through",
                    now.name
                ));
            }
        }
        if let Change::Added(o) = change
            && let Some(was) = enforced_before(o, changes)
        {
            for f in &mut out[start..] {
                f.severity = Severity::Note;
                f.message.push_str(&format!(
                    "; {} enforced it before, so existing rows and the running app already obey it",
                    was.name
                ));
            }
        }
        if let Change::Dropped(o) = change
            && let Some(by) = compatible_replacement(o, changes)
        {
            for f in &mut out[start..] {
                f.severity = Severity::Note;
                f.message.push_str(&format!(
                    "; replaced by {}({}): every old argument kept in place, the new ones defaulted, the same result \
                     type, so the running app's calls still resolve",
                    by.name.split('(').next().unwrap_or(&by.name),
                    signature(by)
                ));
            }
        }
        if let Change::Dropped(o) = change
            && let Detail::ForeignKey(fk) = &o.detail
            && !fk.columns.iter().any(|c| column_dropped(o, c, changes))
            && !changes.iter().any(|c| {
                matches!(c, Change::Added(a) if a.namespace == o.namespace && a.parent == o.parent
                    && a.detail == o.detail)
            })
        {
            for f in &mut out[start..] {
                f.severity = Severity::Warning;
                f.message.push_str(
                    ": the running app may rely on it to refuse a row whose reference is missing, or to delete or \
                     update rows along with the one they reference",
                );
            }
        }
        if let Change::Dropped(o) = change
            && let Detail::PrimaryKey { columns } | Detail::Unique { columns, .. } = &o.detail
            && !columns.iter().any(|c| column_dropped(o, c, changes))
            && !changes.iter().any(|c| {
                matches!(c, Change::Added(a) if a.namespace == o.namespace && a.parent == o.parent
                    && a.detail == o.detail)
            })
        {
            for f in &mut out[start..] {
                f.severity = Severity::Warning;
                f.message.push_str(
                    ": the running app may rely on it: an upsert on these columns (ON CONFLICT) fails without it, \
                     and duplicates can now be written",
                );
            }
        }
        if let Change::Dropped(o) = change
            && let Some(column) = now_identity(o, changes)
        {
            for f in &mut out[start..] {
                f.severity = Severity::Warning;
                f.message.push_str(&format!(
                    "; it belonged to {}.{}, now an identity column, so the running app's inserts no longer need it; \
                     code that names it (nextval, setval, an ORM resetting the key's sequence) breaks unless the \
                     identity's own sequence took the same name",
                    column.parent.as_deref().unwrap_or_default(),
                    column.name
                ));
            }
        }
    }
    out
}

/// Whether the change drops `column` of the table `on` (a constraint or index) belongs to.
fn column_dropped(on: &Object, column: &str, changes: &[Change]) -> bool {
    changes.iter().any(|c| {
        matches!(c, Change::Dropped(d) if d.kind() == Kind::Column && d.namespace == on.namespace
            && d.parent == on.parent && d.name == column)
    })
}

/// PostgreSQL's `json` has no equality operator, so a query comparing whole rows of a table (`SELECT DISTINCT *`,
/// `UNION`, `GROUP BY` on the row) fails once the table has a json column. Replaces the note (MG210) a json column added
/// to an existing table gets with a warning (MG220); for PostgreSQL only, where the type means that.
pub fn json_columns(findings: &mut [Finding], changes: &[Change]) {
    for c in changes {
        let Change::Added(o) = c else { continue };
        let Detail::Column(col) = &o.detail else {
            continue;
        };
        if !matches!(col.data_type.raw.as_str(), "json" | "json[]") {
            continue;
        }
        let object = label(o);
        for f in findings
            .iter_mut()
            .filter(|f| f.rule == "MG210" && f.object == object)
        {
            f.rule = "MG220";
            f.severity = Severity::Warning;
            f.message = format!(
                "{} column added: json has no equality operator, so the running app's queries comparing whole rows \
                 of the table (SELECT DISTINCT *, UNION, GROUP BY the row) fail; jsonb has one",
                col.data_type.raw
            );
        }
    }
}

/// A foreign key that changed only in what deleting the row it references does. Every row the running app writes still
/// passes, so the error [`classify`] gives any changed key becomes a warning, unless the new action can refuse a delete
/// the old one let through. `after` is every object of the head schema.
pub fn delete_actions(findings: &mut [Finding], changes: &[Change], after: &[Object]) {
    for c in changes {
        let Change::Changed { base, head } = c else {
            continue;
        };
        let (Detail::ForeignKey(was), Detail::ForeignKey(now)) = (&base.detail, &head.detail)
        else {
            continue;
        };
        let only_the_action = ForeignKey {
            on_delete: now.on_delete.clone(),
            ..was.clone()
        };
        if *now != only_the_action {
            continue;
        }
        // It refused to delete a referenced row. One deferred to commit does not count: the app may delete the rows
        // that reference it later in the same transaction.
        let refused =
            was.on_delete == "RESTRICT" || (was.on_delete == "NO ACTION" && !was.deferrable);
        let table = head.parent.as_deref().unwrap_or_default();
        // Whether no delete is newly refused, and the object that could refuse it.
        let (safe, by) = match now.on_delete.as_str() {
            "NO ACTION" => (was.on_delete == "RESTRICT", None),
            "CASCADE" | "SET NULL" | "SET DEFAULT" if refused => (true, None),
            "CASCADE" => {
                let by = refuses_delete(&head.namespace, table, after, &mut BTreeSet::new());
                (by.is_none(), by)
            }
            "SET NULL" => {
                let by = refuses_null(head, now, after);
                (by.is_none(), by)
            }
            _ => (false, None),
        };
        let parent = format!("{}.{}", now.ref_namespace, now.ref_table);
        let effect = match now.on_delete.as_str() {
            _ if !safe => format!(
                "a delete the running app makes on {parent} can now be refused{}, where the old action let it through",
                by.map(|by| format!(" by {by}")).unwrap_or_default()
            ),
            "NO ACTION" => format!(
                "deleting a row of {parent} that rows here reference is still refused, at the end of the statement"
            ),
            "CASCADE" => format!(
                "when the running app deletes a row of {parent}, the rows here that reference it are now deleted with it"
            ),
            _ => format!(
                "when the running app deletes a row of {parent}, the rows here that reference it now lose the \
                 reference ({})",
                now.on_delete
            ),
        };
        let object = label(head);
        for f in findings
            .iter_mut()
            .filter(|f| f.rule == "MG303" && f.object == object)
        {
            if safe {
                f.severity = Severity::Warning;
            }
            f.message = format!(
                "ON DELETE changed from {} to {}: {effect}",
                was.on_delete, now.on_delete
            );
        }
    }
}

fn belongs_to(o: &Object, namespace: &str, table: &str) -> bool {
    o.namespace.eq_ignore_ascii_case(namespace)
        && o.parent
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(table))
}

fn fires_on(o: &Object, event: &str) -> bool {
    matches!(&o.detail, Detail::Trigger { events, .. }
        if events.iter().any(|e| e.to_ascii_uppercase().starts_with(event)))
}

/// What in the schema can refuse a cascading delete of `table`'s rows: a trigger that fires on it, or a key that
/// references the table and does not let its own rows go, or lose their reference, in turn.
fn refuses_delete(
    namespace: &str,
    table: &str,
    after: &[Object],
    seen: &mut BTreeSet<(String, String)>,
) -> Option<String> {
    if !seen.insert((namespace.to_ascii_lowercase(), table.to_ascii_lowercase())) {
        return None;
    }
    after.iter().find_map(|o| match &o.detail {
        Detail::Trigger { .. } if belongs_to(o, namespace, table) && fires_on(o, "DELETE") => {
            Some(label(o))
        }
        // shortcut: a row the same delete also reaches through another CASCADE does not refuse it, but whether it
        // does depends on the rows; count it once a real schema needs it.
        Detail::ForeignKey(fk)
            if fk.ref_namespace.eq_ignore_ascii_case(namespace)
                && fk.ref_table.eq_ignore_ascii_case(table) =>
        {
            match fk.on_delete.as_str() {
                "CASCADE" => refuses_delete(
                    &o.namespace,
                    o.parent.as_deref().unwrap_or_default(),
                    after,
                    seen,
                ),
                "SET NULL" => refuses_null(o, fk, after),
                _ => Some(label(o)),
            }
        }
        _ => None,
    })
}

/// What in the schema can refuse NULL in the columns of the key `o`: one that is not nullable, a CHECK that reads one,
/// a `NULLS NOT DISTINCT` key on the table, or a trigger that fires on its updates.
fn refuses_null(o: &Object, fk: &ForeignKey, after: &[Object]) -> Option<String> {
    let table = o.parent.as_deref().unwrap_or_default();
    let here = || after.iter().filter(|x| belongs_to(x, &o.namespace, table));
    let nullable = |c: &String| {
        here().any(|x| {
            x.name.eq_ignore_ascii_case(c)
                && matches!(&x.detail, Detail::Column(col) if col.nullable)
        })
    };
    if let Some(c) = fk.columns.iter().find(|c| !nullable(c)) {
        return Some(format!("{}.{table}.{c}", o.namespace));
    }
    here()
        .find(|x| match &x.detail {
            Detail::Check { expression, .. } => {
                let text = expression.to_ascii_lowercase();
                fk.columns
                    .iter()
                    .any(|c| text.contains(&c.to_ascii_lowercase()))
            }
            Detail::Unique {
                nulls_not_distinct, ..
            } => *nulls_not_distinct,
            Detail::Index(i) => i.nulls_not_distinct,
            Detail::Trigger { .. } => fires_on(x, "UPDATE"),
            _ => false,
        })
        .map(label)
}

/// The column that owned `dropped`, a sequence, when the same change makes that column an identity: a serial column
/// turned into an identity drops its sequence, and the identity's own one takes over the defaults.
fn now_identity<'a>(dropped: &Object, changes: &[Change<'a>]) -> Option<&'a Object> {
    let Detail::Sequence {
        owned_by: Some(owner),
        ..
    } = &dropped.detail
    else {
        return None;
    };
    let (table, column) = owner.split_once('.')?;
    changes.iter().find_map(|c| match c {
        Change::Changed { head, .. }
            if head.namespace == dropped.namespace
                && head.parent.as_deref() == Some(table)
                && head.name == column
                && matches!(&head.detail, Detail::Column(c) if c.identity) =>
        {
            Some(*head)
        }
        _ => None,
    })
}

/// The table `dropped` was renamed to, when a view under its old name stands in for it: the same change adds a table
/// with exactly its columns and a view, named as it was, whose definition (as PostgreSQL renders it) is a bare
/// `SELECT` of those columns in order from that table. PostgreSQL inserts, updates and deletes through such a view;
/// SQLite keeps the view's `CREATE VIEW` text and cannot write through one, so it never matches. Whether the rows came
/// along is the sandbox's to count (MG105).
fn view_shim<'a>(dropped: &Object, changes: &[Change<'a>]) -> Option<&'a Object> {
    if !matches!(dropped.detail, Detail::Table { .. }) {
        return None;
    }
    let columns = |of: &str, dropped_side: bool| {
        let mut cols: Vec<(&str, &Column)> = changes
            .iter()
            .filter_map(|c| match c {
                Change::Dropped(o) if dropped_side => Some(*o),
                Change::Added(o) if !dropped_side => Some(*o),
                _ => None,
            })
            .filter_map(|o| match &o.detail {
                Detail::Column(col)
                    if o.namespace == dropped.namespace && o.parent.as_deref() == Some(of) =>
                {
                    Some((o.name.as_str(), col))
                }
                _ => None,
            })
            .collect();
        cols.sort_by_key(|(_, col)| col.ordinal);
        cols
    };
    let old = columns(&dropped.name, true);
    let (namespace, table, selected) = changes.iter().find_map(|c| match c {
        Change::Added(v) if v.namespace == dropped.namespace && v.name == dropped.name => {
            match &v.detail {
                Detail::View {
                    definition,
                    materialized: false,
                } => bare_select(definition),
                _ => None,
            }
        }
        _ => None,
    })?;
    if namespace.is_some_and(|n| n != dropped.namespace)
        || old.is_empty()
        || columns(&table, false) != old
        || selected != old.iter().map(|(n, _)| n.to_string()).collect::<Vec<_>>()
    {
        return None;
    }
    changes.iter().find_map(|c| match c {
        Change::Added(t)
            if t.namespace == dropped.namespace
                && t.name == table
                && matches!(t.detail, Detail::Table { .. }) =>
        {
            Some(*t)
        }
        _ => None,
    })
}

/// `SELECT a, b FROM [ns.]t` as PostgreSQL renders a view (15 writes `t.a`, 19 `a`): the namespace if named, the
/// table, the column names. `None` for anything more (an alias, an expression, a `WHERE`, a join).
fn bare_select(definition: &str) -> Option<(Option<String>, String, Vec<String>)> {
    // Anything but a plain name (an alias, a cast, a WHERE) is left as text, which no column or table name equals.
    fn ident(s: &str) -> String {
        match s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            Some(inner) => inner.replace("\"\"", "\""),
            None => s.to_string(),
        }
    }
    let text = definition.split_whitespace().collect::<Vec<_>>().join(" ");
    let (list, from) = text
        .trim_end_matches(';')
        .strip_prefix("SELECT ")?
        .rsplit_once(" FROM ")?;
    let (namespace, table) = match from.split_once('.') {
        Some((n, t)) => (Some(ident(n)), t),
        None => (None, from),
    };
    let names = list
        .split(", ")
        .map(|item| ident(item.strip_prefix(&format!("{table}.")).unwrap_or(item)))
        .collect();
    Some((namespace, ident(table), names))
}

/// A unique key or index the same change dropped from the same table that made `added`'s columns unique already: one
/// on some of them whose `WHERE`, if any, `added`'s own `WHERE` repeats (every row `added` checks, it checked).
/// ADD CONSTRAINT ... UNIQUE USING INDEX shows up as exactly this pair.
fn enforced_before<'a>(added: &Object, changes: &[Change<'a>]) -> Option<&'a Object> {
    if !matches!(added.detail, Detail::Unique { .. } | Detail::Index(_)) {
        return None;
    }
    let (cols, _) = constrained_columns(added)?;
    changes.iter().find_map(|c| match c {
        Change::Dropped(d)
            if d.namespace == added.namespace
                && d.parent == added.parent
                && !matches!(&d.detail, Detail::ForeignKey(_))
                && narrower(where_of(added), where_of(d))
                && constrained_columns(d).is_some_and(|(was, _)| {
                    !was.is_empty() && was.iter().all(|c| cols.contains(c))
                }) =>
        {
            Some(*d)
        }
        _ => None,
    })
}

fn where_of(o: &Object) -> Option<&str> {
    match &o.detail {
        Detail::Index(i) => i.predicate.as_deref(),
        _ => None,
    }
}

/// Whether a `WHERE` (`None`: every row) admits only rows `was` admits: each of `was`'s top-level `AND` terms is one
/// of its own. shortcut: terms compare as text, so `a > 1` does not imply `a > 0`; reason about them if seen.
fn narrower(now: Option<&str>, was: Option<&str>) -> bool {
    fn terms(p: &str) -> Vec<String> {
        let mut p = p.trim();
        // Outer parentheses that wrap the whole predicate.
        while p.starts_with('(') && p.ends_with(')') && {
            let mut depth = 0i32;
            p[..p.len() - 1].char_indices().all(|(i, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                i == 0 || depth > 0
            })
        } {
            p = p[1..p.len() - 1].trim();
        }
        let lower = p.to_ascii_lowercase();
        let (mut depth, mut start, mut out) = (0i32, 0usize, Vec::new());
        for (i, c) in lower.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ if depth == 0 && lower[i..].starts_with(" and ") => {
                    out.extend(terms(&p[start..i]));
                    start = i + 5;
                }
                _ => {}
            }
        }
        if out.is_empty() {
            return vec![p.split_whitespace().collect::<Vec<_>>().join(" ")];
        }
        out.extend(terms(&p[start..]));
        out
    }
    match (now, was) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(now), Some(was)) => {
            let now = terms(now);
            terms(was).iter().all(|t| now.contains(t))
        }
    }
}

/// A routine added in the same change that the old version's calls to `dropped` still reach: the same name and
/// namespace, the old arguments first and unchanged (mode, name, type, default), every new one with a default, and the
/// same result type. What the result holds is not compared: a `jsonb` that changes shape still returns `jsonb`.
fn compatible_replacement<'a>(dropped: &Object, changes: &[Change<'a>]) -> Option<&'a Object> {
    let Detail::Routine {
        signature: old,
        returns: was,
        ..
    } = &dropped.detail
    else {
        return None;
    };
    let base = |o: &Object| o.name.split('(').next().unwrap_or(&o.name).to_string();
    if was.is_empty() && old.is_empty() {
        return None;
    }
    let old_args = arguments(old);
    changes.iter().find_map(|c| match c {
        Change::Added(a)
            if a.namespace == dropped.namespace
                && base(a) == base(dropped)
                && matches!(&a.detail, Detail::Routine { returns, .. } if returns == was) =>
        {
            let new_args = arguments(signature(a));
            (new_args.len() >= old_args.len()
                && new_args[..old_args.len()] == old_args[..]
                && new_args[old_args.len()..]
                    .iter()
                    .all(|x| x.contains(" DEFAULT ")))
            .then_some(*a)
        }
        _ => None,
    })
}

fn signature(o: &Object) -> &str {
    match &o.detail {
        Detail::Routine { signature, .. } => signature,
        _ => "",
    }
}

/// A routine's arguments, split at top-level commas (`numeric(10,2)` stays whole).
fn arguments(signature: &str) -> Vec<String> {
    let (mut out, mut depth, mut current) = (Vec::new(), 0usize, String::new());
    for ch in signature.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(current.trim().to_string());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// The plain columns a foreign key, UNIQUE or unique index constrains, and whether one NULL column among them is
/// enough to keep a row clear of it: a NULL never collides in a UNIQUE, and a foreign key skips a key with a NULL in it,
/// except `MATCH FULL`, which rejects a partly NULL key. `None` for anything else (a primary key forces NOT NULL, which existing rows fail; an expression or CHECK
/// reads columns we cannot list; with `NULLS NOT DISTINCT` two NULLs collide).
fn constrained_columns(o: &Object) -> Option<(Vec<String>, bool)> {
    match &o.detail {
        Detail::ForeignKey(fk) => Some((fk.columns.clone(), !fk.match_full)),
        Detail::Unique {
            columns,
            nulls_not_distinct: false,
        } => Some((columns.clone(), true)),
        Detail::Index(i) if i.unique && !i.nulls_not_distinct => i
            .parts
            .iter()
            .map(|p| match p {
                crate::schema::IndexPart::Column { name, .. } => Some(name.clone()),
                crate::schema::IndexPart::Expression { .. } => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(|cols| (cols, true)),
        _ => None,
    }
}

/// Rules that break the running app only on rows the head version writes (a NULL, an enum value it never met), so a
/// warning rather than the error their `B` axis gives.
const ON_NEW_ROWS: [&str; 2] = ["MG219", "MG605"];

fn finding(id: &'static str, o: &Object, message: String) -> Finding {
    let severity = if ON_NEW_ROWS.contains(&id) {
        Severity::Warning
    } else {
        rule(id).map_or(Severity::Error, |r| r.severity())
    };
    Finding::new(id, severity, label(o), message)
}

/// `namespace.table.column`, `namespace.table` and so on.
pub(crate) fn label(o: &Object) -> String {
    match &o.parent {
        Some(p) => format!("{}.{p}.{}", o.namespace, o.name),
        None => format!("{}.{}", o.namespace, o.name),
    }
}

fn added(o: &Object, emit: &mut impl FnMut(&'static str, String)) {
    match &o.detail {
        Detail::Column(c) if c.generated.is_some() || c.identity => {
            emit("MG208", "generated or identity column added".into());
        }
        Detail::Column(c) if !c.nullable && c.default.is_none() => {
            emit(
                "MG203",
                format!(
                    "NOT NULL column added without a default ({})",
                    c.data_type.raw
                ),
            );
        }
        Detail::Column(_) => emit("MG210", "column added".into()),
        Detail::PrimaryKey { columns } => emit(
            "MG305",
            format!("primary key added on ({})", columns.join(", ")),
        ),
        Detail::Unique { columns, .. } => {
            emit("MG302", format!("UNIQUE added on ({})", columns.join(", ")))
        }
        Detail::Index(i) if i.unique => emit("MG302", "unique index added".into()),
        Detail::Check { expression, .. } => emit("MG301", format!("CHECK ({expression}) added")),
        Detail::ForeignKey(fk) => emit(
            "MG303",
            format!(
                "foreign key ({}) -> {}.{} added",
                fk.columns.join(", "),
                fk.ref_namespace,
                fk.ref_table
            ),
        ),
        Detail::Trigger { timing, events, .. } => {
            emit(
                "MG503",
                format!("{timing} {} trigger added", events.join("/")),
            );
        }
        // shortcut: an index built without the online option (MG401) needs the migration's statements, not the result.
        _ => {}
    }
}

fn dropped(o: &Object, emit: &mut impl FnMut(&'static str, String)) {
    let id = match &o.detail {
        Detail::Table { .. } => "MG101",
        Detail::Column(_) => "MG201",
        Detail::PrimaryKey { .. }
        | Detail::Unique { .. }
        | Detail::Check { .. }
        | Detail::ForeignKey(_) => "MG304",
        Detail::Index(_) => "MG402",
        Detail::View { .. } => "MG501",
        Detail::Trigger { .. } => "MG504",
        Detail::Routine { .. } => "MG505",
        Detail::Enum { .. } => "MG601",
        Detail::Sequence { .. } => "MG603",
        Detail::Namespace {} => return, // its contents are reported one by one
    };
    emit(id, format!("{} dropped", noun(o.kind())));
}

fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::Namespace => "namespace",
        Kind::Table => "table",
        Kind::Column => "column",
        Kind::PrimaryKey => "primary key",
        Kind::Unique => "UNIQUE constraint",
        Kind::Check => "CHECK constraint",
        Kind::ForeignKey => "foreign key",
        Kind::Index => "index",
        Kind::View => "view",
        Kind::Trigger => "trigger",
        Kind::Routine => "routine",
        Kind::Enum => "enum",
        Kind::Sequence => "sequence",
    }
}

fn changed(base: &Object, head: &Object, emit: &mut impl FnMut(&'static str, String)) {
    match (&base.detail, &head.detail) {
        (Detail::Column(a), Detail::Column(b)) => {
            if a.nullable && !b.nullable {
                emit("MG204", "column became NOT NULL".into());
            }
            if !a.nullable && b.nullable {
                emit(
                    "MG219",
                    "column no longer NOT NULL: rows the head version writes with NULL here reach the running app, \
                     which never met one"
                        .into(),
                );
            }
            let (ta, tb) = (&a.data_type, &b.data_type);
            if narrows(ta, tb) {
                emit(
                    "MG205",
                    format!("type narrowed from {} to {}", ta.raw, tb.raw),
                );
            } else if !same_type(ta, tb) {
                emit(
                    "MG206",
                    format!("type changed from {} to {}", ta.raw, tb.raw),
                );
            }
            // A type with no collation (an int) gaining or losing one is part of the type change just reported.
            let came_with_type = !same_type(ta, tb) && (a.collation.is_none() || b.collation.is_none());
            if a.collation != b.collation && !came_with_type {
                let name = |c: &Option<String>| c.as_deref().map_or("the default".into(), |c| format!("\"{c}\""));
                emit(
                    "MG206",
                    format!(
                        "collation changed from {} to {}: how the running app's queries sort and compare it changes",
                        name(&a.collation),
                        name(&b.collation)
                    ),
                );
            }
            match (&a.default, &b.default) {
                // An identity or a generated expression fills the column in its place: MG208 and MG217 judge that.
                (Some(_), None) if b.identity || b.generated.is_some() => {}
                (Some(d), None) => emit("MG207", format!("default {d} dropped")),
                (Some(x), Some(y)) if x != y => {
                    emit("MG209", format!("default changed from {x} to {y}"))
                }
                // The running app's inserts that leave the column out stored NULL, and now store this.
                (None, Some(y)) if a.nullable => {
                    emit("MG209", format!("default {y} added where it was NULL"))
                }
                _ => {}
            }
            match (&a.generated, &b.generated) {
                (Some(g), None) => emit(
                    "MG217",
                    format!(
                        "generated expression {} dropped: the running app never writes this column, so the rows it \
                         inserts now hold {}",
                        g.expression,
                        b.default.as_deref().unwrap_or("NULL")
                    ),
                ),
                (None, Some(_)) => emit(
                    "MG217",
                    "now a generated column: the running app's inserts and updates that write it fail".into(),
                ),
                (x, y) if x != y => emit("MG208", "generated expression changed".into()),
                _ => {}
            }
            if !a.identity_always && b.identity_always {
                emit(
                    "MG208",
                    "now GENERATED ALWAYS AS IDENTITY: the running app's inserts that give it a value fail".into(),
                );
            } else if a.identity && !b.identity && a.default.is_none() && b.default.is_none() {
                emit(
                    "MG217",
                    "no longer an identity: the running app's inserts that leave it out now store NULL or fail".into(),
                );
            } else if !a.identity && b.identity {
                emit("MG208", "now an identity column".into());
            }
        }
        (Detail::PrimaryKey { columns }, _) => emit(
            "MG305",
            format!("primary key changed from ({})", columns.join(", ")),
        ),
        (Detail::Unique { .. }, _) => emit("MG302", "UNIQUE constraint changed".into()),
        (Detail::Check { expression: x, .. }, Detail::Check { expression: y, .. }) => {
            emit(
                "MG301",
                if x == y {
                    "CHECK now validated".into()
                } else {
                    format!("CHECK changed to ({y})")
                },
            );
        }
        (Detail::ForeignKey(_), _) => emit("MG303", "foreign key changed".into()),
        (Detail::Index(_), Detail::Index(i)) if i.unique => {
            emit("MG302", "unique index changed".into())
        }
        (Detail::Index(_), _) => emit("MG402", "index changed".into()),
        (Detail::Table { unlogged: false, .. }, Detail::Table { unlogged: true, .. }) => emit(
            "MG215",
            "made UNLOGGED: a crash empties it, and replicas (a standby promoted after a failover) never get its rows"
                .into(),
        ),
        (Detail::View { .. }, _) => emit("MG502", "view definition changed".into()),
        (
            Detail::Trigger {
                definition: was,
                function_sha256: ran,
                ..
            },
            Detail::Trigger {
                definition,
                function_sha256: runs,
                ..
            },
        ) if was == definition && ran != runs => emit(
            "MG504",
            format!("trigger changed through its function, which has a new body: {definition}"),
        ),
        (_, Detail::Trigger { definition, .. }) => {
            emit("MG504", format!("trigger changed to: {definition}"))
        }
        (Detail::Routine { arguments: x, .. }, Detail::Routine { arguments: y, .. }) if x != y => {
            emit(
                "MG505",
                format!("routine arguments changed from ({x}) to ({y})"),
            );
        }
        // Same arguments, so the same routine to PostgreSQL: what the running app's calls get back, and what they may
        // leave out, can still change.
        (
            Detail::Routine {
                signature: was,
                returns: gave,
                security_definer: definer,
                ..
            },
            Detail::Routine {
                signature: now,
                returns: gives,
                security_definer: still,
                ..
            },
        ) => {
            if *definer && !still {
                emit(
                    "MG505",
                    "now SECURITY INVOKER: it runs with the caller's privileges, not its owner's, so the running \
                     app's calls fail where its role lacks what the owner had"
                        .into(),
                );
            }
            if !gave.is_empty() && !gives.is_empty() && gave != gives {
                emit(
                    "MG505",
                    format!(
                        "result type changed from {gave} to {gives}: the running app reads the old one"
                    ),
                );
            }
            let (before, after) = (arguments(was), arguments(now));
            let lost: Vec<&str> = before
                .iter()
                .zip(&after)
                .filter(|(b, a)| b.contains(" DEFAULT ") && !a.contains(" DEFAULT "))
                .map(|(b, _)| b.split(" DEFAULT ").next().unwrap_or(b))
                .collect();
            if !lost.is_empty() {
                emit(
                    "MG505",
                    format!(
                        "default removed from {}: the running app's calls that leave it out fail",
                        lost.join(", ")
                    ),
                );
            }
        }
        (Detail::Enum { values: x }, Detail::Enum { values: y }) => {
            let gone: Vec<&str> = x
                .iter()
                .filter(|v| !y.contains(v))
                .map(String::as_str)
                .collect();
            if !gone.is_empty() {
                emit("MG601", format!("enum values removed: {}", gone.join(", ")));
            }
            let new: Vec<&str> = y
                .iter()
                .filter(|v| !x.contains(v))
                .map(String::as_str)
                .collect();
            if !new.is_empty() {
                emit(
                    "MG605",
                    format!(
                        "enum values added: {}: rows the head version writes with them reach the running app, which \
                         may not know them",
                        new.join(", ")
                    ),
                );
            }
        }
        // shortcut: table options (SQLite STRICT, WITHOUT ROWID), routine bodies and sequence types are compared but not
        // classified; the mixed-version test is what judges them.
        _ => {}
    }
}

/// Same family and size, and a declared name that differs at most in case or spacing.
fn same_type(a: &DataType, b: &DataType) -> bool {
    let squash = |s: &str| {
        s.split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase()
    };
    (a.family, a.length, a.precision, a.scale) == (b.family, b.length, b.precision, b.scale)
        && squash(&a.raw) == squash(&b.raw)
}

/// The kind of value a type family holds, for telling a widening (integer to bigint, date to timestamp) from a change
/// of kind (a number to text). Families with no kin are their own kind.
fn kind_of(f: TypeFamily) -> TypeFamily {
    use TypeFamily::*;
    match f {
        Integer | Decimal | Float => Integer,
        Date | Time | Timestamp => Timestamp,
        other => other,
    }
}

/// Whether some value of type `a` may not fit in type `b`.
fn narrows(a: &DataType, b: &DataType) -> bool {
    use TypeFamily::*;
    // A size limit added or lowered; `None` is unbounded.
    let smaller = |x: Option<u32>, y: Option<u32>| y.is_some_and(|y| x.is_none_or(|x| y < x));
    if a.family != b.family {
        let widens = matches!(
            (a.family, b.family),
            (_, Text) | (Integer, Decimal) | (Date, Timestamp)
        );
        return !widens || smaller(None, b.length) || smaller(None, b.precision);
    }
    let digits = |t: &DataType| t.precision.map(|p| p.saturating_sub(t.scale.unwrap_or(0)));
    smaller(a.length, b.length)
        || smaller(digits(a), digits(b))
        || smaller(
            a.scale.or(a.precision.map(|_| 0)),
            b.scale.or(b.precision.map(|_| 0)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, Generated, Index, IndexPart};

    const ALL_KINDS: [Kind; 13] = [
        Kind::Namespace,
        Kind::Table,
        Kind::Column,
        Kind::PrimaryKey,
        Kind::Unique,
        Kind::Check,
        Kind::ForeignKey,
        Kind::Index,
        Kind::View,
        Kind::Trigger,
        Kind::Routine,
        Kind::Enum,
        Kind::Sequence,
    ];

    fn ty(
        raw: &str,
        family: TypeFamily,
        length: Option<u32>,
        precision: Option<u32>,
        scale: Option<u32>,
    ) -> DataType {
        DataType {
            raw: raw.into(),
            family,
            length,
            precision,
            scale,
        }
    }

    fn text() -> DataType {
        ty("TEXT", TypeFamily::Text, None, None, None)
    }

    fn column(
        name: &str,
        ordinal: u32,
        data_type: DataType,
        nullable: bool,
        default: Option<&str>,
    ) -> Object {
        Object {
            namespace: "main".into(),
            name: name.into(),
            parent: Some("t".into()),
            detail: Detail::Column(Column {
                ordinal,
                data_type,
                nullable,
                default: default.map(Into::into),
                generated: None,
                identity: false,
                identity_always: false,
                collation: None,
            }),
        }
    }

    fn on_t(name: &str, detail: Detail) -> Object {
        Object {
            namespace: "main".into(),
            name: name.into(),
            parent: Some("t".into()),
            detail,
        }
    }

    fn top(name: &str, detail: Detail) -> Object {
        Object {
            namespace: "main".into(),
            name: name.into(),
            parent: None,
            detail,
        }
    }

    /// The fixture every case starts from: table `t (id, a TEXT)`, plus whatever else the case needs on both sides.
    fn base_objects() -> Vec<Object> {
        vec![
            top("main", Detail::Namespace {}),
            top(
                "t",
                Detail::Table {
                    strict: false,
                    without_rowid: false,
                    unlogged: false,
                },
            ),
            column(
                "id",
                0,
                ty("INTEGER", TypeFamily::Integer, None, None, None),
                false,
                None,
            ),
            column("a", 1, text(), true, Some("'x'")),
        ]
    }

    fn snap(objects: Vec<Object>) -> Snapshot {
        Snapshot::new("test", None, ALL_KINDS.into_iter().collect(), objects).unwrap()
    }

    fn rules_between(base: Vec<Object>, head: Vec<Object>) -> Vec<&'static str> {
        let (b, h) = (snap(base), snap(head));
        classify(&diff(&b, &h))
            .into_iter()
            .map(|f| f.rule)
            .collect()
    }

    /// Replace the object with `o`'s key, or add it.
    fn with(mut objects: Vec<Object>, o: Object) -> Vec<Object> {
        objects.retain(|x| x.key() != o.key());
        objects.push(o);
        objects
    }

    fn without(mut objects: Vec<Object>, kind: Kind, name: &str) -> Vec<Object> {
        objects.retain(|x| !(x.kind() == kind && x.name == name));
        objects
    }

    fn index(unique: bool, cols: &[&str]) -> Detail {
        Detail::Index(Index {
            unique,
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
        })
    }

    fn fk(on_delete: &str) -> Detail {
        Detail::ForeignKey(ForeignKey {
            columns: vec!["a".into()],
            ref_namespace: "main".into(),
            ref_table: "p".into(),
            ref_columns: vec!["id".into()],
            on_delete: on_delete.into(),
            on_update: "NO ACTION".into(),
            deferrable: false,
            initially_deferred: false,
            validated: true,
            match_full: false,
        })
    }

    fn trigger_running(definition: &str, function_sha256: &str) -> Detail {
        let mut t = trigger(definition);
        if let Detail::Trigger {
            function_sha256: f, ..
        } = &mut t
        {
            *f = function_sha256.into();
        }
        t
    }

    fn trigger(definition: &str) -> Detail {
        Detail::Trigger {
            timing: "AFTER".into(),
            events: vec!["INSERT".into()],
            definition: definition.into(),
            function_sha256: String::new(),
        }
    }

    fn generated(expression: &str) -> Object {
        let mut c = column("g", 2, text(), true, None);
        if let Detail::Column(col) = &mut c.detail {
            col.generated = Some(Generated {
                expression: expression.into(),
                stored: false,
            });
        }
        c
    }

    fn filled(name: &str, default: Option<&str>, identity: bool, always: bool) -> Object {
        let mut c = column(
            name,
            2,
            ty("integer", TypeFamily::Integer, None, None, None),
            false,
            default,
        );
        if let Detail::Column(col) = &mut c.detail {
            (col.identity, col.identity_always) = (identity, always);
        }
        c
    }

    fn messages_between(base: Vec<Object>, head: Vec<Object>) -> Vec<(&'static str, String)> {
        classify(&diff(&snap(base), &snap(head)))
            .into_iter()
            .map(|f| (f.rule, f.message))
            .collect()
    }

    #[test]
    fn a_column_the_database_stops_or_starts_filling_is_mg217() {
        let b = base_objects;
        assert_eq!(
            messages_between(with(b(), generated("upper(a)")), with(b(), column("g", 2, text(), true, None))),
            [(
                "MG217",
                "generated expression upper(a) dropped: the running app never writes this column, so the rows it \
                 inserts now hold NULL"
                    .into()
            )]
        );
        assert_eq!(
            rules_between(
                with(b(), column("g", 2, text(), true, None)),
                with(b(), generated("upper(a)"))
            ),
            ["MG217"]
        );
        let identity = || with(b(), filled("n", None, true, false));
        assert_eq!(
            rules_between(identity(), with(b(), filled("n", None, false, false))),
            ["MG217"]
        );
        // An identity replaced by a default still fills the column.
        assert!(
            rules_between(identity(), with(b(), filled("n", Some("0"), false, false))).is_empty()
        );
    }

    #[test]
    fn an_identity_only_breaks_the_running_app_when_it_refuses_given_values() {
        let b = base_objects;
        let serial = || {
            with(
                b(),
                filled("n", Some("nextval('t_n_seq'::regclass)"), true, false),
            )
        };
        // serial to an identity drops the sequence's default, and the identity fills the column in its place.
        assert!(rules_between(serial(), with(b(), filled("n", None, true, false))).is_empty());
        assert_eq!(
            messages_between(serial(), with(b(), filled("n", None, true, true))),
            [(
                "MG208",
                "now GENERATED ALWAYS AS IDENTITY: the running app's inserts that give it a value fail".into()
            )]
        );
        assert_eq!(
            rules_between(
                with(b(), filled("n", None, false, false)),
                with(b(), filled("n", None, true, false))
            ),
            ["MG208"]
        );
        // serial losing its default without an identity is MG207 alone.
        assert_eq!(
            rules_between(serial(), with(b(), filled("n", None, false, false))),
            ["MG207"]
        );
    }

    #[test]
    fn a_new_collation_names_both_and_says_what_changes() {
        let b = base_objects;
        let mut collated = column("a", 1, text(), true, Some("'x'"));
        if let Detail::Column(c) = &mut collated.detail {
            c.collation = Some("NOCASE".into());
        }
        assert_eq!(
            messages_between(b(), with(b(), collated)),
            [(
                "MG206",
                "collation changed from the default to \"NOCASE\": how the running app's queries sort and compare it \
                 changes"
                    .into()
            )]
        );
    }

    #[test]
    fn a_type_that_had_no_collation_gaining_one_is_the_type_change_alone() {
        // MySQL: an int has no collation, a varchar always names one; the type change already says it all.
        let b = base_objects;
        let int = column(
            "n",
            2,
            ty("int", TypeFamily::Integer, None, None, None),
            true,
            None,
        );
        let mut varchar = column(
            "n",
            2,
            ty("varchar(20)", TypeFamily::Text, Some(20), None, None),
            true,
            None,
        );
        if let Detail::Column(c) = &mut varchar.detail {
            c.collation = Some("utf8mb4_0900_ai_ci".into());
        }
        let messages = messages_between(with(b(), int.clone()), with(b(), varchar.clone()));
        assert!(
            messages.iter().all(|(_, m)| !m.contains("collation")),
            "{messages:?}"
        );
        assert!(!messages.is_empty(), "the type change itself is reported");
        // Back the other way, the same.
        let messages = messages_between(with(b(), varchar), with(b(), int));
        assert!(
            messages.iter().all(|(_, m)| !m.contains("collation")),
            "{messages:?}"
        );
    }

    struct Case {
        rule: &'static str,
        base: Vec<Object>,
        bad: Vec<Object>,
        good: Vec<Object>,
    }

    /// Per rule: a base, a head that must raise the rule, and a nearby safe head that must not.
    fn cases() -> Vec<Case> {
        let b = base_objects;
        let with_extra = |extra: Vec<Object>| {
            let mut v = b();
            v.extend(extra);
            v
        };
        let dec = |p, s| {
            ty(
                &format!("DECIMAL({p},{s})"),
                TypeFamily::Decimal,
                None,
                Some(p),
                Some(s),
            )
        };
        let num_col = |t: DataType| column("n", 2, t, true, None);
        let routine = |args: &str, body: &str| {
            top(
                "f",
                Detail::Routine {
                    arguments: args.into(),
                    definition_sha256: body.into(),
                    security_definer: false,
                    signature: String::new(),
                    returns: String::new(),
                },
            )
        };
        let en = |v: &[&str]| {
            top(
                "mood",
                Detail::Enum {
                    values: v.iter().map(|s| (*s).into()).collect(),
                },
            )
        };
        let seq = top(
            "s",
            Detail::Sequence {
                data_type: "bigint".into(),
                owned_by: None,
            },
        );
        let view = |d: &str| {
            top(
                "v",
                Detail::View {
                    definition: d.into(),
                    materialized: false,
                },
            )
        };
        let pk = |c: &[&str]| {
            on_t(
                "t_pkey",
                Detail::PrimaryKey {
                    columns: c.iter().map(|s| (*s).into()).collect(),
                },
            )
        };
        let unique = |c: &[&str]| {
            on_t(
                "t_a_key",
                Detail::Unique {
                    columns: c.iter().map(|s| (*s).into()).collect(),
                    nulls_not_distinct: false,
                },
            )
        };
        let collated = |name: &str| {
            let mut c = column("a", 1, text(), true, Some("'x'"));
            if let Detail::Column(col) = &mut c.detail {
                col.collation = Some(name.into());
            }
            c
        };
        let check = |e: &str| {
            on_t(
                "t_check",
                Detail::Check {
                    expression: e.into(),
                    validated: true,
                },
            )
        };
        vec![
            Case {
                rule: "MG101",
                base: b(),
                bad: without(
                    without(without(b(), Kind::Table, "t"), Kind::Column, "id"),
                    Kind::Column,
                    "a",
                ),
                good: with(
                    b(),
                    top(
                        "u",
                        Detail::Table {
                            strict: false,
                            without_rowid: false,
                            unlogged: false,
                        },
                    ),
                ),
            },
            Case {
                rule: "MG201",
                base: b(),
                bad: without(b(), Kind::Column, "a"),
                good: with(b(), column("c", 2, text(), true, None)),
            },
            Case {
                rule: "MG203",
                base: b(),
                bad: with(b(), column("c", 2, text(), false, None)),
                good: with(b(), column("c", 2, text(), false, Some("''"))),
            },
            Case {
                rule: "MG204",
                base: b(),
                bad: with(b(), column("a", 1, text(), false, Some("'x'"))),
                good: with(
                    b(),
                    column(
                        "id",
                        0,
                        ty("INTEGER", TypeFamily::Integer, None, None, None),
                        false,
                        None,
                    ),
                ),
            },
            Case {
                rule: "MG205",
                base: with_extra(vec![num_col(dec(10, 2))]),
                bad: with_extra(vec![num_col(dec(8, 2))]),
                good: with_extra(vec![num_col(dec(12, 2))]),
            },
            Case {
                rule: "MG206",
                base: b(),
                bad: with(
                    b(),
                    column(
                        "a",
                        1,
                        ty("CLOB", TypeFamily::Text, None, None, None),
                        true,
                        Some("'x'"),
                    ),
                ),
                good: with(
                    b(),
                    column(
                        "a",
                        1,
                        ty("text", TypeFamily::Text, None, None, None),
                        true,
                        Some("'x'"),
                    ),
                ),
            },
            Case {
                rule: "MG207",
                base: b(),
                bad: with(b(), column("a", 1, text(), true, None)),
                good: b(),
            },
            Case {
                rule: "MG208",
                base: b(),
                bad: with(b(), generated("upper(a)")),
                good: with(b(), column("g", 2, text(), true, None)),
            },
            Case {
                rule: "MG209",
                base: b(),
                bad: with(b(), column("a", 1, text(), true, Some("'y'"))),
                good: b(),
            },
            Case {
                rule: "MG210",
                base: b(),
                bad: with(b(), column("c", 2, text(), true, None)),
                good: b(),
            },
            Case {
                rule: "MG301",
                base: b(),
                bad: with(b(), check("a <> ''")),
                good: b(),
            },
            Case {
                rule: "MG302",
                base: b(),
                bad: with(
                    b(),
                    on_t(
                        "t_a_key",
                        Detail::Unique {
                            columns: vec!["a".into()],
                            nulls_not_distinct: false,
                        },
                    ),
                ),
                good: with(b(), on_t("t_a", index(false, &["a"]))),
            },
            Case {
                rule: "MG303",
                base: b(),
                bad: with(b(), on_t("t_a_fkey", fk("CASCADE"))),
                good: b(),
            },
            Case {
                rule: "MG304",
                base: with_extra(vec![check("a <> ''")]),
                bad: b(),
                good: with_extra(vec![check("a <> ''")]),
            },
            Case {
                rule: "MG305",
                base: b(),
                bad: with(
                    b(),
                    on_t(
                        "t_pkey",
                        Detail::PrimaryKey {
                            columns: vec!["id".into()],
                        },
                    ),
                ),
                good: b(),
            },
            Case {
                rule: "MG402",
                base: with_extra(vec![on_t("t_a", index(false, &["a"]))]),
                bad: b(),
                good: with_extra(vec![on_t("t_a", index(false, &["a"]))]),
            },
            Case {
                rule: "MG501",
                base: with_extra(vec![view("SELECT a FROM t")]),
                bad: b(),
                good: with_extra(vec![view("SELECT a FROM t")]),
            },
            Case {
                rule: "MG502",
                base: with_extra(vec![view("SELECT a FROM t")]),
                bad: with_extra(vec![view("SELECT id FROM t")]),
                good: with_extra(vec![view("SELECT a FROM t")]),
            },
            Case {
                rule: "MG503",
                base: b(),
                bad: with(b(), on_t("t_audit", trigger("x"))),
                good: b(),
            },
            Case {
                rule: "MG504",
                base: with_extra(vec![on_t("t_audit", trigger("x"))]),
                bad: with_extra(vec![on_t("t_audit", trigger("y"))]),
                good: with_extra(vec![on_t("t_audit", trigger("x"))]),
            },
            // The same definition, executing a function with a new body.
            Case {
                rule: "MG504",
                base: with_extra(vec![on_t("t_audit", trigger_running("x", "f1"))]),
                bad: with_extra(vec![on_t("t_audit", trigger_running("x", "f2"))]),
                good: with_extra(vec![on_t("t_audit", trigger_running("x", "f1"))]),
            },
            Case {
                rule: "MG505",
                base: with_extra(vec![routine("integer", "h1")]),
                bad: with_extra(vec![routine("integer, text", "h1")]),
                good: with_extra(vec![routine("integer", "h2")]),
            },
            Case {
                rule: "MG219",
                base: with(b(), column("a", 1, text(), false, Some("'x'"))),
                bad: with(b(), column("a", 1, text(), true, Some("'x'"))),
                good: with(b(), column("a", 1, text(), false, Some("'x'"))),
            },
            Case {
                rule: "MG605",
                base: with_extra(vec![en(&["sad", "ok"])]),
                bad: with_extra(vec![en(&["sad", "ok", "happy"])]),
                good: with_extra(vec![en(&["ok", "sad"])]),
            },
            Case {
                rule: "MG601",
                base: with_extra(vec![en(&["sad", "ok"])]),
                bad: with_extra(vec![en(&["sad", "fine"])]),
                good: with_extra(vec![en(&["sad", "ok", "happy"])]),
            },
            Case {
                rule: "MG215",
                base: b(),
                bad: with(
                    b(),
                    top(
                        "t",
                        Detail::Table {
                            strict: false,
                            without_rowid: false,
                            unlogged: true,
                        },
                    ),
                ),
                good: b(),
            },
            Case {
                rule: "MG603",
                base: with_extra(vec![seq.clone()]),
                bad: b(),
                good: with_extra(vec![seq]),
            },
            // The other branches of rules above: changed rather than added, dropped rather than changed.
            Case {
                rule: "MG302",
                base: b(),
                bad: with(b(), on_t("t_a_u", index(true, &["a"]))),
                good: with(b(), on_t("t_a_u", index(false, &["a"]))),
            },
            Case {
                rule: "MG504",
                base: with_extra(vec![on_t("t_audit", trigger("x"))]),
                bad: b(),
                good: with_extra(vec![on_t("t_audit", trigger("x"))]),
            },
            Case {
                rule: "MG505",
                base: with_extra(vec![routine("integer", "h1")]),
                bad: b(),
                good: with_extra(vec![routine("integer", "h1")]),
            },
            Case {
                rule: "MG601",
                base: with_extra(vec![en(&["sad"])]),
                bad: b(),
                good: with_extra(vec![en(&["sad"])]),
            },
            Case {
                rule: "MG206",
                base: b(),
                bad: with(b(), collated("NOCASE")),
                good: b(),
            },
            Case {
                rule: "MG217",
                base: with(b(), generated("upper(a)")),
                bad: with(b(), column("g", 2, text(), true, None)),
                good: with(b(), generated("upper(a)")),
            },
            Case {
                rule: "MG208",
                base: with(b(), generated("upper(a)")),
                bad: with(b(), generated("lower(a)")),
                good: with(b(), generated("upper(a)")),
            },
            Case {
                rule: "MG305",
                base: with(b(), pk(&["id"])),
                bad: with(b(), pk(&["id", "a"])),
                good: with(b(), pk(&["id"])),
            },
            Case {
                rule: "MG302",
                base: with(b(), unique(&["a"])),
                bad: with(b(), unique(&["a", "id"])),
                good: with(b(), unique(&["a"])),
            },
            Case {
                rule: "MG301",
                base: with(b(), check("a <> ''")),
                bad: with(b(), check("length(a) > 1")),
                good: with(b(), check("a <> ''")),
            },
            Case {
                rule: "MG303",
                base: with(b(), on_t("t_a_fkey", fk("CASCADE"))),
                bad: with(b(), on_t("t_a_fkey", fk("SET NULL"))),
                good: with(b(), on_t("t_a_fkey", fk("CASCADE"))),
            },
            Case {
                rule: "MG302",
                base: with(b(), on_t("t_a_u", index(true, &["a"]))),
                bad: with(b(), on_t("t_a_u", index(true, &["a", "id"]))),
                good: with(b(), on_t("t_a_u", index(false, &["a", "id"]))),
            },
            Case {
                rule: "MG402",
                base: with(b(), on_t("t_a", index(false, &["a"]))),
                bad: with(b(), on_t("t_a", index(false, &["a", "id"]))),
                good: with(b(), on_t("t_a", index(false, &["a"]))),
            },
        ]
    }

    #[test]
    fn a_first_default_is_a_change_where_the_running_app_got_null() {
        let at = |nullable, default| {
            let mut v = base_objects();
            v.pop();
            with(v, column("a", 1, text(), nullable, default))
        };
        assert!(rules_between(at(true, None), at(true, Some("'y'"))).contains(&"MG209"));
        // Nothing the running app sends is refused: a warning. A default that changes value stays an error.
        let severity = |base: Vec<Object>, head: Vec<Object>| {
            classify(&diff(&snap(base), &snap(head)))
                .into_iter()
                .filter(|f| f.rule == "MG209")
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            severity(at(true, None), at(true, Some("'y'"))),
            [Severity::Warning]
        );
        assert_eq!(
            severity(at(true, Some("'x'")), at(true, Some("'y'"))),
            [Severity::Error]
        );
        // NOT NULL with no default: an insert leaving it out already failed, so no row of the running app's changes.
        assert!(!rules_between(at(false, None), at(false, Some("'y'"))).contains(&"MG209"));
    }

    #[test]
    fn every_rule_fails_its_bad_fixture_and_passes_its_good_one() {
        let cases = cases();
        let covered: BTreeSet<&str> = cases.iter().map(|c| c.rule).collect();
        assert_eq!(
            covered,
            EMITTED.into_iter().collect(),
            "each emitted rule needs a case"
        );
        for c in cases {
            let bad = rules_between(c.base.clone(), c.bad);
            assert!(
                bad.contains(&c.rule),
                "{}: bad fixture raised {bad:?}",
                c.rule
            );
            let good = rules_between(c.base, c.good);
            assert!(
                !good.contains(&c.rule),
                "{}: good fixture raised {good:?}",
                c.rule
            );
        }
    }

    #[test]
    fn identical_snapshots_have_no_changes() {
        assert!(diff(&snap(base_objects()), &snap(base_objects())).is_empty());
    }

    #[test]
    fn contents_of_a_new_or_dropped_table_are_not_reported_again() {
        let mut head = base_objects();
        head.extend([
            top(
                "u",
                Detail::Table {
                    strict: false,
                    without_rowid: false,
                    unlogged: false,
                },
            ),
            Object {
                parent: Some("u".into()),
                ..column("x", 0, text(), false, None)
            },
        ]);
        assert_eq!(rules_between(base_objects(), head), Vec::<&str>::new());
        let dropped = rules_between(base_objects(), vec![top("main", Detail::Namespace {})]);
        assert_eq!(dropped, ["MG101"]);
    }

    #[test]
    fn a_routine_keeping_its_arguments_can_still_break_its_callers() {
        let f = |sig: &str, returns: &str| Object {
            namespace: "public".into(),
            name: "up(p_url text, p_n integer)".into(),
            parent: None,
            detail: Detail::Routine {
                arguments: "p_url text, p_n integer".into(),
                definition_sha256: "a".into(),
                security_definer: false,
                signature: sig.into(),
                returns: returns.into(),
            },
        };
        let old = f("p_url text, p_n integer DEFAULT 0", "uuid");
        let found = |new: Object| {
            classify(&[Change::Changed {
                base: &old,
                head: &new,
            }])
            .into_iter()
            .map(|x| (x.rule, x.severity, x.message))
            .collect::<Vec<_>>()
        };
        let result = found(f("p_url text, p_n integer DEFAULT 0", "jsonb"));
        assert_eq!(result.len(), 1);
        assert!(
            result[0]
                .2
                .contains("result type changed from uuid to jsonb"),
            "{result:?}"
        );
        let default = found(f("p_url text, p_n integer", "uuid"));
        assert_eq!(default.len(), 1);
        assert!(
            default[0].2.contains("default removed from p_n integer"),
            "{default:?}"
        );
        // A new body alone, or a new default, breaks no call.
        assert!(
            found(f(
                "p_url text DEFAULT ''::text, p_n integer DEFAULT 0",
                "uuid"
            ))
            .is_empty()
        );
    }

    #[test]
    fn a_routine_replaced_compatibly_is_a_note() {
        let f = |name: &str, sig: &str, returns: &str| Object {
            namespace: "public".into(),
            name: name.into(),
            parent: None,
            detail: Detail::Routine {
                arguments: String::new(),
                definition_sha256: String::new(),
                security_definer: false,
                signature: sig.into(),
                returns: returns.into(),
            },
        };
        let old = f(
            "up(p_url text, p_n integer)",
            "p_url text, p_n integer DEFAULT 0",
            "uuid",
        );
        let found = |new: Object| {
            classify(&[Change::Dropped(&old), Change::Added(&new)])
                .into_iter()
                .map(|x| (x.rule, x.severity))
                .collect::<Vec<_>>()
        };
        // Old arguments kept, a new one defaulted, the same result type: the old calls still resolve.
        assert_eq!(
            found(f(
                "up(p_url text, p_n integer, p_note text)",
                "p_url text, p_n integer DEFAULT 0, p_note text DEFAULT NULL::text",
                "uuid"
            )),
            [("MG505", Severity::Note)]
        );
        // A new argument without a default, a renamed one, or another result type: the old calls break.
        for new in [
            f(
                "up(a)",
                "p_url text, p_n integer DEFAULT 0, p_note text",
                "uuid",
            ),
            f("up(b)", "url text, p_n integer DEFAULT 0", "uuid"),
            f("up(c)", "p_url text, p_n integer DEFAULT 0", "jsonb"),
        ] {
            assert_eq!(found(new), [("MG505", Severity::Error)]);
        }
        // A new argument whose default holds a comma is still one argument, with a default.
        assert_eq!(
            found(f(
                "up(p_url text, p_n integer, p_tag text)",
                "p_url text, p_n integer DEFAULT 0, p_tag text DEFAULT concat('a', 'b')",
                "uuid"
            )),
            [("MG505", Severity::Note)]
        );
        // A procedure returns nothing; replaced compatibly, it is a note too.
        let proc = |sig: &str| Object {
            namespace: "public".into(),
            name: "tidy(p_days integer)".into(),
            parent: None,
            detail: Detail::Routine {
                arguments: String::new(),
                definition_sha256: String::new(),
                security_definer: false,
                signature: sig.into(),
                returns: String::new(),
            },
        };
        let (was, now) = (
            proc("p_days integer"),
            proc("p_days integer, p_dry boolean DEFAULT false"),
        );
        let got: Vec<_> = classify(&[Change::Dropped(&was), Change::Added(&now)])
            .into_iter()
            .map(|x| (x.rule, x.severity))
            .collect();
        assert_eq!(got, [("MG505", Severity::Note)]);
    }

    #[test]
    fn a_dropped_foreign_key_is_a_warning_unless_its_column_goes_or_it_comes_back() {
        let severities = |base: Vec<Object>, head: Vec<Object>| {
            let (b, h) = (snap(base), snap(head));
            classify(&diff(&b, &h))
                .into_iter()
                .filter(|f| f.rule == "MG304")
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        let keyed = with(base_objects(), on_t("t_a_fkey", fk("CASCADE")));
        assert_eq!(
            severities(keyed.clone(), base_objects()),
            [Severity::Warning]
        );
        let mut column_gone = base_objects();
        column_gone.retain(|o| o.name != "a");
        assert_eq!(severities(keyed.clone(), column_gone), [Severity::Note]);
        let renamed = with(base_objects(), on_t("t_a_ref", fk("CASCADE")));
        assert_eq!(severities(keyed, renamed), [Severity::Note]);
    }

    #[test]
    fn a_changed_delete_action_is_a_warning_unless_the_schema_can_refuse_the_delete() {
        // `t.a` references `p`; `extra` is what else the head schema holds.
        let level = |was: &Detail, now: &Detail, extra: Vec<Object>| {
            let base = snap(with(base_objects(), on_t("t_a_fkey", was.clone())));
            let mut objects = with(base_objects(), on_t("t_a_fkey", now.clone()));
            for o in extra {
                objects = with(objects, o);
            }
            let head = snap(objects);
            let changes = diff(&base, &head);
            let mut found = classify(&changes);
            delete_actions(&mut found, &changes, head.objects());
            found
                .into_iter()
                .find(|f| f.rule == "MG303" && f.object == "main.t.t_a_fkey")
                .map(|f| f.severity)
        };
        let (error, warning) = (Some(Severity::Error), Some(Severity::Warning));
        let key = |action: &str, change: &dyn Fn(&mut ForeignKey)| {
            let Detail::ForeignKey(mut key) = fk(action) else {
                unreachable!()
            };
            change(&mut key);
            Detail::ForeignKey(key)
        };
        // A key of table `c` on `t`, which a delete of `t`'s rows meets next.
        let grandchild = |action: &str| Object {
            parent: Some("c".into()),
            ..on_t(
                "c_t_id_fkey",
                key(action, &|k| {
                    (k.ref_table, k.columns) = ("t".into(), vec!["t_id".into()]);
                }),
            )
        };
        let their_column = |nullable: bool| Object {
            parent: Some("c".into()),
            ..column("t_id", 0, text(), nullable, None)
        };
        let fires = |event: &str| {
            on_t(
                "guard",
                Detail::Trigger {
                    timing: "BEFORE".into(),
                    events: vec![event.into()],
                    definition: "guard()".into(),
                    function_sha256: String::new(),
                },
            )
        };
        let distinct_nulls = |nulls_not_distinct| {
            on_t(
                "t_a_key",
                Detail::Unique {
                    columns: vec!["a".into()],
                    nulls_not_distinct,
                },
            )
        };
        let checked = || {
            on_t(
                "t_check",
                Detail::Check {
                    expression: "(A IS NOT NULL)".into(),
                    validated: true,
                },
            )
        };
        let distinct_index = || {
            let Detail::Index(mut i) = index(true, &["a"]) else {
                unreachable!()
            };
            i.nulls_not_distinct = true;
            on_t("t_a_idx", Detail::Index(i))
        };
        let required = || column("a", 1, text(), false, None);

        // SET NULL let the delete through, and CASCADE does unless something below refuses to go.
        for (extra, want) in [
            (vec![], warning),
            (vec![grandchild("CASCADE")], warning),
            (vec![grandchild("SET NULL"), their_column(true)], warning),
            (vec![grandchild("SET NULL"), their_column(false)], error),
            (vec![grandchild("NO ACTION")], error),
            (vec![fires("DELETE")], error),
            (vec![fires("UPDATE")], warning),
        ] {
            let what = format!("{extra:?}");
            assert_eq!(
                level(&fk("SET NULL"), &fk("CASCADE"), extra),
                want,
                "{what}"
            );
        }
        // CASCADE let it through, and SET NULL does unless something refuses the NULL.
        for (extra, want) in [
            (vec![], warning),
            (vec![required()], error),
            (vec![checked()], error),
            (vec![distinct_nulls(false)], warning),
            (vec![distinct_nulls(true)], error),
            (vec![distinct_index()], error),
            (vec![fires("UPDATE OF a")], error),
            (vec![fires("DELETE")], warning),
        ] {
            let what = format!("{extra:?}");
            assert_eq!(
                level(&fk("CASCADE"), &fk("SET NULL"), extra),
                want,
                "{what}"
            );
        }
        // A key that refused the delete already: nothing the new action meets refuses more.
        for was in ["RESTRICT", "NO ACTION"] {
            for now in ["CASCADE", "SET NULL", "SET DEFAULT"] {
                let extra = vec![grandchild("NO ACTION"), required()];
                assert_eq!(level(&fk(was), &fk(now), extra), warning, "{was} to {now}");
            }
        }
        // Unless it was checked at commit: the app may delete both rows itself.
        let late = |action: &str| key(action, &|k| k.deferrable = true);
        assert_eq!(
            level(
                &late("NO ACTION"),
                &late("CASCADE"),
                vec![grandchild("NO ACTION")]
            ),
            error
        );
        assert_eq!(level(&fk("RESTRICT"), &fk("NO ACTION"), vec![]), warning);
        assert_eq!(level(&fk("NO ACTION"), &fk("RESTRICT"), vec![]), error);
        assert_eq!(level(&fk("CASCADE"), &fk("SET DEFAULT"), vec![]), error);
        assert_eq!(level(&fk("SET NULL"), &fk("NO ACTION"), vec![]), error);
        // Another part of the key changed with it.
        let updates = key("CASCADE", &|k| k.on_update = "CASCADE".into());
        assert_eq!(level(&fk("RESTRICT"), &updates, vec![]), error);
        // A table that references itself ends the walk.
        let own = on_t("t_id_fkey", key("CASCADE", &|k| k.ref_table = "t".into()));
        assert_eq!(level(&fk("SET NULL"), &fk("CASCADE"), vec![own]), warning);
    }

    #[test]
    fn a_type_change_to_another_kind_of_value_is_an_error() {
        let level = |from: DataType, to: DataType| {
            let col = |t: DataType| column("p", 3, t, true, None);
            let (b, h) = (
                snap(with(base_objects(), col(from))),
                snap(with(base_objects(), col(to))),
            );
            classify(&diff(&b, &h))
                .into_iter()
                .filter(|f| f.rule == "MG206")
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        let int = || ty("integer", TypeFamily::Integer, None, None, None);
        // A number becoming text: typed clients that read a number now get a string.
        assert_eq!(
            level(int(), ty("text", TypeFamily::Text, None, None, None)),
            [Severity::Error]
        );
        // A wider number stays a number: a warning, as before.
        assert_eq!(
            level(int(), ty("bigint", TypeFamily::Integer, None, None, None)),
            [Severity::Warning]
        );
        assert_eq!(
            level(int(), ty("numeric", TypeFamily::Decimal, None, None, None)),
            [Severity::Warning]
        );
        assert_eq!(
            level(
                ty("date", TypeFamily::Date, None, None, None),
                ty("timestamp", TypeFamily::Timestamp, None, None, None)
            ),
            [Severity::Warning]
        );
    }

    #[test]
    fn a_dropped_primary_or_unique_key_is_a_warning_unless_its_column_goes_or_it_comes_back() {
        // The running app's upsert (ON CONFLICT on the key) fails without it, and duplicates can now be written.
        let severities = |base: Vec<Object>, head: Vec<Object>| {
            let (b, h) = (snap(base), snap(head));
            classify(&diff(&b, &h))
                .into_iter()
                .filter(|f| f.rule == "MG304")
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        for key in [
            Detail::PrimaryKey {
                columns: vec!["a".into()],
            },
            Detail::Unique {
                columns: vec!["a".into()],
                nulls_not_distinct: false,
            },
        ] {
            let keyed = with(base_objects(), on_t("t_key", key.clone()));
            assert_eq!(
                severities(keyed.clone(), base_objects()),
                [Severity::Warning],
                "{key:?}"
            );
            let mut column_gone = base_objects();
            column_gone.retain(|o| o.name != "a");
            assert_eq!(
                severities(keyed.clone(), column_gone),
                [Severity::Note],
                "{key:?}"
            );
            let renamed = with(base_objects(), on_t("t_key_2", key.clone()));
            assert_eq!(severities(keyed, renamed), [Severity::Note], "{key:?}");
        }
    }

    #[test]
    fn a_json_column_added_to_a_table_is_a_warning_jsonb_a_note() {
        let found = |raw: &str| {
            let head = with(
                base_objects(),
                column(
                    "p",
                    3,
                    ty(raw, TypeFamily::Json, None, None, None),
                    true,
                    None,
                ),
            );
            let (b, h) = (snap(base_objects()), snap(head));
            let changes = diff(&b, &h);
            let mut f = classify(&changes);
            json_columns(&mut f, &changes);
            f.into_iter()
                .map(|f| (f.rule, f.severity))
                .collect::<Vec<_>>()
        };
        assert_eq!(found("json"), [("MG220", Severity::Warning)]);
        assert_eq!(found("json[]"), [("MG220", Severity::Warning)]);
        assert_eq!(found("jsonb"), [("MG210", Severity::Note)]);
    }

    #[test]
    fn a_serial_turned_identity_drops_its_sequence_with_a_warning() {
        let seq = |owner: &str| {
            top(
                "t_id_seq",
                Detail::Sequence {
                    data_type: "integer".into(),
                    owned_by: Some(owner.into()),
                },
            )
        };
        let id = |identity: bool| {
            let mut o = column("id", 1, text(), false, None);
            let Detail::Column(c) = &mut o.detail else {
                unreachable!()
            };
            c.identity = identity;
            o
        };
        let found = |owner: &str, now: &Object| {
            let (was, owned) = (id(false), seq(owner));
            classify(&[
                Change::Dropped(&owned),
                Change::Changed {
                    base: &was,
                    head: now,
                },
            ])
            .into_iter()
            .filter(|f| f.rule == "MG603")
            .map(|f| f.severity)
            .collect::<Vec<_>>()
        };
        assert_eq!(found("t.id", &id(true)), [Severity::Warning]);
        // Owned by another column, or the column did not become an identity: the sequence is simply gone.
        assert_eq!(found("t.other", &id(true)), [Severity::Error]);
        let mut moved = id(false);
        moved.detail = column("id", 2, text(), false, None).detail;
        assert_eq!(found("t.id", &moved), [Severity::Error]);
    }

    #[test]
    fn a_kind_one_reader_cannot_see_is_not_a_drop() {
        let mut base = base_objects();
        base.push(top(
            "f",
            Detail::Routine {
                arguments: String::new(),
                definition_sha256: String::new(),
                security_definer: false,
                signature: String::new(),
                returns: String::new(),
            },
        ));
        let b = snap(base);
        let h = Snapshot::new(
            "test",
            None,
            [Kind::Namespace, Kind::Table, Kind::Column]
                .into_iter()
                .collect(),
            base_objects(),
        )
        .unwrap();
        assert!(diff(&b, &h).is_empty());
    }

    #[test]
    fn narrowing_follows_family_and_size() {
        use TypeFamily::*;
        let t = |f, l| ty("x", f, l, None, None);
        assert!(narrows(&t(Text, None), &t(Text, Some(10))));
        assert!(narrows(&t(Text, Some(20)), &t(Text, Some(10))));
        assert!(!narrows(&t(Text, Some(10)), &t(Text, Some(20))));
        assert!(!narrows(&t(Text, Some(10)), &t(Text, None)));
        assert!(narrows(&t(Text, None), &t(Integer, None)));
        assert!(!narrows(&t(Integer, None), &t(Text, None)));
        assert!(narrows(&t(Integer, None), &t(Text, Some(5))));
        assert!(!narrows(&t(Integer, None), &t(Decimal, None)));
        assert!(narrows(&t(Timestamp, None), &t(Date, None)));
        let d = |p, s| ty("x", Decimal, None, Some(p), Some(s));
        assert!(narrows(&d(10, 2), &d(10, 4)), "fewer integer digits");
        assert!(narrows(&d(10, 4), &d(10, 2)), "fewer decimals");
        assert!(!narrows(&d(10, 2), &d(12, 2)));
    }

    #[test]
    fn a_table_renamed_behind_a_view_under_its_old_name_is_a_note() {
        let renamed = |definition: &str, materialized: bool| {
            let mut head: Vec<Object> = base_objects()
                .into_iter()
                .map(|mut o| {
                    if o.parent.as_deref() == Some("t") {
                        o.parent = Some("u".into());
                    } else if o.name == "t" {
                        o.name = "u".into();
                    }
                    o
                })
                .collect();
            head.push(top(
                "t",
                Detail::View {
                    definition: definition.into(),
                    materialized,
                },
            ));
            head
        };
        let mg101 = |head: Vec<Object>| {
            let (b, h) = (snap(base_objects()), snap(head));
            classify(&diff(&b, &h))
                .into_iter()
                .filter(|f| f.rule == "MG101")
                .map(|f| f.severity)
                .collect::<Vec<_>>()
        };
        // PostgreSQL 19's rendering, then 15's.
        for def in [
            " SELECT id,\n    a\n   FROM u;",
            " SELECT u.id,\n    u.a\n   FROM main.u;",
        ] {
            assert_eq!(mg101(renamed(def, false)), [Severity::Note], "{def}");
        }
        for (def, materialized) in [
            (" SELECT id,\n    a AS b\n   FROM u;", false),
            (" SELECT id,\n    a\n   FROM u\n  WHERE id > 0;", false),
            (" SELECT id\n   FROM u;", false),
            (" SELECT id,\n    a\n   FROM u;", true),
            // SQLite keeps the statement, and cannot write through a view.
            ("CREATE VIEW t AS SELECT id, a FROM u", false),
        ] {
            assert_eq!(
                mg101(renamed(def, materialized)),
                [Severity::Error],
                "{def}"
            );
        }
        // The new table's columns differ: not the same table under a new name.
        let mut head = renamed(" SELECT id,\n    a\n   FROM u;", false);
        for o in &mut head {
            if let (Some("u"), Detail::Column(c)) = (o.parent.as_deref(), &mut o.detail)
                && o.name == "a"
            {
                c.nullable = false;
            }
        }
        assert_eq!(mg101(head), [Severity::Error]);
    }

    #[test]
    fn a_unique_key_the_base_already_enforced_is_a_note() {
        let base = with(base_objects(), on_t("t_a_idx", index(true, &["a"])));
        let unique = |cols: &[&str]| {
            on_t(
                "t_a_key",
                Detail::Unique {
                    columns: cols.iter().map(|c| (*c).into()).collect(),
                    nulls_not_distinct: false,
                },
            )
        };
        let found = |head: Vec<Object>| {
            let (b, h) = (snap(base.clone()), snap(head));
            classify(&diff(&b, &h))
                .into_iter()
                .map(|f| (f.rule, f.severity))
                .collect::<Vec<_>>()
        };
        let swapped = |o: Object| with(without(base.clone(), Kind::Index, "t_a_idx"), o);
        // ADD CONSTRAINT ... UNIQUE USING INDEX: the index becomes the constraint's, rows and app already obey it.
        assert_eq!(
            found(swapped(unique(&["a"]))),
            [("MG302", Severity::Note), ("MG402", Severity::Note)]
        );
        // Unique on (a) makes (a, id) unique too.
        assert_eq!(
            found(swapped(unique(&["a", "id"]))),
            [("MG302", Severity::Note), ("MG402", Severity::Note)]
        );
        // Narrower than what was enforced: (id) alone may repeat.
        let base_wide = with(base_objects(), on_t("t_a_idx", index(true, &["a", "id"])));
        let (b, h) = (
            snap(base_wide.clone()),
            snap(with(
                without(base_wide, Kind::Index, "t_a_idx"),
                unique(&["id"]),
            )),
        );
        assert!(
            classify(&diff(&b, &h))
                .iter()
                .any(|f| f.rule == "MG302" && f.severity == Severity::Error)
        );
        // A partial index left rows outside its WHERE unchecked.
        let partial = with(
            base_objects(),
            on_t(
                "t_a_idx",
                Detail::Index(Index {
                    predicate: Some("id > 0".into()),
                    ..match index(true, &["a"]) {
                        Detail::Index(i) => i,
                        _ => unreachable!(),
                    }
                }),
            ),
        );
        let (b, h) = (
            snap(partial.clone()),
            snap(with(
                without(partial, Kind::Index, "t_a_idx"),
                unique(&["a"]),
            )),
        );
        assert!(
            classify(&diff(&b, &h))
                .iter()
                .any(|f| f.rule == "MG302" && f.severity == Severity::Error)
        );
        // A partial unique index replaced by ones that check only rows it checked, on more columns: a note. One whose
        // WHERE lets in rows the old one skipped stays an error.
        let partial_on = |name: &str, cols: &[&str], predicate: &str| {
            on_t(
                name,
                Detail::Index(Index {
                    predicate: Some(predicate.into()),
                    ..match index(true, cols) {
                        Detail::Index(i) => i,
                        _ => unreachable!(),
                    }
                }),
            )
        };
        let old = partial_on("t_a_idx", &["a"], "(id > 0)");
        for (predicate, want) in [
            ("((id > 0) AND ((b)::text = ''::text))", Severity::Note),
            ("(((b)::text <> ''::text) AND (id > 0))", Severity::Note),
            ("(id > 0)", Severity::Note),
            ("((b)::text = ''::text)", Severity::Error),
            ("((id > 0) OR ((b)::text = ''::text))", Severity::Error),
            ("(ID > 0)", Severity::Error),
        ] {
            let base = with(base_objects(), old.clone());
            let head = with(
                without(base.clone(), Kind::Index, "t_a_idx"),
                partial_on("t_a_id_idx", &["a", "id"], predicate),
            );
            let got: Vec<_> = classify(&diff(&snap(base), &snap(head)))
                .into_iter()
                .filter(|f| f.rule == "MG302")
                .map(|f| f.severity)
                .collect();
            assert_eq!(got, [want], "{predicate}");
        }
    }

    #[test]
    fn a_constraint_on_a_column_the_change_adds_empty_is_a_note() {
        let base = with(base_objects(), on_t("t_a", index(false, &["a"])));
        let fk_on = |col: &str| {
            on_t(
                &format!("t_{col}_fkey"),
                Detail::ForeignKey(ForeignKey {
                    columns: vec![col.into()],
                    ..match fk("CASCADE") {
                        Detail::ForeignKey(f) => f,
                        _ => unreachable!(),
                    }
                }),
            )
        };
        let found = |head: Vec<Object>| {
            let (b, h) = (snap(base.clone()), snap(head));
            classify(&diff(&b, &h))
                .into_iter()
                .map(|f| (f.rule, f.severity))
                .collect::<Vec<_>>()
        };
        // A new, empty column: no existing row holds a value, no old code writes it.
        let mut head = with(base.clone(), column("owner", 2, text(), true, None));
        head.push(fk_on("owner"));
        head.push(on_t(
            "t_owner_key",
            Detail::Unique {
                columns: vec!["owner".into()],
                nulls_not_distinct: false,
            },
        ));
        head.push(on_t("t_owner_idx", index(true, &["owner"])));
        assert_eq!(
            found(head),
            [
                ("MG210", Severity::Note),
                ("MG302", Severity::Note),
                ("MG303", Severity::Note),
                ("MG302", Severity::Note)
            ]
        );
        // A new column with a default fills every existing row with one value: UNIQUE or the reference can fail.
        let mut head = with(base.clone(), column("owner", 2, text(), true, Some("'x'")));
        head.push(fk_on("owner"));
        assert_eq!(
            found(head),
            [("MG210", Severity::Note), ("MG303", Severity::Error)]
        );
        // An existing column stays an error.
        assert_eq!(
            found(with(base.clone(), fk_on("a"))),
            [("MG303", Severity::Error)]
        );
        // A UNIQUE over an existing column and a new, empty one: every row holds NULL in the new one, so none collide.
        let mut head = with(base.clone(), column("owner", 2, text(), true, None));
        head.push(on_t("t_a_owner_idx", index(true, &["a", "owner"])));
        assert_eq!(
            found(head),
            [("MG210", Severity::Note), ("MG302", Severity::Note)]
        );
        // A foreign key over the same pair: MATCH SIMPLE (the default) skips a key with a NULL in it, MATCH FULL
        // rejects one, so it stays an error there.
        for (full, severity) in [(false, Severity::Note), (true, Severity::Error)] {
            let mut head = with(base.clone(), column("owner", 2, text(), true, None));
            let mut pair = fk_on("owner");
            if let Detail::ForeignKey(f) = &mut pair.detail {
                f.columns = vec!["a".into(), "owner".into()];
                f.match_full = full;
            }
            head.push(pair);
            assert_eq!(
                found(head),
                [("MG210", Severity::Note), ("MG303", severity)],
                "MATCH FULL {full}"
            );
        }
        // The same for a UNIQUE constraint declared NULLS NOT DISTINCT.
        let mut head = with(base.clone(), column("owner", 2, text(), true, None));
        head.push(on_t(
            "t_owner_key",
            Detail::Unique {
                columns: vec!["owner".into()],
                nulls_not_distinct: true,
            },
        ));
        assert_eq!(
            found(head),
            [("MG210", Severity::Note), ("MG302", Severity::Error)]
        );
        // With NULLS NOT DISTINCT two NULLs collide: a UNIQUE on a new, empty column stays an error.
        let mut head = with(base.clone(), column("owner", 2, text(), true, None));
        let mut strict = on_t("t_owner_idx", index(true, &["owner"]));
        if let Detail::Index(i) = &mut strict.detail {
            i.nulls_not_distinct = true;
        }
        head.push(strict);
        assert_eq!(
            found(head),
            [("MG210", Severity::Note), ("MG302", Severity::Error)]
        );
    }

    #[test]
    fn a_column_change_raises_only_its_own_rule() {
        let mut collated = column("a", 1, text(), true, Some("'x'"));
        if let Detail::Column(c) = &mut collated.detail {
            c.collation = Some("NOCASE".into());
        }
        assert_eq!(
            rules_between(base_objects(), with(base_objects(), collated)),
            ["MG206"]
        );
    }

    #[test]
    fn an_object_named_like_a_table_does_not_hide_that_tables_changes() {
        // MySQL names indexes per table, so an index may share another table's name.
        let mut base = base_objects();
        base.extend([
            top(
                "u",
                Detail::Table {
                    strict: false,
                    without_rowid: false,
                    unlogged: false,
                },
            ),
            Object {
                parent: Some("u".into()),
                ..column("x", 0, text(), true, None)
            },
        ]);
        let mut head = without(base.clone(), Kind::Column, "x");
        head.push(on_t("u", index(false, &["a"])));
        assert_eq!(rules_between(base, head), ["MG201"]);
    }

    #[test]
    fn messages_name_what_changed() {
        let b = snap(base_objects());
        let dropped = classify(&diff(&b, &snap(without(base_objects(), Kind::Column, "a"))));
        assert_eq!(dropped[0].message, "column dropped");
        let unvalidated = on_t(
            "t_check",
            Detail::Check {
                expression: "a <> ''".into(),
                validated: false,
            },
        );
        let validated = on_t(
            "t_check",
            Detail::Check {
                expression: "a <> ''".into(),
                validated: true,
            },
        );
        let f = classify(&diff(
            &snap(with(base_objects(), unvalidated)),
            &snap(with(base_objects(), validated)),
        ));
        assert_eq!(f[0].message, "CHECK now validated");
    }

    #[test]
    fn a_drop_and_an_identical_add_in_place_say_they_may_be_a_rename() {
        let b = snap(base_objects());
        let renamed = with(
            without(base_objects(), Kind::Column, "a"),
            column("b", 1, text(), true, Some("'x'")),
        );
        let f = classify(&diff(&b, &snap(renamed)));
        let by_rule = |r: &str| f.iter().find(|f| f.rule == r).map(|f| f.message.clone());
        assert_eq!(
            by_rule("MG201").as_deref(),
            Some(
                "column dropped; or renamed to b: the running app still uses the old name either way"
            )
        );
        assert!(
            f.iter()
                .filter(|f| f.object == "main.t.b")
                .all(|f| f.message.ends_with("; or the renamed a")),
            "{f:?}"
        );
        let retyped = with(
            without(base_objects(), Kind::Column, "a"),
            column(
                "b",
                1,
                ty("INTEGER", TypeFamily::Integer, None, None, None),
                true,
                None,
            ),
        );
        let f = classify(&diff(&b, &snap(retyped)));
        assert!(f.iter().all(|f| !f.message.contains("renamed")), "{f:?}");
    }

    #[test]
    fn severities_follow_the_axes() {
        let b = snap(base_objects());
        let h = snap(without(base_objects(), Kind::Column, "a"));
        let f = &classify(&diff(&b, &h))[0];
        assert_eq!(
            (f.rule, f.severity, f.object.as_str()),
            ("MG201", Severity::Error, "main.t.a")
        );
        let h = snap(with(base_objects(), column("c", 2, text(), true, None)));
        assert_eq!(classify(&diff(&b, &h))[0].severity, Severity::Note);
    }
}
