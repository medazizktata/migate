//! Other linters, run where they are installed, their findings reported as MG820 under the source rule's name.
//! Squawk's JSON reporter is read; it has no SARIF one.

use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use migate_core::{Finding, Severity};
use serde::Deserialize;

/// Squawk on each SQL migration the change adds, from the head checkout (so the project's `.squawk.toml` applies),
/// for production's PostgreSQL version when `target` names it. Nothing when Squawk is not on PATH; a file it could not
/// lint is a note, not a failed run.
pub fn squawk(head_dir: &Path, added: &[(String, String)], target: Option<&str>) -> Vec<Finding> {
    let mut found = Vec::new();
    for (path, text) in added.iter().filter(|(p, _)| p.ends_with(".sql")) {
        let mut command = Command::new("squawk");
        command
            .current_dir(head_dir)
            .args(["--reporter", "json", "--stdin-filepath", path]);
        // `--exclude` replaces the list a project's own config names, so a project that configures Squawk gets its own.
        if !head_dir.join(".squawk.toml").exists() {
            command.args(["--exclude", &LEFT_OUT.join(",")]);
        }
        if let Some(target) = target {
            command.args(["--pg-version", target]);
        }
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(e) => {
                found.push(not_linted(path, &e.to_string()));
                continue;
            }
            Ok(child) => child,
        };
        // Squawk reads all of its input before it writes a line, so this cannot fill a pipe both ways.
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        match child.wait_with_output() {
            Err(e) => found.push(not_linted(path, &e.to_string())),
            Ok(out) => match parse_squawk(&String::from_utf8_lossy(&out.stdout), path) {
                Ok(f) => found.extend(f),
                Err(e) => found.push(not_linted(
                    path,
                    &format!("{e}; {}", String::from_utf8_lossy(&out.stderr).trim()),
                )),
            },
        }
    }
    found
}

fn not_linted(path: &str, why: &str) -> Finding {
    Finding::new(
        "MG820",
        Severity::Note,
        "squawk",
        format!("Squawk could not lint this migration: {why}"),
    )
    .at(path, 0)
}

/// Squawk's rules left out unless the project has a `.squawk.toml`: `prefer-robust-stmts` (IF NOT EXISTS, against
/// rerunning half a migration, which tools that record each one applied do not do), and rules on a change migate's
/// schema diff reports itself as an error.
const LEFT_OUT: [&str; 4] = [
    "prefer-robust-stmts",
    "ban-drop-column",
    "renaming-column",
    "adding-required-field",
];

/// Squawk's rules on a fact migate measures itself, on the throwaway database: whether a lock or statement timeout
/// was in force (MG411, which also sees one production sets on the role), and whether an index build blocked writes
/// to a table that already existed (MG414).
const MEASURED: [&str; 4] = [
    "require-concurrent-index-creation",
    "require-timeout-settings",
    "require-lock-timeout",
    "require-statement-timeout",
];

#[derive(Deserialize)]
struct Violation {
    line: u32,
    level: String,
    message: String,
    help: Option<String>,
    rule_name: String,
}

/// Squawk's `--reporter json` output for the migration at `path`, one finding per violation, at its line.
fn parse_squawk(json: &str, path: &str) -> Result<Vec<Finding>, String> {
    let violations: Vec<Violation> =
        serde_json::from_str(json).map_err(|e| format!("Squawk's JSON: {e}"))?;
    Ok(violations
        .into_iter()
        .filter(|v| !MEASURED.contains(&v.rule_name.as_str()))
        .map(|v| {
            let severity = if v.level.eq_ignore_ascii_case("error") {
                Severity::Error
            } else {
                Severity::Warning
            };
            let help = v.help.map(|h| format!(" ({h})")).unwrap_or_default();
            Finding::new(
                "MG820",
                severity,
                v.rule_name.clone(),
                format!("Squawk {}: {}{help}", v.rule_name, v.message),
            )
            // Squawk counts lines from 0.
            .at(path, v.line + 1)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_violation_is_mg820_at_its_line_and_measured_rules_are_left_out() {
        let json = r#"[
          {"file":"m.sql","line":0,"column":0,"level":"Warning","message":"missing `set lock_timeout`","note":null,
           "help":"configure a `lock_timeout`","rule_name":"require-lock-timeout","column_end":5,"line_end":0},
          {"file":"m.sql","line":1,"column":0,"level":"Warning",
           "message":"during normal index creation, table updates are blocked, but reads are still allowed",
           "note":null,"help":"use `concurrently` to avoid blocking writes",
           "rule_name":"require-concurrent-index-creation","column_end":42,"line_end":1},
          {"file":"m.sql","line":1,"column":0,"level":"Warning",
           "message":"adding a `UNIQUE` constraint requires an `ACCESS EXCLUSIVE` lock",
           "note":null,"help":"create an index concurrently first",
           "rule_name":"disallowed-unique-constraint","column_end":42,"line_end":1}
        ]"#;
        let f = parse_squawk(json, "migrations/0002.sql").unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].rule, f[0].severity, f[0].object.as_str()),
            ("MG820", Severity::Warning, "disallowed-unique-constraint")
        );
        assert_eq!(
            f[0].message,
            "Squawk disallowed-unique-constraint: adding a `UNIQUE` constraint requires an `ACCESS EXCLUSIVE` lock \
             (create an index concurrently first)"
        );
        assert_eq!(f[0].at, Some(("migrations/0002.sql".to_string(), 2)));
        assert!(parse_squawk("[]", "m.sql").unwrap().is_empty());
        assert!(parse_squawk("not json", "m.sql").is_err());
    }
}
