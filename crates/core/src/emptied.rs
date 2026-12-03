//! Statements in a migration that delete every row of a table: `DELETE` with no `WHERE`, and `TRUNCATE` (MG107). Read
//! from the migration's text, so the loss is seen even when the sandbox's database holds no rows in that table: MG105
//! counts rows, and an empty table loses none.

use std::collections::BTreeSet;

use crate::schema::{Kind, Snapshot};
use crate::{Finding, Severity};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Word(String),
    Name(String),
    Punct(char),
}

impl Tok {
    pub(crate) fn is(&self, kw: &str) -> bool {
        matches!(self, Tok::Word(w) if w.eq_ignore_ascii_case(kw))
    }

    fn name(&self) -> Option<&str> {
        match self {
            Tok::Word(w) | Tok::Name(w) => Some(w),
            Tok::Punct(_) => None,
        }
    }
}

/// Each table a statement in `sql` empties, as `(line, table as written)`. A table the same text creates before
/// emptying it is left out: it holds no rows from before. Quoted text, dollar-quoted bodies, and the bodies of
/// triggers and functions (`BEGIN ... END` in a `CREATE` statement) run later or never, so they do not count.
/// shortcut: a DELETE inside a PostgreSQL `DO $$ ... $$` block runs during the migration but is not read; read the
/// block's body when one is seen in practice.
pub fn emptied_tables(sql: &str) -> Vec<(u32, String)> {
    // Read as PostgreSQL nests block comments and as SQLite does not: a table either finds emptied counts.
    let mut out = emptied_as(sql, true);
    for found in emptied_as(sql, false) {
        if !out.contains(&found) {
            out.push(found);
        }
    }
    out.sort_by_key(|(line, _)| *line);
    out
}

/// [`emptied_tables`], with block comments read nested or not.
fn emptied_as(sql: &str, nested: bool) -> Vec<(u32, String)> {
    let mut created: Vec<String> = Vec::new();
    let mut out = Vec::new();
    // A DO block's body runs with the migration, so its statements are read in place.
    for statement in statements(&lex_with(sql, true, nested)) {
        // EXPLAIN ANALYZE runs the statement it explains, and a DO block's first statement follows its BEGIN: read
        // from the statement itself.
        let statement = match statement.first() {
            Some((_, t, _)) if t.is("EXPLAIN") || t.is("DO") => {
                let from = statement
                    .iter()
                    .position(|(_, t, _)| t.is("DELETE") || t.is("WITH") || t.is("TRUNCATE"))
                    .unwrap_or(statement.len());
                statement[from..].to_vec()
            }
            _ => statement,
        };
        let words: Vec<&Tok> = statement.iter().map(|(_, t, _)| t).collect();
        let at = |i: usize| words.get(i).copied();
        let depth = |i: usize| statement.get(i).map_or(0, |(_, _, d)| *d);
        if at(0).is_some_and(|t| t.is("CREATE")) {
            created.extend(created_table(&words));
            continue;
        }
        // The name at `i` was created by this migration: compared as the database tells names apart (an unquoted
        // word in any case, a quoted name exact), while findings keep the name as written.
        let new = |i: usize| {
            exact_name_at(&words, i).is_some_and(|(key, _)| created.contains(&unqualified(&key)))
        };
        if at(0).is_some_and(|t| t.is("TRUNCATE")) {
            let mut i = 1;
            if at(i).is_some_and(|t| t.is("TABLE")) {
                i += 1;
            }
            loop {
                if at(i).is_some_and(|t| t.is("ONLY")) {
                    i += 1;
                }
                let Some((name, next)) = name_at(&words, i) else {
                    break;
                };
                if !new(i) {
                    out.push((statement[0].0, name));
                }
                i = next;
                if at(i) == Some(&Tok::Punct('*')) {
                    i += 1;
                }
                if at(i) != Some(&Tok::Punct(',')) {
                    break;
                }
                i += 1;
            }
            continue;
        }
        if !at(0).is_some_and(|t| t.is("DELETE") || t.is("WITH")) {
            continue;
        }
        // Each DELETE in the statement, at the top or inside a WITH clause; its WHERE is the one in its own group.
        for i in (0..words.len())
            .filter(|&i| words[i].is("DELETE") && at(i + 1).is_some_and(|t| t.is("FROM")))
        {
            let d = depth(i);
            let end = (i + 1..words.len())
                .find(|&j| depth(j) < d)
                .unwrap_or(words.len());
            let filtered = (i..end).any(|j| depth(j) == d && words[j].is("WHERE"));
            let from = if at(i + 2).is_some_and(|t| t.is("ONLY")) {
                i + 3
            } else {
                i + 2
            };
            if let Some((name, _)) = name_at(&words, from)
                && !filtered
                && !new(from)
            {
                out.push((statement[i].0, name));
            }
        }
    }
    out
}

/// The table a `CREATE` statement makes, as [`plain`] names it, when it is new. `IF NOT EXISTS` may meet a table that
/// is already there, rows and all: not a new one.
fn created_table(words: &[&Tok]) -> Option<String> {
    let at = |i: usize| words.get(i).copied();
    let mut i = 1;
    while at(i).is_some_and(|t| ["TEMP", "TEMPORARY", "UNLOGGED"].iter().any(|k| t.is(k))) {
        i += 1;
    }
    if at(i).is_some_and(|t| t.is("TABLE")) && !at(i + 1).is_some_and(|t| t.is("IF")) {
        exact_name_at(words, i + 1).map(|(name, _)| unqualified(&name))
    } else {
        None
    }
}

/// Whether a statement in `sql` sets the session's time zone (`SET [SESSION | LOCAL] TIME ZONE ...`, `SET timezone
/// ...`): what the server's default zone would decide, the migration decides itself.
pub fn sets_time_zone(sql: &str) -> bool {
    statements(&lex(sql)).iter().any(|s| {
        let words: Vec<&Tok> = s.iter().map(|(_, t, _)| t).collect();
        let mut i = 1;
        if words
            .get(i)
            .is_some_and(|t| t.is("SESSION") || t.is("LOCAL"))
        {
            i += 1;
        }
        words.first().is_some_and(|t| t.is("SET"))
            && (words.get(i).is_some_and(|t| t.is("TIMEZONE"))
                || words.get(i).is_some_and(|t| t.is("TIME"))
                    && words.get(i + 1).is_some_and(|t| t.is("ZONE")))
    })
}

/// The indexes and constraints `sql` drops by name (`DROP INDEX`, `ALTER TABLE ... DROP CONSTRAINT`), lower case and
/// without their schema, including those in a `DO` block. Whatever stands under such a name afterwards, the
/// migrations built themselves.
pub fn dropped_by_name(sql: &str) -> Vec<String> {
    let tokens = lex_with(sql, true, true);
    let words: Vec<&Tok> = tokens.iter().map(|(_, t)| t).collect();
    let at = |i: usize| words.get(i).copied();
    let mut out = Vec::new();
    for i in (0..words.len()).filter(|&i| {
        words[i].is("DROP") && at(i + 1).is_some_and(|t| t.is("INDEX") || t.is("CONSTRAINT"))
    }) {
        let mut j = i + 2;
        if at(j).is_some_and(|t| t.is("CONCURRENTLY")) {
            j += 1;
        }
        if at(j).is_some_and(|t| t.is("IF")) && at(j + 1).is_some_and(|t| t.is("EXISTS")) {
            j += 2;
        }
        while let Some((name, next)) = name_at(&words, j) {
            out.push(name.rsplit('.').next().unwrap_or_default().to_lowercase());
            if at(next) != Some(&Tok::Punct(',')) {
                break;
            }
            j = next + 1;
        }
    }
    out
}

/// Columns a top-level `UPDATE` with no `WHERE` and no `FROM` sets to one literal (a string, a number, `TRUE`,
/// `FALSE`, `NULL`, `DEFAULT`) in every row, as `(line, table as written, column)`: whatever each row held there is
/// gone. A value computed from the row (a backfill) keeps it. A table the same text creates first is left out.
/// shortcut: an UPDATE inside a `WITH` clause is not read; read it when one is seen in practice.
pub fn overwritten(sql: &str) -> Vec<(u32, String, String)> {
    let mut created: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for statement in statements(&lex(sql)) {
        let words: Vec<&Tok> = statement.iter().map(|(_, t, _)| t).collect();
        let at = |i: usize| words.get(i).copied();
        let top = |i: usize| statement.get(i).is_some_and(|(_, _, d)| *d == 0);
        if at(0).is_some_and(|t| t.is("CREATE")) {
            created.extend(created_table(&words));
            continue;
        }
        if !at(0).is_some_and(|t| t.is("UPDATE"))
            || (0..words.len()).any(|i| top(i) && (words[i].is("WHERE") || words[i].is("FROM")))
        {
            continue;
        }
        let first = if at(1).is_some_and(|t| t.is("ONLY")) {
            2
        } else {
            1
        };
        let Some((table, mut i)) = name_at(&words, first) else {
            continue;
        };
        if created.contains(&plain(&table)) {
            continue;
        }
        if at(i) == Some(&Tok::Punct('*')) {
            i += 1;
        }
        if at(i).is_some_and(|t| t.is("AS")) {
            i += 2;
        } else if at(i).is_some_and(|t| !t.is("SET")) {
            i += 1;
        }
        if !at(i).is_some_and(|t| t.is("SET")) {
            continue;
        }
        // Each `column = value` up to the next top-level comma, or RETURNING.
        let end = (i..words.len())
            .find(|&j| top(j) && words[j].is("RETURNING"))
            .unwrap_or(words.len());
        let mut j = i + 1;
        while j < end {
            let next = (j..end)
                .find(|&k| top(k) && words[k] == &Tok::Punct(','))
                .unwrap_or(end);
            let value = &words[(j + 2).min(next)..next];
            let literal = |t: &Tok| {
                ["TRUE", "FALSE", "NULL", "DEFAULT"].iter().any(|k| t.is(k))
                    || matches!(t, Tok::Word(w) if w.parse::<f64>().is_ok())
            };
            let is_literal = match value {
                [] => true,
                [v] => literal(v),
                [Tok::Punct('-'), v] => literal(v),
                _ => false,
            };
            if let (Some(column), Some(Tok::Punct('='))) = (at(j).and_then(Tok::name), at(j + 1))
                && is_literal
            {
                out.push((statement[0].0, table.clone(), column.to_string()));
            }
            j = next + 1;
        }
    }
    out
}

/// A possibly qualified name starting at `i` (`a`, `a.b`, `"A"."b"`), and the index after it.
fn name_at(words: &[&Tok], i: usize) -> Option<(String, usize)> {
    let mut parts = vec![words.get(i)?.name()?.to_string()];
    let mut j = i + 1;
    while words.get(j) == Some(&&Tok::Punct('.')) {
        parts.push(words.get(j + 1)?.name()?.to_string());
        j += 2;
    }
    Some((parts.join("."), j))
}

/// As [`name_at`], as the database tells names apart: an unquoted word lower-cased, a quoted name exact (PostgreSQL's
/// `"Users"` is not `users`). Stricter than [`plain`] where they differ.
fn exact_name_at(words: &[&Tok], i: usize) -> Option<(String, usize)> {
    let part = |t: &Tok| match t {
        Tok::Word(w) => Some(w.to_lowercase()),
        Tok::Name(n) => Some(n.clone()),
        Tok::Punct(_) => None,
    };
    let mut parts = vec![part(words.get(i)?)?];
    let mut j = i + 1;
    while words.get(j) == Some(&&Tok::Punct('.')) {
        parts.push(part(words.get(j + 1)?)?);
        j += 2;
    }
    Some((parts.join("."), j))
}

/// A name from [`exact_name_at`] without the default schema (`public`, SQLite's `main`), to compare with.
fn unqualified(name: &str) -> String {
    ["public.", "main."]
        .iter()
        .find_map(|schema| name.strip_prefix(schema))
        .unwrap_or(name)
        .to_string()
}

/// A table's name to compare with: lower case, without the default schema (`public`, SQLite's `main`).
fn plain(name: &str) -> String {
    let name = name.to_lowercase();
    ["public.", "main."]
        .iter()
        .find_map(|schema| name.strip_prefix(schema))
        .map_or_else(|| name.clone(), str::to_string)
}

/// Top-level statements, each token with its line and its parenthesis depth. In a `CREATE` statement a `BEGIN` opens
/// a body (a SQLite trigger, a SQL-standard function) whose `;`s do not end the statement; `CASE` and `BEGIN` nest
/// inside it and `END` closes one level.
pub(crate) fn statements(tokens: &[(u32, Tok)]) -> Vec<Vec<(u32, Tok, usize)>> {
    let (mut out, mut current) = (Vec::new(), Vec::new());
    let (mut depth, mut body) = (0usize, 0usize);
    for (line, t) in tokens {
        match t {
            Tok::Punct('(') => depth += 1,
            Tok::Punct(')') => depth = depth.saturating_sub(1),
            Tok::Punct(';') if depth == 0 && body == 0 => {
                out.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        // Only a trigger or a routine has a body: `AS begin` in a view is an alias.
        let creating = current
            .first()
            .is_some_and(|(_, f, _): &(u32, Tok, usize)| f.is("CREATE"))
            && current
                .iter()
                .take(8)
                .any(|(_, w, _)| w.is("TRIGGER") || w.is("FUNCTION") || w.is("PROCEDURE"));
        if creating && ((t.is("BEGIN") && (body > 0 || depth == 0)) || (body > 0 && t.is("CASE"))) {
            body += 1;
        } else if body > 0 && t.is("END") {
            body -= 1;
        }
        current.push((*line, t.clone(), depth));
    }
    out.push(current);
    out.retain(|s| !s.is_empty());
    out
}

/// The tables, indexes, sequences, views, types and triggers `sql` names, lower case and without the default schema;
/// `None` when it holds something migate cannot read whole: a function or procedure (its body is text, and a change
/// to one may matter to anything), or a statement it does not know (`DO`, `CALL`). Generous: a name it cannot place counts, so two files share an object at worst
/// more often than they do.
pub fn objects(sql: &str) -> Option<BTreeSet<String>> {
    // Words after which a name is an object.
    const BEFORE: [&str; 17] = [
        "TABLE",
        "INTO",
        "FROM",
        "JOIN",
        "REFERENCES",
        "SEQUENCE",
        "VIEW",
        "INDEX",
        "TRIGGER",
        "ON",
        "EXISTS",
        "ONLY",
        "CONCURRENTLY",
        "TYPE",
        "TRUNCATE",
        "FUNCTION",
        "PROCEDURE",
    ];
    // Words that are no object's name where one could follow.
    const NOT_NAMES: [&str; 18] = [
        "IF",
        "NOT",
        "EXISTS",
        "ONLY",
        "CONCURRENTLY",
        "DELETE",
        "UPDATE",
        "CONFLICT",
        "CASCADE",
        "RESTRICT",
        "COLUMN",
        "CONSTRAINT",
        "TABLE",
        "INDEX",
        "SEQUENCE",
        "VIEW",
        "LATERAL",
        "SELECT",
    ];
    const KNOWN: [&str; 21] = [
        "CREATE", "ALTER", "DROP", "INSERT", "UPDATE", "DELETE", "COMMENT", "SELECT", "TRUNCATE",
        "BEGIN", "COMMIT", "START", "END", "SET", "RESET", "GRANT", "REVOKE", "ANALYZE", "VACUUM",
        "REINDEX", "WITH",
    ];
    let mut out = BTreeSet::new();
    for statement in statements(&lex_with(sql, false, true)) {
        let words: Vec<&Tok> = statement.iter().map(|(_, t, _)| t).collect();
        // A routine's body is text; a trigger only names the routine it runs (EXECUTE FUNCTION f), which counts.
        let routine = (0..words.len()).any(|i| {
            (words[i].is("FUNCTION") || words[i].is("PROCEDURE"))
                && (i == 0 || !words[i - 1].is("EXECUTE"))
        });
        if routine
            || !words[0]
                .name()
                .is_some_and(|w| KNOWN.iter().any(|k| w.eq_ignore_ascii_case(k)))
        {
            return None;
        }
        for i in 0..words.len() {
            let after = i == 0 && words[0].is("UPDATE")
                || BEFORE.iter().any(|k| words[i].is(k))
                || words[i].is("COLUMN") && i > 0 && words[i - 1].is("ON");
            let Some((name, _)) = after.then(|| name_at(&words, i + 1)).flatten() else {
                continue;
            };
            if NOT_NAMES.iter().any(|k| name.eq_ignore_ascii_case(k)) {
                continue;
            }
            // `COMMENT ON COLUMN t.c` names the table; elsewhere a dotted name is schema and object.
            let name = if words[i].is("COLUMN") {
                name.rsplit_once('.')
                    .map_or(name.as_str(), |(t, _)| t)
                    .to_string()
            } else {
                name
            };
            out.insert(plain(&name));
        }
    }
    // Strings are not tokens: a sequence or relation named in one (nextval('s'), 'name'::regclass) is read off the text.
    let lower = sql.to_lowercase();
    for call in ["nextval('", "setval('", "currval('"] {
        for (at, _) in lower.match_indices(call) {
            let rest = &lower[at + call.len()..];
            out.insert(plain(&rest[..rest.find('\'').unwrap_or(rest.len())]));
        }
    }
    for (at, _) in lower.match_indices("'::regclass") {
        let start = lower[..at].rfind('\'').map_or(at, |s| s + 1);
        out.insert(plain(&lower[start..at]));
    }
    Some(out)
}

/// Words, quoted names and punctuation with their line; comments, strings and dollar-quoted text are dropped.
pub(crate) fn lex(sql: &str) -> Vec<(u32, Tok)> {
    lex_with(sql, false, true)
}

/// As [`lex`], and with `do_bodies` the body of each `DO $$ ... $$` block is read in place: it runs during the
/// migration, where a function's body runs later or never.
fn lex_with(sql: &str, do_bodies: bool, nested: bool) -> Vec<(u32, Tok)> {
    let c: Vec<char> = sql.chars().collect();
    let (mut i, mut line, mut out) = (0usize, 1u32, Vec::new());
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    // Moves `i` to `end`, counting the lines passed.
    let skip = |i: &mut usize, line: &mut u32, end: usize| {
        let end = end.min(c.len());
        *line += u32::try_from(c[*i..end].iter().filter(|&&ch| ch == '\n').count()).unwrap_or(0);
        *i = end;
    };
    while i < c.len() {
        let ch = c[i];
        let starts_token = i == 0 || !ident(c[i - 1]);
        if ch == '-' && c.get(i + 1) == Some(&'-') {
            let end = (i..c.len()).find(|&j| c[j] == '\n').unwrap_or(c.len());
            skip(&mut i, &mut line, end);
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            // PostgreSQL nests block comments; SQLite ends one at the first */.
            let (mut j, mut nest) = (i + 2, 1);
            while j < c.len() && nest > 0 {
                if nested && c[j] == '/' && c.get(j + 1) == Some(&'*') {
                    nest += 1;
                    j += 1;
                } else if c[j] == '*' && c.get(j + 1) == Some(&'/') {
                    nest -= 1;
                    j += 1;
                }
                j += 1;
            }
            skip(&mut i, &mut line, j);
        } else if ch == '\'' {
            // E'...' takes backslash escapes; the E was read as a word just before.
            let escapes = matches!(out.last(), Some((_, Tok::Word(w))) if w.eq_ignore_ascii_case("E"))
                && i > 0
                && matches!(c[i - 1], 'E' | 'e');
            if escapes {
                out.pop();
            }
            let mut j = i + 1;
            while j < c.len() {
                if (escapes && c[j] == '\\') || (c[j] == '\'' && c.get(j + 1) == Some(&'\'')) {
                    j += 2;
                } else if c[j] == '\'' {
                    break;
                } else {
                    j += 1;
                }
            }
            skip(&mut i, &mut line, j + 1);
        } else if ch == '[' {
            // SQLite's [bracketed] name.
            let j = (i + 1..c.len()).find(|&j| c[j] == ']').unwrap_or(c.len());
            out.push((line, Tok::Name(c[i + 1..j].iter().collect())));
            skip(&mut i, &mut line, j + 1);
        } else if ch == '"' || ch == '`' {
            let mut j = i + 1;
            let mut s = String::new();
            while j < c.len() {
                if c[j] == ch && c.get(j + 1) == Some(&ch) {
                    s.push(ch);
                    j += 2;
                } else if c[j] == ch {
                    break;
                } else {
                    s.push(c[j]);
                    j += 1;
                }
            }
            let at = line;
            skip(&mut i, &mut line, j + 1);
            out.push((at, Tok::Name(s)));
        } else if ch == '$'
            && starts_token
            && let Some(tag_end) = dollar_tag(&c, i)
        {
            let tag: String = c[i..=tag_end].iter().collect();
            let body = tag_end + 1;
            let end = (body..c.len())
                .find(|&j| c[j..].starts_with(&tag.chars().collect::<Vec<_>>()))
                .unwrap_or(c.len());
            if do_bodies && matches!(out.last(), Some((_, t)) if t.is("DO")) {
                let text: String = c[body..end].iter().collect();
                out.extend(
                    lex_with(&text, true, nested)
                        .into_iter()
                        .map(|(l, t)| (line + l - 1, t)),
                );
            }
            skip(&mut i, &mut line, end + tag.chars().count());
        } else if ident(ch) {
            let start = i;
            while i < c.len() && ident(c[i]) {
                i += 1;
            }
            out.push((line, Tok::Word(c[start..i].iter().collect())));
        } else {
            if ch == '\n' {
                line += 1;
            } else if !ch.is_whitespace() && ch != '\u{feff}' {
                out.push((line, Tok::Punct(ch)));
            }
            i += 1;
        }
    }
    out
}

/// The index of the closing `$` of a dollar-quote tag opening at `i` (`$$`, `$body$`); `None` for `$1` and the like.
fn dollar_tag(c: &[char], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < c.len() && (c[j].is_alphanumeric() || c[j] == '_') {
        if j == i + 1 && c[j].is_ascii_digit() {
            return None;
        }
        j += 1;
    }
    (c.get(j) == Some(&'$')).then_some(j)
}

/// MG107 for each table a statement in the change's SQL migrations (`added`: path and text) empties, except a table
/// `host` names (the migration tool's own bookkeeping).
pub fn deleted_all(added: &[(String, String)], host: impl Fn(&str) -> bool) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (path, text) in added.iter().filter(|(p, _)| p.ends_with(".sql")) {
        for (line, table) in emptied_tables(text).into_iter().filter(|(_, t)| !host(t)) {
            findings.push(
                Finding::new(
                    "MG107",
                    Severity::Error,
                    table,
                    "every row deleted (a DELETE without WHERE, or a TRUNCATE): production loses them, whatever the \
                     sandbox's database held",
                )
                .at(path.clone(), line),
            );
        }
    }
    findings
}

/// MG107 for each column a statement in the change's SQL migrations sets to one literal in every row, where `before`
/// (the base version's schema) has the column: filling a column the change adds is a backfill.
pub fn replaced_all(added: &[(String, String)], before: &Snapshot) -> Vec<Finding> {
    let at_base = |table: &str, column: &str| {
        let (ns, name) = table
            .rsplit_once('.')
            .map_or((None, table), |(n, t)| (Some(n), t));
        before.objects().iter().any(|o| {
            o.kind() == Kind::Column
                && o.name.eq_ignore_ascii_case(column)
                && o.parent
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(name))
                && ns.is_none_or(|n| o.namespace.eq_ignore_ascii_case(n))
        })
    };
    let mut findings = Vec::new();
    for (path, text) in added.iter().filter(|(p, _)| p.ends_with(".sql")) {
        for (line, table, column) in overwritten(text) {
            if at_base(&table, &column) {
                findings.push(
                    Finding::new(
                        "MG107",
                        Severity::Error,
                        format!("{table}.{column}"),
                        "every row's value replaced by one literal (an UPDATE without WHERE): production loses \
                         what each row held",
                    )
                    .at(path.clone(), line),
                );
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::{
        deleted_all, dropped_by_name, emptied_tables, objects, overwritten, replaced_all,
        sets_time_zone,
    };
    use crate::schema::{Column, DataType, Detail, Kind, Object, Snapshot, TypeFamily};

    #[test]
    fn the_objects_a_migration_names_or_none_when_it_cannot_be_read_whole() {
        let names = |sql: &str| objects(sql).map(|o| o.into_iter().collect::<Vec<_>>());
        assert_eq!(
            names(
                "CREATE TABLE IF NOT EXISTS public.posts (id int, user_id int REFERENCES users(id) ON DELETE CASCADE);\n\
                 CREATE UNIQUE INDEX CONCURRENTLY posts_user ON posts (user_id);\n\
                 ALTER TABLE ONLY \"Events\" ADD COLUMN at bigint;\n\
                 COMMENT ON COLUMN threads.latest IS 'x';\n\
                 SELECT nextval('posts_seq'); UPDATE rooms SET a = 1; INSERT INTO log (a) VALUES (1)\n\
                 ON CONFLICT DO NOTHING; DELETE FROM old WHERE a; DROP TABLE IF EXISTS gone;"
            ),
            Some(
                [
                    "events",
                    "gone",
                    "log",
                    "old",
                    "posts",
                    "posts_seq",
                    "posts_user",
                    "rooms",
                    "threads",
                    "users"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        assert_eq!(
            names(
                "CREATE TRIGGER t_audit AFTER INSERT ON users FOR EACH ROW EXECUTE FUNCTION audit();"
            ),
            Some(["audit", "t_audit", "users"].map(String::from).to_vec())
        );
        // A body is text it does not read, and a statement it does not know may touch anything.
        for sql in [
            "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 $$ LANGUAGE sql;",
            "DO $$ BEGIN EXECUTE 'DROP TABLE users'; END $$;",
            "CALL cleanup();",
            "DROP FUNCTION IF EXISTS f();",
        ] {
            assert_eq!(objects(sql), None, "{sql}");
        }
    }

    fn found(sql: &str) -> Vec<(u32, String)> {
        emptied_tables(sql)
    }

    #[test]
    fn a_delete_without_where_and_a_truncate_empty_their_tables() {
        assert_eq!(
            found("ALTER TABLE t ADD c int;\n\ndelete from public.prediction_schema_snapshots;\n"),
            [(3, "public.prediction_schema_snapshots".to_string())]
        );
        assert_eq!(
            found("TRUNCATE TABLE ONLY a, \"B\" * CASCADE;"),
            [(1, "a".to_string()), (1, "B".to_string())]
        );
        assert_eq!(
            found("WITH gone AS (SELECT 1) DELETE FROM t RETURNING *;"),
            [(1, "t".to_string())]
        );
    }

    #[test]
    fn mg107_names_the_file_and_line_and_skips_the_tools_own_tables() {
        let added = vec![
            (
                "migrations/0002.sql".to_string(),
                "select 1;\ndelete from users;\ntruncate d1_migrations;".to_string(),
            ),
            (
                "migrations/0003.ts".to_string(),
                "delete from users;".to_string(),
            ),
        ];
        let f = deleted_all(&added, |t| t == "d1_migrations");
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].rule, f[0].object.as_str()), ("MG107", "users"));
        assert_eq!(f[0].at, Some(("migrations/0002.sql".to_string(), 2)));
    }

    #[test]
    fn a_literal_set_in_every_row_counts_only_for_a_column_the_base_had() {
        let column = |name: &str| Object {
            namespace: "public".into(),
            name: name.into(),
            parent: Some("users".into()),
            detail: Detail::Column(Column {
                ordinal: 0,
                data_type: DataType {
                    raw: "text".into(),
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
        };
        let before = Snapshot::new(
            "test",
            None,
            [Kind::Column].into_iter().collect(),
            vec![column("email")],
        )
        .unwrap();
        let added = vec![(
            "migrations/0002.sql".to_string(),
            "update users set email = 'x';\nupdate users set nickname = 'y';".to_string(),
        )];
        let f: Vec<String> = replaced_all(&added, &before)
            .into_iter()
            .map(|f| f.object)
            .collect();
        assert_eq!(f, ["users.email"]);
    }

    #[test]
    fn a_set_time_zone_statement_is_seen() {
        for sql in [
            "set time zone 'UTC';\nalter table t alter column c type timestamptz;",
            "SET SESSION TIME ZONE 'UTC';",
            "set local timezone = 'UTC';",
            "SET TimeZone TO 'UTC';",
        ] {
            assert!(sets_time_zone(sql), "{sql}");
        }
        for sql in [
            "-- set time zone 'UTC';\nselect 1;",
            "select 'set time zone';",
            "set search_path = public;",
            "create function f() returns void language sql as $$ set time zone 'UTC' $$;",
        ] {
            assert!(!sets_time_zone(sql), "{sql}");
        }
    }

    #[test]
    fn indexes_and_constraints_dropped_by_name_are_read_in_do_blocks_too() {
        let sql = "DROP INDEX CONCURRENTLY IF EXISTS public.Idx_A, idx_b;\n\
            alter table t drop constraint t_pkey;\n\
            DO $$\nBEGIN\n  IF true THEN\n    DROP INDEX IF EXISTS idx_c;\n  END IF;\nEND $$;\n\
            -- DROP INDEX idx_comment;\n\
            select 'drop index idx_string';\n\
            create function f() returns void language sql as $$ drop index idx_later $$;\n\
            DO $outer$ BEGIN EXECUTE $q$ drop index idx_dynamic $q$; END $outer$;";
        assert_eq!(dropped_by_name(sql), ["idx_a", "idx_b", "t_pkey", "idx_c"]);
    }

    #[test]
    fn an_update_setting_every_row_to_one_literal_overwrites_its_columns() {
        let cols = |sql| overwritten(sql);
        assert_eq!(
            cols("SELECT 1;\nUPDATE public.users SET name = 'x', n = 0, flag = TRUE, gone = NULL;"),
            [
                (2, "public.users".to_string(), "name".to_string()),
                (2, "public.users".to_string(), "n".to_string()),
                (2, "public.users".to_string(), "flag".to_string()),
                (2, "public.users".to_string(), "gone".to_string()),
            ]
        );
        // Values computed per row (a backfill), a WHERE, a FROM, and a table created in the same text keep data.
        for sql in [
            "UPDATE users SET name_lower = lower(name);",
            "UPDATE users SET copy = name;",
            "UPDATE users SET name = 'x' WHERE id = 1;",
            "UPDATE users SET name = 'x' FROM u WHERE u.id = users.id;",
            "UPDATE users SET (a, b) = (1, 2) WHERE id = 1;",
            "CREATE TABLE users (name text);\nUPDATE users SET name = 'x';",
            "-- UPDATE users SET name = 'x';\nSELECT 'UPDATE users SET name = 1;';",
        ] {
            assert!(cols(sql).is_empty(), "{sql}: {:?}", cols(sql));
        }
    }

    #[test]
    fn a_filtered_delete_or_one_in_text_that_does_not_run_is_not_counted() {
        assert!(found("DELETE FROM t WHERE id IN (SELECT id FROM u);").is_empty());
        assert!(found("DELETE FROM t USING u WHERE t.id = u.id;").is_empty());
        assert!(found("-- DELETE FROM t;\n/* TRUNCATE t; /* nested */ */ SELECT 1;").is_empty());
        assert!(
            found("INSERT INTO log VALUES ('DELETE FROM t;', E'it\\'s; DELETE FROM t');")
                .is_empty()
        );
        assert!(
            found(
                "CREATE FUNCTION f() RETURNS void AS $body$ SELECT 1; DELETE FROM t; $body$ LANGUAGE sql;\n\
             CREATE FUNCTION g() RETURNS int AS $$ SELECT $1 $$ LANGUAGE sql;"
            )
            .is_empty()
        );
        assert!(found(
            "CREATE TRIGGER tr AFTER INSERT ON a BEGIN\n  SELECT CASE WHEN 1 THEN 2 END;\n  DELETE FROM b;\nEND;\nSELECT 1;"
        )
        .is_empty());
        assert!(found("SELECT a[1] FROM t;").is_empty());
    }

    #[test]
    fn the_line_reported_is_the_statement_s_own_after_text_spanning_lines() {
        // Comments, strings, quoted names and dollar-quoted bodies that span lines are counted, and only once.
        let sql = "-- one\n/* two\nthree */ SELECT 'four\nfive' AS \"six\nseven\";\nSELECT $b$ eight\nnine $b$;\nDELETE FROM t;";
        assert_eq!(found(sql), [(8, "t".to_string())]);
        assert_eq!(found("\n\n  TRUNCATE a;"), [(3, "a".to_string())]);
        assert_eq!(
            found("SELECT 1;\nWITH g AS (\n  DELETE FROM t RETURNING *\n) SELECT 1;"),
            [(3, "t".to_string())]
        );
    }

    #[test]
    fn the_lexer_ends_comments_strings_and_quotes_where_the_database_does() {
        // PostgreSQL ends a nested comment at its own close, SQLite at the first: what either finds counts.
        assert_eq!(
            found("/* a /* b */ DELETE FROM x; */ DELETE FROM y;"),
            [(1, "y".to_string()), (1, "x".to_string())]
        );
        // Without E, a backslash is an ordinary character: the string ends at the next quote.
        assert_eq!(
            found("SELECT 'a\\'; DELETE FROM t;"),
            [(1, "t".to_string())]
        );
        // With e (any case), it escapes the quote, so the DELETE is inside the string.
        assert!(found("SELECT e'a\\'; DELETE FROM t;';").is_empty());
        // A word merely ending in E is not the E prefix.
        assert_eq!(
            found("SELECT CASE WHEN 1 THEN 'x\\' END; DELETE FROM t;"),
            [(1, "t".to_string())]
        );
        // A doubled quote inside a quoted name or a string stays inside it.
        assert_eq!(
            found("DELETE FROM \"we\"\"ird\";"),
            [(1, "we\"ird".to_string())]
        );
        assert!(found("SELECT 'it''s; DELETE FROM t;';").is_empty());
        assert_eq!(found("DELETE FROM `t`;"), [(1, "t".to_string())]);
        // A dollar tag may hold digits after its first character; `$1` is a parameter, not a quote.
        assert!(found("SELECT $a1$ x; DELETE FROM t; $a1$;").is_empty());
        assert_eq!(found("SELECT $1; DELETE FROM t;"), [(1, "t".to_string())]);
        assert!(found("SELECT $$ x; DELETE FROM t; $$;").is_empty());
        // A minus sign is not a comment, and E with a space before the quote is a word, not the E prefix.
        assert_eq!(
            found("SELECT 1 - 2; DELETE FROM t;"),
            [(1, "t".to_string())]
        );
        assert_eq!(
            found("SELECT E 'x\\'; DELETE FROM t;"),
            [(1, "t".to_string())]
        );
        // Text left open at the end, or no final semicolon: no crash, and the last statement is still read.
        for open in [
            "SELECT 'abc",
            "DELETE FROM \"abc",
            "/* never closed",
            "SELECT $q$ open",
        ] {
            let _ = found(open);
        }
        assert_eq!(
            found("ALTER TABLE t ADD c int;\nDELETE FROM t"),
            [(2, "t".to_string())]
        );
        // A word may hold a dollar sign: it does not open a quote.
        assert_eq!(found("SELECT a$b; DELETE FROM t;"), [(1, "t".to_string())]);
    }

    #[test]
    fn begin_case_and_end_open_a_body_only_inside_a_create() {
        // A transaction's BEGIN and END are statements of their own.
        assert_eq!(
            found("BEGIN;\nDELETE FROM t;\nEND;"),
            [(2, "t".to_string())]
        );
        // CASE ... END in a view is an expression, not a body: the next statement is read.
        assert_eq!(
            found("CREATE VIEW v AS SELECT CASE WHEN a THEN 1 END FROM x;\nDELETE FROM t;"),
            [(2, "t".to_string())]
        );
        // A trigger body with a CASE ... END inside ends at its own END.
        assert_eq!(
            found(
                "CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT CASE WHEN 1 THEN 2 END; DELETE FROM b; END;\nTRUNCATE c;"
            ),
            [(2, "c".to_string())]
        );
    }

    #[test]
    fn names_and_keywords_around_the_table() {
        assert!(found("CREATE TEMP TABLE t (a int);\nDELETE FROM t;").is_empty());
        assert!(found("CREATE TEMPORARY UNLOGGED TABLE t (a int);\nDELETE FROM t;").is_empty());
        assert_eq!(found("DELETE FROM ONLY s.t;"), [(1, "s.t".to_string())]);
        assert_eq!(found("DELETE FROM db.s.t;"), [(1, "db.s.t".to_string())]);
        assert_eq!(
            found("TRUNCATE ONLY a, ONLY b *, c RESTART IDENTITY;"),
            [
                (1, "a".to_string()),
                (1, "b".to_string()),
                (1, "c".to_string())
            ]
        );
        // The DELETE's own WHERE after a subquery in its USING still filters it.
        assert!(found("DELETE FROM t USING (SELECT 1 AS a) s WHERE t.a = s.a;").is_empty());
        // A WHERE in a group the DELETE does not own does not filter it.
        assert_eq!(
            found("DELETE FROM t USING (SELECT 1 WHERE true) s;"),
            [(1, "t".to_string())]
        );
    }

    #[test]
    fn only_a_table_this_migration_really_created_is_exempt() {
        // Another schema's table of the same name, and one that may already exist, keep their rows.
        assert_eq!(
            found("CREATE TABLE tmp.t (a int);\nDELETE FROM public.t;"),
            [(2, "public.t".to_string())]
        );
        assert_eq!(
            found("CREATE TABLE IF NOT EXISTS t (a int);\nDELETE FROM t;"),
            [(2, "t".to_string())]
        );
        assert!(found("CREATE TABLE t (a int);\nDELETE FROM public.t;").is_empty());
    }

    #[test]
    fn a_delete_inside_a_with_clause_is_read_too() {
        assert_eq!(
            found("WITH gone AS (DELETE FROM t RETURNING *) SELECT count(*) FROM gone;"),
            [(1, "t".to_string())]
        );
        assert!(found("WITH gone AS (DELETE FROM t WHERE a = 1 RETURNING *) SELECT 1;").is_empty());
        // The outer query's WHERE filters what it reads, not what the DELETE inside removed.
        assert_eq!(
            found("WITH gone AS (DELETE FROM t RETURNING *) SELECT * FROM gone WHERE a > 0;"),
            [(1, "t".to_string())]
        );
    }

    #[test]
    fn a_table_the_same_migration_creates_holds_no_rows_from_before() {
        assert!(
            found("CREATE TABLE s.t (a int);\nDELETE FROM s.t;\nTRUNCATE TABLE S.T;").is_empty()
        );
        // A statement after a trigger body is read again.
        assert_eq!(
            found("CREATE TRIGGER tr AFTER INSERT ON a BEGIN DELETE FROM b; END;\nDELETE FROM a;"),
            [(2, "a".to_string())]
        );
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    #[test]
    fn a_table_emptied_in_any_written_form_is_found() {
        for sql in [
            "\u{feff}DELETE FROM users;",
            "DELETE FROM [users];",
            "/* /* */ DELETE FROM users;",
            "CREATE VIEW v AS SELECT 1 AS begin;\nDELETE FROM users;",
            "EXPLAIN ANALYZE DELETE FROM users;",
            "DO $$ BEGIN DELETE FROM users; END $$;",
            "CREATE TABLE \"Users\" (id int);\nDELETE FROM users;",
        ] {
            let found: Vec<String> = emptied_tables(sql).into_iter().map(|(_, t)| t).collect();
            assert!(
                found.iter().any(|t| t.eq_ignore_ascii_case("users")),
                "{sql:?}: {found:?}"
            );
        }
        // A table the same migration creates is still exempt, quoted or not.
        assert_eq!(
            emptied_tables("CREATE TABLE users (id int);\nDELETE FROM users;"),
            vec![]
        );
        assert_eq!(
            emptied_tables("CREATE TABLE \"Users\" (id int);\nDELETE FROM \"Users\";"),
            vec![]
        );
    }
}
