//! End to end: real git repositories in a temp directory, the real `migate` binary, exit codes and output.

// The whole file is test code; clippy's allow-unwrap-in-tests covers #[test] functions but not their helpers.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Repo {
    dir: PathBuf,
}

impl Repo {
    fn new() -> Repo {
        let dir = std::env::temp_dir().join(format!(
            "migate-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let repo = Repo { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let status = git_cmd()
            .arg("-C")
            .arg(&self.dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.dir.join(rel)).unwrap()
    }

    fn delete(&self, rel: &str) {
        fs::remove_file(self.dir.join(rel)).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn migate(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_migate"))
            .current_dir(&self.dir)
            .args(args)
            .output()
            .unwrap()
    }

    /// `migate check` against `main`: (exit code, stdout, stderr).
    fn check(&self, migrator: &str) -> (i32, String, String) {
        let out = self.migate(&["check", "--migrator", migrator, "--base", "main"]);
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn record(&self, migrator: &str, ids: &[&str]) -> Output {
        let mut args = vec!["ledger", "record", "--migrator", migrator];
        args.extend_from_slice(ids);
        self.migate(&args)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A path a test made outside a [`Repo`], removed when the test ends, passed or not.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(&self.0);
    }
}

const ORDERS: &str = "db/migrate/20260101000000_create_orders.rb";
const TOTAL: &str = "db/migrate/20260102000000_add_total.rb";

/// A Rails project whose two migrations production ran, recorded in the ledger on `main`.
fn rails() -> Repo {
    let r = Repo::new();
    r.write(ORDERS, "class CreateOrders < ActiveRecord::Migration[8.1]\n  def change\n    create_table :orders\n  end\nend\n");
    r.write(TOTAL, "class AddTotal < ActiveRecord::Migration[8.1]\n  def change\n    add_column :orders, :total, :integer\n  end\nend\n");
    let out = r.record(
        "rails",
        &["20260101000000_create_orders", "20260102000000_add_total"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    r.commit("base");
    r
}

#[test]
fn a_clean_project_passes() {
    let r = rails();
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("0 error(s), 0 warning(s), 0 note(s) in 2 migration(s)"),
        "{out}"
    );
}

#[test]
fn a_project_without_a_ledger_yet_passes() {
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.commit("adopting migate");
    let (code, out, err) = r.check("rails");
    assert_eq!(code, 0, "{out}{err}");
    // Passing is not the same as checked: it says nothing is frozen yet.
    assert!(
        out.contains("note    MG801") && out.contains("no ledger at migate-ledger.json"),
        "{out}"
    );
}

#[test]
fn strict_fails_whatever_was_not_checked() {
    // No ledger and no [sandbox]: a plain run passes with notes, a strict one fails on both.
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.commit("adopting migate");
    let out = r.migate(&["check", "--migrator", "rails", "--base", "main", "--strict"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("error   MG801  migate-ledger.json"), "{text}");
    assert!(text.contains("no [sandbox]"), "{text}");
    // The same from migate.toml.
    r.write(
        "migate.toml",
        "migrator = \"rails\"\nbase = \"main\"\nstrict = true\n",
    );
    r.commit("strict");
    assert_eq!(r.migate(&["check"]).status.code(), Some(2));
    // Everything checked: a ledger, and nothing else unchecked but the sandbox.
    let r = rails();
    let out = r.migate(&["check", "--migrator", "rails", "--base", "main", "--strict"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        !text.contains("migate-ledger.json"),
        "the ledger is there: {text}"
    );
}

#[test]
fn mg001_editing_an_applied_migration_fails() {
    let r = rails();
    r.write(TOTAL, &r.read(TOTAL).replace(":integer", ":bigint"));
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("MG001  20260102000000_add_total"), "{out}");
}

#[test]
fn removing_every_applied_migration_fails_each_one_not_nothing_checked() {
    // No migration left is not "nothing to check" when the ledger says production ran some.
    let r = rails();
    r.delete(ORDERS);
    r.delete(TOTAL);
    let (code, out, err) = r.check("rails");
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out.matches("error   MG002").count(), 2, "{out}");
}

#[test]
fn removing_every_migration_without_a_ledger_checks_nothing() {
    // Without a ledger nothing says production ran them, so no MG002; passing would claim a check that never ran.
    let r = Repo::new();
    r.write(ORDERS, "class CreateOrders < ActiveRecord::Migration[8.1]\n  def change\n    create_table :orders\n  end\nend\n");
    r.commit("base");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.delete(ORDERS);
    r.commit("remove the migrations");
    let out = r.migate(&["check", "--migrator", "rails", "--base", "main"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("nothing was checked"));
}

#[test]
fn mg002_removing_an_applied_migration_fails() {
    let r = rails();
    r.delete(TOTAL);
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("MG002"), "{out}");
}

#[test]
fn mg003_rewriting_the_ledger_fails() {
    let r = rails();
    let ledger = r.read("migate-ledger.json");
    let first = ledger.find("\"sha256\": \"").unwrap() + 11;
    let mut rewritten = ledger.clone();
    rewritten.replace_range(
        first..first + 1,
        if &ledger[first..first + 1] == "0" {
            "1"
        } else {
            "0"
        },
    );
    r.write("migate-ledger.json", &rewritten);
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("MG003"), "{out}");
}

const NOTE: &str = "db/migrate/20260103000000_add_note.rb";
const NOTE_RB: &str = "class AddNote < ActiveRecord::Migration[8.1]\n  def change\n    add_column :orders, :note, :text\n  end\nend\n";

#[test]
fn a_release_main_records_after_the_branch_point_is_not_a_removal() {
    // The pull request branched before main shipped and recorded another migration: merging is clean, so neither the
    // missing file nor the missing ledger entry is something this change removed.
    let r = rails();
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "db/migrate/20260104000000_add_tax.rb",
        &NOTE_RB
            .replace("AddNote", "AddTax")
            .replace(":note, :text", ":tax, :integer"),
    );
    r.commit("tax");
    r.git(&["checkout", "-q", "main"]);
    r.write(NOTE, NOTE_RB);
    assert!(
        r.record("rails", &["20260103000000_add_note"])
            .status
            .success()
    );
    r.commit("release");
    r.git(&["checkout", "-q", "pr"]);
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("MG002") && !out.contains("MG003"), "{out}");
}

#[test]
fn an_edit_to_a_migration_main_recorded_after_the_branch_point_is_mg001() {
    // The migration was on main, not yet run, when the branch started; main then shipped it. Production runs the
    // original, so the branch's edit is MG001 even though its own ledger predates the release.
    let r = rails();
    r.write(NOTE, NOTE_RB);
    r.commit("note, not shipped yet");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(NOTE, &NOTE_RB.replace(":text", ":string"));
    r.commit("edit");
    r.git(&["checkout", "-q", "main"]);
    assert!(
        r.record("rails", &["20260103000000_add_note"])
            .status
            .success()
    );
    r.commit("release");
    r.git(&["checkout", "-q", "pr"]);
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("MG001") && out.contains("add_note"), "{out}");
    assert!(!out.contains("MG003"), "{out}");
}

#[test]
fn mg007_a_comment_only_edit_fails_even_where_the_migrator_does_not_check() {
    // Rails checksums nothing; the edit still fails, since migate's comment reader decides the wording, not the verdict.
    let r = rails();
    r.write(
        TOTAL,
        &format!("# why: totals for invoices\n{}", r.read(TOTAL)),
    );
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG007") && out.contains("revert the edit"),
        "{out}"
    );
}

#[test]
fn mg004_an_older_migration_merged_late_warns_for_rails() {
    let r = rails();
    r.write(
        "db/migrate/20251231000000_late_branch.rb",
        "add_column :orders, :note, :text\n",
    );
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("warning MG004  20251231000000_late_branch"),
        "{out}"
    );
}

#[test]
fn mg004_an_older_migration_is_an_error_where_drizzle_would_skip_it() {
    let r = Repo::new();
    let journal = |entries: &[(&str, u64)]| {
        let list: Vec<String> = entries
            .iter()
            .map(|(tag, when)| {
                format!(
                    r#"{{"idx":0,"version":"6","when":{when},"tag":"{tag}","breakpoints":true}}"#
                )
            })
            .collect();
        format!(
            r#"{{"version":"7","dialect":"sqlite","entries":[{}]}}"#,
            list.join(",")
        )
    };
    r.write("drizzle/0000_init.sql", "CREATE TABLE a (id integer);\n");
    r.write("drizzle/0001_b.sql", "ALTER TABLE a ADD b integer;\n");
    r.write(
        "drizzle/meta/_journal.json",
        &journal(&[("0000_init", 1000), ("0001_b", 3000)]),
    );
    assert!(
        r.record("drizzle", &["0000_init", "0001_b"])
            .status
            .success()
    );
    r.commit("base");
    r.write("drizzle/0002_old.sql", "ALTER TABLE a ADD c integer;\n");
    r.write(
        "drizzle/meta/_journal.json",
        &journal(&[("0000_init", 1000), ("0001_b", 3000), ("0002_old", 2000)]),
    );
    let (code, out, _) = r.check("drizzle");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("error   MG004  0002_old"), "{out}");
}

#[test]
fn drizzle_v1_folders_are_checked_and_a_late_one_is_not_blamed() {
    // Drizzle Kit 1.0 writes <out>/<YYYYMMDDHHMMSS>_<name>/migration.sql and no journal, and applies every folder
    // its history does not name, in name order.
    let r = Repo::new();
    r.write(
        "drizzle/20260101000000_init/migration.sql",
        "CREATE TABLE a (id integer);\n",
    );
    r.write("drizzle/20260101000000_init/snapshot.json", "{}\n");
    r.write(
        "drizzle/20260103000000_b/migration.sql",
        "ALTER TABLE a ADD b integer;\n",
    );
    assert!(
        r.record("drizzle-v1", &["20260101000000_init", "20260103000000_b"])
            .status
            .success()
    );
    r.commit("base");
    // A branch made before 0103 merges late: Drizzle 1.0 runs it, so it is no MG004.
    r.write(
        "drizzle/20260102000000_late/migration.sql",
        "ALTER TABLE a ADD c integer;\n",
    );
    let (code, out, err) = r.check("drizzle-v1");
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG004"), "{out}");
    // An applied migration edited is still an error.
    r.write(
        "drizzle/20260101000000_init/migration.sql",
        "CREATE TABLE a (id integer, x text);\n",
    );
    let (code, out, _) = r.check("drizzle-v1");
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("MG001") && out.contains("20260101000000_init"),
        "{out}"
    );
}

#[test]
fn an_applied_drizzle_migration_whose_time_moved_later_runs_again() {
    // Drizzle runs a migration whose journal time is past the last one run: an applied one moved later runs twice.
    let r = Repo::new();
    let journal = |entries: &[(&str, u64)]| {
        let list: Vec<String> = entries
            .iter()
            .map(|(tag, when)| {
                format!(
                    r#"{{"idx":0,"version":"6","when":{when},"tag":"{tag}","breakpoints":true}}"#
                )
            })
            .collect();
        format!(
            r#"{{"version":"7","dialect":"sqlite","entries":[{}]}}"#,
            list.join(",")
        )
    };
    r.write("drizzle/0000_init.sql", "CREATE TABLE a (id integer);\n");
    r.write("drizzle/0001_b.sql", "ALTER TABLE a ADD b integer;\n");
    r.write(
        "drizzle/meta/_journal.json",
        &journal(&[("0000_init", 1000), ("0001_b", 2000)]),
    );
    assert!(
        r.record("drizzle", &["0000_init", "0001_b"])
            .status
            .success()
    );
    r.commit("base");
    r.write(
        "drizzle/meta/_journal.json",
        &journal(&[("0000_init", 1000), ("0001_b", 9000)]),
    );
    let (code, out, _) = r.check("drizzle");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("0001_b"), "{out}");
}

#[test]
fn mg006_duplicate_versions_by_migrator() {
    let r = Repo::new();
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id integer);\n");
    r.write(
        "migrations/0002_add_b.sql",
        "ALTER TABLE a ADD b integer;\n",
    );
    r.write(
        "migrations/0002_add_c.sql",
        "ALTER TABLE a ADD c integer;\n",
    );
    r.commit("base");
    // Wrangler applies both (d1_migrations stores whole file names): a warning, not an error.
    let (code, out, _) = r.check("wrangler-d1");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("warning MG006"), "{out}");
    // Rails refuses to run with two migrations of one version: an error.
    let r = Repo::new();
    r.write(
        "db/migrate/20260101000000_a.rb",
        "class A < ActiveRecord::Migration[8.1]; end\n",
    );
    r.write(
        "db/migrate/20260101000000_b.rb",
        "class B < ActiveRecord::Migration[8.1]; end\n",
    );
    r.commit("base");
    let (code, out, _) = r.check("rails");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("error   MG006"), "{out}");
}

#[test]
fn an_unreadable_base_is_exit_3_in_a_shallow_clone() {
    // CI often checks out only the pull request's branch, one commit deep: origin/main does not exist there.
    let r = rails();
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write(
        "db/migrate/20260103000000_add_note.rb",
        "add_column :orders, :note, :text\n",
    );
    r.commit("feature");
    let clone = std::env::temp_dir().join(format!(
        "migate-cli-clone-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&clone);
    let url = format!("file://{}", r.dir.display());
    let ok = git_cmd()
        .args([
            "clone",
            "-q",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            "feature",
            &url,
        ])
        .arg(&clone)
        .status()
        .unwrap();
    assert!(ok.success());
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&clone)
        .args(["check", "--migrator", "rails", "--base", "origin/main"])
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&clone);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(
        err.contains("cannot read the base branch `origin/main`"),
        "{err}"
    );
}

#[test]
fn an_unknown_migrator_is_exit_3() {
    let r = Repo::new();
    let (code, _, err) = r.check("liquibase");
    assert_eq!(code, 3);
    assert!(err.contains("unknown migrator `liquibase`"), "{err}");
}

#[test]
fn an_old_format_ledger_is_exit_3_with_a_hint() {
    let r = Repo::new();
    r.write(
        ORDERS,
        "class CreateOrders < ActiveRecord::Migration[8.1]; end\n",
    );
    r.write(
        "migate-ledger.json",
        r#"{"20260101000000_create_orders": "abc123"}"#,
    );
    let (code, _, err) = r.check("rails");
    assert_eq!(code, 3);
    assert!(
        err.contains("older {name: hash} format") && err.contains("ledger_format = \"sha256\""),
        "{err}"
    );
}

#[test]
fn recording_is_append_only() {
    let r = rails();
    // Recording the same file again is a no-op.
    assert!(
        r.record("rails", &["20260102000000_add_total"])
            .status
            .success()
    );
    // Recording an edited file under an existing id is refused, and the ledger is left untouched.
    let before = r.read("migate-ledger.json");
    r.write(TOTAL, "add_column :orders, :total, :bigint\n");
    let out = r.record("rails", &["20260102000000_add_total"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("append-only"));
    assert_eq!(r.read("migate-ledger.json"), before);
}

#[test]
fn an_entry_this_change_adds_must_match_the_base_copy() {
    // main ran 0002 without recording it; a branch edits 0002 and records its own copy: production runs main's.
    let setup = || {
        let r = Repo::new();
        r.write("migrations/0001_a.sql", "CREATE TABLE a (id integer);\n");
        r.write("migrations/0002_b.sql", "ALTER TABLE a ADD b integer;\n");
        assert!(r.record("wrangler-d1", &["0001_a.sql"]).status.success());
        r.commit("base");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r
    };
    let r = setup();
    r.write("migrations/0002_b.sql", "ALTER TABLE a ADD b text;\n");
    assert!(r.record("wrangler-d1", &["0002_b.sql"]).status.success());
    r.commit("edit and record");
    let (code, out, _) = r.check("wrangler-d1");
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG003  0002_b.sql") && out.contains("main holds"),
        "{out}"
    );
    // Recording the copy main holds is what the ledger is for.
    let r = setup();
    assert!(r.record("wrangler-d1", &["0002_b.sql"]).status.success());
    r.commit("record");
    let (code, out, _) = r.check("wrangler-d1");
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_usage_error_is_exit_3_not_2() {
    // Exit 2 means "migration errors found"; a typo in the command must not look like one.
    let r = Repo::new();
    let out = r.migate(&["check", "--migrator", "rails", "--no-such-flag"]);
    assert_eq!(out.status.code(), Some(3));
    let help = r.migate(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
}

#[test]
fn rules_prints_the_catalogue_and_one_rule() {
    // Binary users have no rules.rs: every id a finding can name must be explained by the binary itself.
    let r = Repo::new();
    let all = r.migate(&["rules"]);
    let text = String::from_utf8_lossy(&all.stdout);
    assert_eq!(all.status.code(), Some(0), "{text}");
    for rule in migate_core::rules::RULES {
        assert!(
            text.contains(&format!("{} {} (", rule.id, rule.name)),
            "{} missing",
            rule.id
        );
    }
    assert!(
        text.contains("MG105 rows-lost (risks D, usually an error)"),
        "{text}"
    );
    let one = r.migate(&["rules", "mg105"]);
    let text = String::from_utf8_lossy(&one.stdout);
    assert_eq!(one.status.code(), Some(0), "{text}");
    assert!(
        text.starts_with("MG105 rows-lost") && !text.contains("MG106"),
        "{text}"
    );
    let unknown = r.migate(&["rules", "MG999"]);
    assert_eq!(unknown.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no rule MG999"));
}

#[test]
fn the_config_file_supplies_the_settings_and_flags_win() {
    let r = rails();
    r.write("migate.toml", "migrator = \"rails\"\nbase = \"main\"\n");
    let out = r.migate(&["check"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("migrator: rails, base: main"), "{text}");
    // A flag overrides the file: the wrong migrator finds no Rails migrations, so nothing was checked.
    let out = r.migate(&["check", "--migrator", "payload"]);
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("no payload migrations") && err.contains("files here match: rails"),
        "{err}"
    );
    // Unknown keys are refused, so a typo cannot silently change nothing. The file is otherwise valid: without the
    // refusal this check would pass (exit 0) while ignoring the misspelled `ledgr`.
    r.write(
        "migate.toml",
        "migrator = \"rails\"\nbase = \"main\"\nledgr = \"other.json\"\n",
    );
    let out = r.migate(&["check"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown field `ledgr`"));
}

#[test]
fn a_set_in_a_folder_of_its_own_is_named_and_selected_with_migrations_dir() {
    // One migration set per database adapter, as a real Payload project keeps them.
    let r = Repo::new();
    r.write(
        "src/migrations/postgres/20241008_105308.ts",
        "export async function up() {}\n",
    );
    r.write(
        "src/migrations/postgres/index.ts",
        "export const migrations = []\n",
    );
    r.write(
        "src/migrations/mongodb/20250128_074922_migration.ts",
        "export async function up() {}\n",
    );
    r.commit("two sets");
    let out = r.migate(&["check", "--migrator", "payload", "--base", "main"]);
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("src/migrations/mongodb, src/migrations/postgres")
            && err.contains("set migrations_dir"),
        "{err}"
    );
    r.write(
        "migate.toml",
        "migrator = \"payload\"\nbase = \"main\"\nmigrations_dir = \"src/migrations/postgres\"\n",
    );
    let out = r.migate(&["check"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("in 1 migration(s)"), "{text}");
}

#[test]
fn separate_migration_sets_are_not_read_as_one() {
    // A copy elsewhere in the repository (here a fixture) would join the real set and skew the order checks.
    let r = Repo::new();
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id INTEGER);");
    r.write("migrations/0003_c.sql", "CREATE TABLE c (id INTEGER);");
    r.write("docs/bench/migrations/1700000000000_x.sql", "SELECT 1;");
    r.commit("base");
    let (code, out, err) = r.check("wrangler-d1");
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("2 separate sets, in docs/bench/migrations, migrations")
            && err.contains("set migrations_dir"),
        "{err}"
    );
    r.write(
        "migate.toml",
        "migrator = \"wrangler-d1\"\nbase = \"main\"\nmigrations_dir = \"migrations\"\n",
    );
    let out = r.migate(&["check"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("in 2 migration(s)"), "{text}");
}

#[test]
fn no_migrator_anywhere_is_exit_3() {
    let r = Repo::new();
    let out = r.migate(&["check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no migrator"));
}

#[test]
fn json_output_lists_findings_with_their_files() {
    let r = rails();
    r.write(TOTAL, &r.read(TOTAL).replace(":integer", ":bigint"));
    let out = r.migate(&[
        "check",
        "--migrator",
        "rails",
        "--base",
        "main",
        "--format",
        "json",
    ]);
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["checked"], 2);
    assert_eq!(v["summary"]["errors"], 1);
    assert_eq!(v["findings"][0]["rule"], "MG001");
    assert_eq!(v["findings"][0]["file"], TOTAL);
}

#[test]
fn sarif_output_has_rules_results_and_stable_fingerprints() {
    let r = rails();
    r.write(TOTAL, &r.read(TOTAL).replace(":integer", ":bigint"));
    let out = r.migate(&[
        "check",
        "--migrator",
        "rails",
        "--base",
        "main",
        "--format",
        "sarif",
    ]);
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["version"], "2.1.0");
    let run = &v["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "migate");
    assert_eq!(run["tool"]["driver"]["rules"][0]["id"], "MG001");
    assert_eq!(run["results"][0]["ruleId"], "MG001");
    assert_eq!(run["results"][0]["level"], "error");
    assert_eq!(
        run["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        TOTAL
    );
    assert_eq!(
        run["results"][0]["partialFingerprints"]["migate/v1"],
        "MG001:20260102000000_add_total"
    );
}

/// Two Rails migrations, `recorded` in the ledger by a release; production's history table stores versions.
fn history_repo(recorded: &[&str]) -> Repo {
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.write(TOTAL, "add_column :orders, :total, :integer\n");
    if !recorded.is_empty() {
        assert!(r.record("rails", recorded).status.success());
    }
    r.commit("init");
    r
}

fn history(r: &Repo, command: &str) -> (i32, String, String) {
    let out = r.migate(&[
        "history",
        "--migrator",
        "rails",
        "--history-command",
        command,
    ]);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const BOTH: [&str; 2] = ["20260101000000_create_orders", "20260102000000_add_total"];
const RAN_BOTH: &str = "printf '20260101000000\\n20260102000000\\n'";

#[test]
fn production_history_agreeing_with_repo_and_ledger_passes() {
    let (code, out, err) = history(&history_repo(&BOTH), RAN_BOTH);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn each_production_history_difference_is_an_error() {
    let ghost = "printf '20260101000000\\n20260102000000\\n20991231000000\\n'";
    let (code, out, err) = history(&history_repo(&BOTH), ghost);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG010  20991231000000"), "{out}");

    let (code, out, err) = history(&history_repo(&BOTH[..1]), RAN_BOTH);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG011  20260102000000_add_total"),
        "{out}"
    );

    let (code, out, err) = history(&history_repo(&BOTH), "printf '20260101000000\\n'");
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG012  20260102000000_add_total"),
        "{out}"
    );
}

#[test]
fn an_empty_or_failing_history_cannot_pass_and_never_prints_credentials() {
    let r = history_repo(&BOTH);
    let (code, out, err) = history(&r, "true");
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("printed no migration"), "{err}");
    let failing = "echo 'could not connect to postgres://admin:s3cret@db.example.invalid:5432/prod' >&2; exit 2";
    let (code, out, err) = history(&r, failing);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("postgres://***@db.example.invalid:5432/prod") && !err.contains("s3cret"),
        "{err}"
    ); // A command that prints its connection string to stdout: the line is read as a migration, unknown to the repo.
    let chatty = "echo 'connected to postgres://admin:s3cret@db.example.invalid/prod'; printf '20260101000000\\n20260102000000\\n'";
    for format in ["text", "json", "sarif"] {
        let out = r.migate(&[
            "history",
            "--migrator",
            "rails",
            "--format",
            format,
            "--history-command",
            chatty,
        ]);
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(2), "{all}");
        assert!(
            all.contains("MG010")
                && all.contains("postgres://***@db.example.invalid")
                && !all.contains("s3cret"),
            "{format}: {all}"
        );
    }
}

#[test]
fn migrations_dir_keeps_one_migration_set_apart_from_another() {
    // A project with D1 migrations and Supabase migrations side by side; Wrangler runs only d1/migrations.
    let r = Repo::new();
    r.write("d1/migrations/0001_cms.sql", "CREATE TABLE a (id INTEGER);");
    r.write(
        "supabase/migrations/20260101000000_crm.sql",
        "CREATE TABLE b (id INTEGER);",
    );
    r.commit("init");
    // Without the setting, the two sets are not recorded as one.
    let both = r.record("wrangler-d1", &["--all"]);
    assert_eq!(both.status.code(), Some(3));
    let err = String::from_utf8_lossy(&both.stderr);
    assert!(
        err.contains("in d1/migrations, supabase/migrations"),
        "{err}"
    );
    assert!(!r.dir.join("migate-ledger.json").exists());
    let r = Repo::new();
    r.write("migate.toml", "migrations_dir = \"d1/migrations\"\n");
    r.write("d1/migrations/0001_cms.sql", "CREATE TABLE a (id INTEGER);");
    r.write(
        "supabase/migrations/20260101000000_crm.sql",
        "CREATE TABLE b (id INTEGER);",
    );
    r.commit("init");
    assert!(r.record("wrangler-d1", &["--all"]).status.success());
    let ledger = r.read("migate-ledger.json");
    assert!(
        ledger.contains("0001_cms.sql") && !ledger.contains("crm"),
        "{ledger}"
    );
}

#[test]
fn record_into_a_closed_pipe_still_writes_the_ledger() {
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.write(TOTAL, "add_column :orders, :total, :integer\n");
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader); // what `| head` leaves once it has read enough and gone
    let status = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["ledger", "record", "--migrator", "rails", "--all"])
        .stdout(writer)
        .status()
        .unwrap();
    assert!(status.success(), "{status:?}");
    let ledger = r.read("migate-ledger.json");
    assert!(
        ledger.contains("20260101000000_create_orders")
            && ledger.contains("20260102000000_add_total"),
        "{ledger}"
    );
}

#[test]
fn an_unknown_id_lists_the_known_ones() {
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.write(TOTAL, "add_column :orders, :total, :integer\n");
    let out = r.record("rails", &["create_orders"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(
        err.contains("`create_orders`")
            && err.contains("20260101000000_create_orders, 20260102000000_add_total"),
        "{err}"
    );
}

#[test]
fn check_help_names_the_sandbox_rules() {
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .args(["check", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(
        help.contains("MG810") && help.contains("MG701") && help.contains("[sandbox]"),
        "{help}"
    );
}

#[test]
fn record_all_adopts_every_migration_and_conflicts_with_ids() {
    let r = Repo::new();
    r.write(ORDERS, "create_table :orders\n");
    r.write(TOTAL, "add_column :orders, :total, :integer\n");
    let out = r.migate(&["ledger", "record", "--migrator", "rails", "--all"]);
    assert!(out.status.success());
    let ledger = r.read("migate-ledger.json");
    assert!(
        ledger.contains("20260101000000_create_orders")
            && ledger.contains("20260102000000_add_total")
    );
    let both = r.migate(&[
        "ledger",
        "record",
        "--migrator",
        "rails",
        "--all",
        "20260101000000_create_orders",
    ]);
    assert_eq!(
        both.status.code(),
        Some(3),
        "--all with ids is a usage error"
    );
}

// The sandbox run, on a project shaped like Wrangler D1 whose migrate command is a small Python script (Python's
// standard sqlite3 module, present on CI runners): it applies migrations/*.sql not yet in d1_migrations, statement by
// statement with no transaction around a file, like D1.
const APPLY: &str = r#"import os, pathlib, sqlite3, sys
for leak in ("DATABASE_URL", "BUNDLE_GEMS__EXAMPLE__COM"):
    if leak in os.environ:
        sys.exit(leak + " leaked into the sandbox: " + os.environ[leak])
con = sqlite3.connect(os.environ.get("D1_PATH", "local.db"), isolation_level=None)
con.execute("PRAGMA foreign_keys = ON")  # D1 enforces foreign keys
con.execute("CREATE TABLE IF NOT EXISTS d1_migrations (id INTEGER PRIMARY KEY, name TEXT UNIQUE)")
done = {r[0] for r in con.execute("SELECT name FROM d1_migrations")}
for f in sorted(pathlib.Path("migrations").glob("*.sql")):
    if f.name not in done:
        con.executescript(f.read_text())
        con.execute("INSERT INTO d1_migrations (name) VALUES (?)", (f.name,))
"#;

/// The base version's "tests": the queries its code runs.
const OLD_APP: &str = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
con.execute("INSERT INTO users (email, legacy) VALUES ('a@b.c', 'x')")
print(con.execute("SELECT id, email, legacy FROM users").fetchall())
"#;

const SANDBOX_TOML: &str = r#"migrator = "wrangler-d1"
base = "main"
[sandbox]
migrate = "python3 apply.py"
env = { D1_PATH = "{db}" }
test = "python3 old_app.py"
"#;

/// A repo on `main` with one migration, then a `pr` branch adding `second` as migration 0002.
fn sandbox_repo(config: &str, second: &str) -> Repo {
    sandbox_repo_with(config, OLD_APP, second)
}

/// Rows a production database would hold: a user, and a post when the table exists.
const SEED: &str = r#"import os, sqlite3
c = sqlite3.connect(os.environ["D1_PATH"])
c.execute("INSERT INTO users (id, email) VALUES (7, 's@x')")
if c.execute("SELECT 1 FROM sqlite_schema WHERE name = 'posts'").fetchone():
    c.execute("INSERT INTO posts (user_id) VALUES (7)")
c.commit()
"#;

const INIT: &str = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);";

fn sandbox_repo_with(config: &str, old_app: &str, second: &str) -> Repo {
    sandbox_repo_full(config, old_app, INIT, second)
}

fn sandbox_repo_full(config: &str, old_app: &str, first: &str, second: &str) -> Repo {
    let r = Repo::new();
    r.write("migate.toml", config);
    r.write("apply.py", APPLY);
    r.write("old_app.py", old_app);
    r.write("seed.py", SEED);
    r.write("migrations/0001_init.sql", first);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    r
}

fn sandbox_check(r: &Repo, env: &[(&str, &str)]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .envs(env.iter().copied())
        .args(["check"])
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn sandbox_catches_a_dropped_column_the_old_version_reads() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users DROP COLUMN legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG201") && out.contains("main.users.legacy"),
        "{out}"
    );
    assert!(
        out.contains("MG810") && out.contains("no column named legacy"),
        "{out}"
    );
}

#[test]
fn sandbox_passes_a_safe_addition_and_never_passes_a_connection_url_through() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(
        &r,
        &[
            ("DATABASE_URL", "postgres://production.example.invalid/db"),
            ("BUNDLE_GEMS__EXAMPLE__COM", "user:secret"),
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("MG210") && !out.contains("MG810"), "{out}");
}

#[test]
fn sandbox_reports_a_failed_head_migration_and_what_it_left_behind() {
    let r = sandbox_repo(
        SANDBOX_TOML,
        "ALTER TABLE users ADD COLUMN nickname TEXT;\nALTER TABLE missing ADD COLUMN x TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG803") && out.contains("no such table: missing"),
        "{out}"
    );
    assert!(
        out.contains("MG210") && out.contains("main.users.nickname"),
        "left behind: {out}"
    );
}

#[test]
fn sandbox_refuses_to_pass_when_the_migrations_went_to_another_database() {
    // The project reads D1_PATH; this config sets another name, so the script writes to its default file instead.
    let misnamed = SANDBOX_TOML.replace("D1_PATH = ", "DB_PATH = ");
    let r = sandbox_repo(&misnamed, "ALTER TABLE users DROP COLUMN legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("MG804"), "{err}");
}

#[test]
fn sandbox_without_tests_says_only_the_diff_judged() {
    let no_test = SANDBOX_TOML.replace("test = \"python3 old_app.py\"\n", "");
    let r = sandbox_repo(&no_test, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("MG810")
            && out.contains("only the schema diff judged")
            && out.contains(", sandbox: sqlite 3."),
        "{out}"
    );
}

#[test]
fn sandbox_refuses_a_database_with_no_migration_history() {
    // Writes the right file but records nothing, as a migrate command pointed at the wrong history table would.
    let config = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        "migrate = \"python3 -c 'import os, sqlite3; sqlite3.connect(os.environ[\\\"D1_PATH\\\"]).execute(\\\"CREATE TABLE d1_migrations (name TEXT)\\\")'\"",
    );
    let r = sandbox_repo(&config, "ALTER TABLE users DROP COLUMN legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG804") && err.contains("history is empty"),
        "{err}"
    );
}

/// `APPLY`, but it leaves `name` out and still exits 0.
fn apply_skipping(name: &str) -> String {
    let all = "if f.name not in done:";
    assert!(APPLY.contains(all));
    APPLY.replace(
        all,
        &format!("if f.name not in done and f.name != \"{name}\":"),
    )
}

#[test]
fn a_head_migration_the_tool_left_out_is_not_a_pass() {
    // The command exits 0 without running the change: nothing about it was checked.
    for config in [
        SANDBOX_TOML.to_string(),
        SANDBOX_TOML.replace("test = \"python3 old_app.py\"\n", ""),
    ] {
        let r = sandbox_repo(&config, "ALTER TABLE users DROP COLUMN legacy;");
        r.write("apply.py", &apply_skipping("0002_change.sql"));
        r.commit("a migrate command that skips");
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 3, "{out}{err}");
        assert!(
            err.contains("MG804") && err.contains("0002_change.sql"),
            "{err}"
        );
        assert!(!err.contains("0001_init.sql"), "that one ran: {err}");
    }
}

#[test]
fn a_base_migration_the_tool_left_out_is_not_a_pass() {
    // Its history holds a row, so it is not empty; the database is still not the one the base version runs on.
    let r = Repo::new();
    r.write("migate.toml", SANDBOX_TOML);
    r.write("apply.py", &apply_skipping("0002_posts.sql"));
    r.write("old_app.py", OLD_APP);
    r.write("migrations/0001_init.sql", INIT);
    r.write(
        "migrations/0002_posts.sql",
        "CREATE TABLE posts (id INTEGER PRIMARY KEY);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0003_change.sql",
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG804") && err.contains("0002_posts.sql"),
        "{err}"
    );
}

#[test]
fn a_first_migration_the_tool_left_out_is_not_a_pass() {
    let r = Repo::new();
    r.write("migate.toml", SANDBOX_TOML);
    r.write("apply.py", &apply_skipping("0001_first.sql"));
    r.write("old_app.py", OLD_APP);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0001_first.sql",
        "CREATE TABLE notes (id INTEGER PRIMARY KEY);",
    );
    r.commit("first migrations");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG804") && err.contains("0001_first.sql"),
        "{err}"
    );
}

#[test]
fn a_tool_that_remembers_outside_the_database_does_not_pass_untested() {
    // The seeded copy is migrated a second time for the tests. A tool that notes what it ran in the checkout skips
    // that run, and the old version's tests then pass on a database without the change.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let remembering = APPLY.replace(
        "if f.name not in done:",
        "note = pathlib.Path(\".ran-\" + f.name)\n    if f.name not in done and not note.exists():\n        note.touch()",
    );
    r.write("apply.py", &remembering);
    r.commit("a migrate command with its own memory");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG804") && err.contains("0002_change.sql"),
        "{err}"
    );
    assert!(out.contains("MG210"), "the schema findings stand: {out}");
}

/// Applies a Django project's migrations without Django: each `#sql ...` line of `<app>/migrations/*.py`, recorded
/// in django_migrations under the app's label, as Django records it. `apps.txt` lists `folder label`, the installed
/// apps, and `skip.txt` the migrations to leave out.
const DJANGO_APPLY: &str = r#"import os, pathlib, sqlite3
c = sqlite3.connect(os.environ["D1_PATH"], isolation_level=None)
c.execute("CREATE TABLE IF NOT EXISTS django_migrations (app TEXT, name TEXT)")
c.execute("INSERT INTO django_migrations SELECT 'auth', '0001_initial' WHERE NOT EXISTS (SELECT 1 FROM django_migrations)")
skip = pathlib.Path("skip.txt").read_text().split()
for line in pathlib.Path("apps.txt").read_text().splitlines():
    folder, label = line.split()
    for f in sorted(pathlib.Path(folder, "migrations").glob("0*.py")):
        row = (label, f.stem)
        if f.stem in skip or c.execute("SELECT 1 FROM django_migrations WHERE app = ? AND name = ?", row).fetchone():
            continue
        for sql in f.read_text().splitlines():
            if sql.startswith('#sql '):
                c.execute(sql[5:])
        c.execute("INSERT INTO django_migrations VALUES (?, ?)", row)
"#;

/// Checks a Django-shaped change adding `app`'s migration 0002_more, with `apps` installed and `skip` left out.
fn django_check(apps: &str, skip: &str, app: &str) -> (i32, String, String) {
    let r = Repo::new();
    r.write(
        "migate.toml",
        "migrator = \"django\"\nbase = \"main\"\n[sandbox]\nmigrate = \"python3 apply.py\"\nenv = { D1_PATH = \"{db}\" }\n",
    );
    r.write("apply.py", DJANGO_APPLY);
    r.write("apps.txt", apps);
    r.write("skip.txt", skip);
    for folder in ["shop", "testapp"] {
        r.write(
            &format!("{folder}/migrations/0001_initial.py"),
            &format!(
                "#sql CREATE TABLE {folder}_item (id INTEGER PRIMARY KEY)\nclass Migration:\n    dependencies = []\n"
            ),
        );
    }
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        &format!("{app}/migrations/0002_more.py"),
        &format!(
            "#sql ALTER TABLE {app}_item ADD COLUMN note TEXT\nclass Migration:\n    dependencies = [(\"{app}\", \"0001_initial\")]\n"
        ),
    );
    r.commit("change");
    sandbox_check(&r, &[])
}

#[test]
fn a_django_app_that_is_not_installed_is_said_and_a_skipped_migration_is_not_a_pass() {
    // Installed, and its migration ran. `testapp` is in the repository but not installed, as test apps are: silence.
    let (code, out, err) = django_check("shop shop\n", "", "shop");
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("main.shop_item.note"), "it ran: {out}");
    assert!(!out.contains("testapp"), "{out}");
    // Installed, and the new migration was left out.
    let (code, out, err) = django_check("shop shop\n", "0002_more", "shop");
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG804") && err.contains("shop.0002_more"),
        "{err}"
    );
    // A change to an app that is not installed: Django never runs it here, and the report says so.
    let (code, out, err) = django_check("shop shop\n", "", "testapp");
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG801  testapp.0002_more") && out.contains("not checked"),
        "{out}"
    );
    // An app whose label is not its folder's name: its new migration ran, under the label.
    let (code, out, err) = django_check("shop store\n", "", "shop");
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("main.shop_item.note") && !out.contains("warning MG801"),
        "{out}"
    );
}

#[test]
fn sandbox_leaves_no_worktree_behind() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    let list = git_cmd()
        .arg("-C")
        .arg(&r.dir)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    let count = String::from_utf8_lossy(&list.stdout)
        .matches("worktree ")
        .count();
    assert_eq!(count, 1, "{}", String::from_utf8_lossy(&list.stdout));
}

#[test]
fn sandbox_catches_an_added_column_that_breaks_the_old_versions_own_sql() {
    // GitLab #5171: a nullable column added; the schema diff sees only a note, the old version's `SELECT *` breaks.
    let old_app = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
print(con.execute("SELECT * FROM users UNION ALL SELECT id, email, legacy FROM users").fetchall())
"#;
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        old_app,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("MG210") && out.contains("MG810"), "{out}");
    assert!(out.contains("same number of result columns"), "{out}");
}

#[test]
fn sandbox_tests_that_insert_a_fixed_row_run_twice_from_the_same_rows() {
    // The tests run before the migrations and after them; the second run must not meet the first one's row.
    let fixed = OLD_APP
        .replace(
            "(email, legacy) VALUES (",
            "(id, email, legacy) VALUES (1, ",
        )
        .replace("print(", "con.commit()\nprint(");
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        &fixed,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    // The row stays in the database the check uses: a migration that drops the column still fails the old tests.
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        &fixed,
        "ALTER TABLE users DROP COLUMN legacy;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("MG810") && out.contains("legacy"), "{out}");
}

#[test]
fn sandbox_works_from_inside_a_git_hook() {
    // Git sets these for hooks; migate's own git calls must not follow them to another repository.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let env = [
        ("GIT_INDEX_FILE", ".git/index"),
        ("GIT_DIR", "/nonexistent/.git"),
    ];
    let (code, out, err) = sandbox_check(&r, &env);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn sandbox_refuses_a_test_command_that_never_uses_the_database() {
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", "true"),
        "ALTER TABLE users DROP COLUMN legacy;",
    );
    // The tests prove nothing, but the schema diff still found the dropped column: an error, so exit 2.
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("MG201") && out.contains("legacy"), "{out}");
    assert!(
        err.contains("MG813") && err.contains("never used the migrated database"),
        "{err}"
    );
    assert!(
        out.contains("could not check, so this is not a pass"),
        "{out}"
    );
}

#[test]
fn sandbox_refuses_a_test_command_that_cannot_start() {
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", "no-such-test-runner"),
        "SELECT 1;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG813") && err.contains("before any new migration"),
        "{err}"
    );
}

#[test]
fn sandbox_refuses_tests_that_rebuild_the_database() {
    // The tests empty the file and migrate it again from the base chain, as Django without --keepdb does.
    let test = r#"python3 -c 'import os; open(os.environ[\"D1_PATH\"], \"w\").close()' && python3 apply.py && python3 old_app.py"#;
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", test),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG813") && err.contains("rebuilt the database"),
        "{err}"
    );
    // The schema diff's error survives the tests that proved nothing.
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", test),
        "ALTER TABLE users DROP COLUMN legacy;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("MG201"), "{out}");
    assert!(err.contains("rebuilt the database"), "{err}");
}

#[test]
fn sandbox_catches_a_data_migration_that_deletes_rows() {
    // The seed leaves a user behind, as production would have one; the migration deletes it.
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo(&seeded, "DELETE FROM users;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG105")
            && out.contains("main.users")
            && out.contains("1 rows before the migrations, 0 after"),
        "{out}"
    );
}

#[test]
fn sandbox_counts_the_rows_the_old_tests_wrote_without_a_seed() {
    // No seed: the base tests' own user is the row the migration deletes. Their rows used to be put back unseen.
    let committing = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
con.execute("INSERT INTO users (id, email) VALUES (1, 'a@b.c')")
con.commit()
print(con.execute("SELECT id, email, legacy FROM users").fetchall())
"#;
    let r = sandbox_repo_with(SANDBOX_TOML, committing, "DELETE FROM users;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG105")
            && out.contains("main.users")
            && out.contains("1 rows before the migrations, 0 after"),
        "{out}"
    );
    // The head tests still start from the seeded database, migrated again: a migration that keeps the base tests'
    // row must not make the same fixed-id insert collide with it.
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        committing,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG810"), "{out}");
}

#[test]
fn sandbox_says_lost_data_was_not_checked_when_no_table_holds_rows() {
    // Neither a seed nor the tests write a row, so a migration deleting data would show nothing: say so.
    let reader = r#"import os, sqlite3
print(sqlite3.connect(os.environ["D1_PATH"]).execute("SELECT id, email, legacy FROM users").fetchall())
"#;
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        reader,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("note    MG801") && out.contains("no table holds a row"),
        "{out}"
    );
    // With a seed there are rows to protect, and no such note.
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo_with(
        &seeded,
        reader,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("no table holds a row"), "{out}");
}

#[test]
fn sandbox_catches_a_rebuild_that_cascade_deletes_children() {
    // drizzle-orm#4938: SQLite's copy-and-swap rebuild of a parent drops it, and ON DELETE CASCADE empties the child.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE);";
    let rebuild = "CREATE TABLE users_new (id INTEGER PRIMARY KEY, email TEXT, legacy TEXT);
INSERT INTO users_new SELECT id, email, legacy FROM users;
DROP TABLE users;
ALTER TABLE users_new RENAME TO users;";
    let config = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo_full(&config, OLD_APP, first, rebuild);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        !out.contains("MG106"),
        "lost rows are reported once, not again per column: {out}"
    );
    assert!(
        out.contains("MG105")
            && out.contains("main.posts")
            && out.contains("1 rows before the migrations, 0 after"),
        "{out}"
    );
}

/// A shop whose head version writes order statuses through its tests: `wrote` is the status head writes (`archived`
/// is one base has never heard of); base's readback loads every order and refuses a status it does not know.
fn rollback_repo(wrote: Option<&str>) -> Repo {
    let app = |status: Option<&str>| match status {
        Some(s) => format!(
            "import os, sqlite3\nc = sqlite3.connect(os.environ[\"D1_PATH\"])\nc.execute(\"INSERT INTO orders (status) VALUES ('{s}')\")\nc.commit()\n"
        ),
        None => "pass\n".to_string(),
    };
    let r = Repo::new();
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace("test = ", "readback = \"python3 readback.py\"\ntest = "),
    );
    r.write("apply.py", APPLY);
    r.write("old_app.py", &app(Some("open")));
    r.write(
        "readback.py",
        "import os, sqlite3, sys\nfor (s,) in sqlite3.connect(os.environ[\"D1_PATH\"]).execute(\"SELECT status FROM orders\"):\n    if s not in (\"open\", \"closed\"):\n        sys.exit(f\"unknown status {s!r}\")\n",
    );
    r.write(
        "migrations/0001_init.sql",
        "CREATE TABLE orders (id INTEGER PRIMARY KEY, status TEXT NOT NULL);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "ALTER TABLE orders ADD COLUMN note TEXT;",
    );
    r.write("old_app.py", &app(wrote));
    r.commit("change");
    r
}

/// The sandbox with no tests: what a schema diff and a contract marker alone would let through.
fn untested() -> String {
    SANDBOX_TOML.replace("test = \"python3 old_app.py\"\n", "")
}

/// SANDBOX_TOML without its `[sandbox]` section.
fn no_sandbox() -> String {
    SANDBOX_TOML.split("[sandbox]").next().unwrap().to_string()
}

#[test]
fn a_change_that_removes_its_own_checks_is_an_error_unless_accepted_with_a_reason() {
    let drop = "ALTER TABLE users DROP COLUMN legacy;";
    let safe = "ALTER TABLE users ADD COLUMN nickname TEXT;";
    let change = |migration: &str, config: &str| {
        let r = sandbox_repo(SANDBOX_TOML, migration);
        r.write("migate.toml", config);
        r.commit("settings");
        r
    };
    let said = |out: &str, object: &str| {
        out.lines().any(|l| {
            l.starts_with(&format!("error   MG801  {object}")) && l.contains("this change removes")
        })
    };
    // The whole section, then only the old version's tests: with a migration that breaks, or with a safe one.
    for (config, object) in [(no_sandbox(), "sandbox"), (untested(), "sandbox.test")] {
        for migration in [drop, safe] {
            let (code, out, err) = sandbox_check(&change(migration, &config), &[]);
            assert_eq!(code, 2, "{object}, {migration}: {out}{err}");
            assert!(said(&out, object), "{object}, {migration}: {out}");
        }
        // Meant, with a reason on a line this change adds.
        let marker =
            format!("# migate: contract not-checked {object} -- the data moved elsewhere\n");
        let (code, out, err) = sandbox_check(&change(safe, &format!("{marker}{config}")), &[]);
        assert_eq!(code, 0, "{object}: {out}{err}");
        assert!(
            out.contains("accepted by the contract at migate.toml:1: the data moved elsewhere"),
            "{out}"
        );
        // Without one, the marker is refused, and the removal stands.
        let (code, out, _) = sandbox_check(
            &change(
                safe,
                &format!("# migate: contract not-checked {object}\n{config}"),
            ),
            &[],
        );
        assert_eq!(code, 2, "{out}");
        assert!(out.contains("MG901") && said(&out, object), "{out}");
    }
    // A marker an earlier change left behind accepts nothing new.
    let old = format!("# migate: contract not-checked sandbox -- an older reason\n{SANDBOX_TOML}");
    let r = sandbox_repo(&old, safe);
    r.write("migate.toml", old.split("[sandbox]").next().unwrap());
    r.commit("settings");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(said(&out, "sandbox"), "{out}");
    // The report points at the settings, not at the ledger.
    let out = change(safe, &no_sandbox()).migate(&["check", "--format", "sarif"]);
    let sarif: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let removed = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["level"] == "error")
        .unwrap();
    assert_eq!(
        removed["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "migate.toml"
    );
    // Under --strict it is said once.
    let r = change(safe, &no_sandbox());
    let out = r.migate(&["check", "--strict"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert_eq!(text.matches("MG801  sandbox ").count(), 1, "{text}");
}

#[test]
fn a_removed_check_is_found_in_a_named_settings_file_and_not_blamed_on_an_older_branch() {
    // The settings file --config names, in a folder of its own.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    new_on_main(&r, "ci/gate.toml", SANDBOX_TOML);
    let check = || {
        let out = r.migate(&["check", "--config", "ci/gate.toml"]);
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    assert_eq!(check().0, Some(0));
    r.write("ci/gate.toml", &no_sandbox());
    r.commit("settings");
    let (code, out) = check();
    assert_eq!(code, Some(2), "{out}");
    assert!(
        out.contains("this change removes [sandbox] from ci/gate.toml"),
        "{out}"
    );

    // A branch opened before main gained its [sandbox] removed nothing.
    let r = sandbox_repo(&no_sandbox(), "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.git(&["checkout", "-q", "main"]);
    r.write("migate.toml", SANDBOX_TOML);
    r.commit("adopt the sandbox");
    r.git(&["checkout", "-q", "pr"]);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("this change removes"), "{out}");
}

#[test]
fn a_base_that_is_the_change_itself_in_the_settings_is_an_error() {
    // The change updates its test too, so the old version's tests and the schema both agree with themselves.
    for (base, itself) in [
        ("HEAD", true),
        ("@", true),
        ("HEAD~0", true),
        ("main", false),
        ("HEAD~1", false),
    ] {
        let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
        r.write(
            "migate.toml",
            &SANDBOX_TOML.replace("\"main\"", &format!("{base:?}")),
        );
        r.git(&["commit", "-q", "--amend", "-am", "change"]);
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, if itself { 2 } else { 0 }, "{base}: {out}{err}");
        assert_eq!(
            out.lines()
                .any(|l| l.starts_with("error   MG801  base") && l.contains("the change itself")),
            itself,
            "{base}: {out}"
        );
    }
}

#[test]
fn dropping_a_column_the_old_code_still_queries_is_an_error_a_marker_cannot_accept() {
    // GitHub, Aug 2025: dropped on purpose, the drop accepted, while the running code still read the column.
    let drop = "-- migate: contract drop-column users.legacy -- the app stopped writing it\nALTER TABLE users DROP COLUMN legacy;";
    let r = sandbox_repo(&untested(), drop);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG212  main.users.legacy") && out.contains("old_app.py:"),
        "{out}"
    );
    assert!(
        out.contains("accepted by the contract"),
        "the drop itself was accepted: {out}"
    );
}

#[test]
fn dropping_an_index_the_old_code_hints_is_an_error_and_an_unserved_one_a_warning() {
    // Wikimedia, 2017: an index replaced while the running code forced it by name, and those queries failed.
    let first = format!("{INIT}\nCREATE INDEX users_email ON users(email);");
    let hinted = OLD_APP_WITHOUT_LEGACY.replace("FROM users", "FROM users INDEXED BY users_email");
    let drop = "DROP INDEX users_email;";
    let r = sandbox_repo_full(&untested(), &hinted, &first, drop);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG403  main.users.users_email") && out.contains("old_app.py:4"),
        "{out}"
    );
    // Nothing names it and nothing else serves its queries: a warning.
    let r = sandbox_repo_full(&untested(), OLD_APP_WITHOUT_LEGACY, &first, drop);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG402  main.users.users_email") && !out.contains("MG403"),
        "{out}"
    );
    // A wider index on the same leading column takes over: a note.
    let swap = format!("CREATE INDEX users_email_id ON users(email, id);\n{drop}");
    let r = sandbox_repo_full(&untested(), OLD_APP_WITHOUT_LEGACY, &first, &swap);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("note    MG402  main.users.users_email")
            && out.contains("users_email_id starts with"),
        "{out}"
    );
}

#[test]
fn strict_fails_a_dropped_index_nothing_replaces_unless_accepted() {
    let first = format!("{INIT}\nCREATE INDEX users_email ON users(email);");
    let check = |drop: &str| {
        let config = untested().replace("[sandbox]", "strict = true\n[sandbox]");
        sandbox_check(
            &sandbox_repo_full(&config, OLD_APP_WITHOUT_LEGACY, &first, drop),
            &[],
        )
        .1
    };
    let out = check("DROP INDEX users_email;");
    assert!(
        out.contains("error   MG402  main.users.users_email") && out.contains("(--strict)"),
        "{out}"
    );
    // Reviewed and accepted with a reason, or served by a wider index: a note, strict or not.
    for drop in [
        "-- migate: contract drop-index users.users_email -- no query filters by email since v42\nDROP INDEX users_email;",
        "CREATE INDEX users_email_id ON users(email, id);\nDROP INDEX users_email;",
    ] {
        let out = check(drop);
        assert!(
            out.contains("note    MG402  main.users.users_email"),
            "{out}"
        );
    }
}

#[test]
fn postgres_strict_fails_on_locks_and_rewrites() {
    let check = |change: &str, args: &[&str]| {
        let r = pg_grants_repo(change);
        r.record("wrangler-d1", &["0001_init.sql"]);
        r.git(&["branch", "-f", "main", "pr~1"]);
        let out = r.migate(&[&["check"], args].concat());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let index = "create index users_email on users (email);";
    let found = |out: &str, level: &str, rule: &str| {
        out.lines()
            .any(|l| l.starts_with(level) && l.contains(rule) && l.contains("public.users"))
    };
    for (rule, change) in [
        ("MG411", "alter table users add column nickname text;"),
        ("MG414", index),
        (
            "MG412",
            "set lock_timeout = '5s';\nalter table users add column seen timestamptz default clock_timestamp();",
        ),
        (
            "MG206",
            "set lock_timeout = '5s';\nalter table users alter column id type bigint;",
        ),
    ] {
        let plain = check(change, &[]);
        assert!(found(&plain, "warning", rule), "{rule}: {plain}");
        let strict = check(change, &["--strict"]);
        assert!(found(&strict, "error", rule), "{rule}: {strict}");
    }
    // The reviewer's reason accepts it, strict or not.
    let accepted = format!(
        "set lock_timeout = '5s';\n-- migate: contract MG414 public.users -- 200 rows, built in a moment\n{index}"
    );
    let out = check(&accepted, &["--strict"]);
    assert!(found(&out, "note", "MG414"), "{out}");
}

#[test]
fn renaming_a_column_the_old_code_still_uses_is_an_error() {
    // Buildkite, 2026: a rename with the safety override added, while the running code used the old name.
    let rename = "-- migate: contract drop-column users.legacy -- renamed, safe\nALTER TABLE users RENAME COLUMN legacy TO archived;";
    let r = sandbox_repo(&untested(), rename);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG212  main.users.legacy"), "{out}");
}

#[test]
fn a_drop_after_the_code_stopped_using_the_column_passes() {
    // Proper expand/contract: the version still serving traffic no longer names the column.
    let drop = "-- migate: contract drop-column users.legacy -- unused since the last release\nALTER TABLE users DROP COLUMN legacy;";
    let r = sandbox_repo_with(&untested(), OLD_APP_WITHOUT_LEGACY, drop);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG212"), "{out}");
}

#[test]
fn a_project_names_where_it_keeps_its_history() {
    // As dbmate's --migrations-table: the history lives in a table the migrator's file does not name.
    let r = Repo::new();
    r.write("migate.toml", SANDBOX_TOML);
    r.write(
        "apply.py",
        &APPLY.replace("d1_migrations", "release_history"),
    );
    r.write("old_app.py", OLD_APP);
    r.write("migrations/0001_init.sql", INIT);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "the migrator's own table is not there: {out}{err}");
    assert!(err.contains("MG804"), "{err}");
    r.write(
        "migate.toml",
        &format!("history_query = \"SELECT name FROM release_history\"\n{SANDBOX_TOML}"),
    );
    r.commit("say where");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn rows_the_new_version_writes_that_the_old_cannot_read_are_an_error() {
    let (code, out, err) = sandbox_check(&rollback_repo(Some("archived")), &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG812") && out.contains("unknown status 'archived'"),
        "{out}"
    );
}

#[test]
fn rows_the_old_version_reads_pass_and_no_rows_is_said() {
    let (code, out, err) = sandbox_check(&rollback_repo(Some("closed")), &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG812"), "{out}");
    let (code, out, err) = sandbox_check(&rollback_repo(None), &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("note    MG812") && out.contains("left no rows to read back"),
        "{out}"
    );
}

const REBUILD_USERS: &str =
    "CREATE TABLE users_new (id INTEGER PRIMARY KEY, email TEXT, legacy TEXT);
INSERT INTO users_new SELECT id, email, legacy FROM users;
DROP TABLE users;
ALTER TABLE users_new RENAME TO users;";

#[test]
fn a_rebuilt_parent_of_cascading_children_is_an_error_without_any_rows() {
    // drizzle-orm#4938 with no seed: the old tests write no posts, so no row is there to be lost and counted.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE);";
    let r = sandbox_repo_full(SANDBOX_TOML, OLD_APP, first, REBUILD_USERS);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG104  main.users")
            && out.contains("deletes every row of main.posts (ON DELETE CASCADE)"),
        "{out}"
    );
    assert!(!out.contains("MG105"), "no row was there to lose: {out}");
}

#[test]
fn a_rebuild_whose_cascading_child_is_dropped_too_is_not_a_cascade() {
    // Seen on a real migration: the parent recreated and its only child dropped in the same change; no child is left
    // to lose rows (the drop itself is MG101).
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE);";
    let both = format!("DROP TABLE posts;\n{REBUILD_USERS}");
    let r = sandbox_repo_full(SANDBOX_TOML, OLD_APP, first, &both);
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(
        out.contains("MG101") && !out.contains("MG104"),
        "{out}{err}"
    );
}

#[test]
fn a_rebuild_without_cascading_children_passes() {
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users);";
    let r = sandbox_repo_full(SANDBOX_TOML, OLD_APP, first, REBUILD_USERS);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG104"), "{out}");
}

#[test]
fn migrations_come_from_git_not_from_ignored_folders() {
    let r = Repo::new();
    r.write(".gitignore", "env/\n");
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id INTEGER);");
    // A virtualenv's packages ship their own migrations; a CI checkout never has them.
    r.write(
        "env/lib/site-packages/pkg/migrations/0002_pkg.sql",
        "CREATE TABLE b (id INTEGER);",
    );
    r.commit("init");
    // A new migration, not yet added to git, is the project's own and is listed.
    r.write("migrations/0003_new.sql", "CREATE TABLE c (id INTEGER);");
    let out = r.record("wrangler-d1", &["--all"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("0001_init.sql") && text.contains("0003_new.sql"),
        "{text}"
    );
    assert!(!text.contains("0002_pkg.sql"), "{text}");
}

#[test]
fn payload_seed_files_are_not_migrations() {
    let r = Repo::new();
    r.write(
        "src/migrations/20240101_000000_init.ts",
        "export async function up() {}\n",
    );
    r.write(
        "src/seed/20240101_000000_demo_data.ts",
        "export const demo = [];\n",
    );
    r.commit("init");
    let out = r.record("payload", &["--all"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("20240101_000000_init") && !text.contains("demo_data"),
        "{text}"
    );
}

/// A base version that no longer reads or writes `legacy` (Rails' ignored_columns, done in an earlier release).
const OLD_APP_WITHOUT_LEGACY: &str = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
con.execute("INSERT INTO users (email) VALUES ('a@b.c')")
print(con.execute("SELECT id, email FROM users").fetchall())
"#;

const DROP_WITH_CONTRACT: &str = "-- migate: contract drop-column users.legacy -- unused since v42 (ignored_columns)\nALTER TABLE users DROP COLUMN legacy;";

#[test]
fn a_contract_accepts_an_intended_drop_the_old_version_no_longer_uses() {
    // A marker in a migration already merged does not count (it would be stale here, and fail).
    let first =
        format!("{INIT}\n-- migate: contract drop-column users.gone -- an old release's marker");
    let r = sandbox_repo_full(
        SANDBOX_TOML,
        OLD_APP_WITHOUT_LEGACY,
        &first,
        DROP_WITH_CONTRACT,
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("MG201")
            && out.contains("accepted by the contract at migrations/0002_change.sql:1"),
        "{out}"
    );
    assert!(
        out.contains("unused since v42") && !out.contains("MG901"),
        "{out}"
    );
}

#[test]
fn a_contract_cannot_cover_a_column_the_old_version_still_uses() {
    let r = sandbox_repo(SANDBOX_TOML, DROP_WITH_CONTRACT);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG810"),
        "the tests' evidence stands: {out}"
    );
}

#[test]
fn a_contract_without_a_reason_or_matching_nothing_fails() {
    for second in [
        "-- migate: contract drop-column users.legacy\nALTER TABLE users DROP COLUMN legacy;",
        "-- migate: contract drop-column users.nickname -- stale\nALTER TABLE users DROP COLUMN legacy;",
    ] {
        let r = sandbox_repo_with(SANDBOX_TOML, OLD_APP_WITHOUT_LEGACY, second);
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 2, "{second}: {out}{err}");
        assert!(out.contains("error   MG901"), "{second}: {out}");
    }
}

/// git without the variables a hook exports (the same list as `src/git.rs`): under `git commit -a` they point at the
/// hook's repository and its temporary index, so a test's clone or add would write into it.
fn git_cmd() -> Command {
    let mut cmd = Command::new("git");
    for v in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
    ] {
        cmd.env_remove(v);
    }
    cmd
}

fn worktrees(r: &Repo) -> usize {
    let list = git_cmd()
        .arg("-C")
        .arg(&r.dir)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&list.stdout)
        .matches("worktree ")
        .count()
}

fn run_folders(pid: u32) -> usize {
    let prefix = format!("run-{pid}-");
    fs::read_dir(std::env::temp_dir().join("migate"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .count()
}

#[test]
fn an_interrupted_sandbox_run_stops_its_command_and_removes_everything() {
    // The setup command is slow; it would leave a file behind if it outlived the interrupt.
    // `{dir}` is the run's database folder, removed with the run, so the file lands in the repository instead.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (started, late) = (r.dir.join("started"), r.dir.join("late"));
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace(
            "test = ",
            &format!(
                "setup = \"touch {} && sleep 2 && touch {}\"\ntest = ",
                started.display(),
                late.display()
            ),
        ),
    );
    r.commit("slow setup");
    let child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("check")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Interrupt only once the slow command runs, or there is nothing for the handler to stop.
    for _ in 0..200 {
        if started.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(started.exists(), "the setup command never started");
    assert_eq!(
        worktrees(&r),
        3,
        "both checkouts exist before the interrupt"
    );
    let pid = child.id();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("interrupted"));
    assert_eq!(worktrees(&r), 1);
    assert_eq!(run_folders(pid), 0);
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!late.exists(), "the setup command outlived the interrupt");
}

#[test]
fn a_run_past_its_time_limit_stops_its_command_and_removes_everything() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let late = r.dir.join("late");
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace(
            "test = ",
            &format!(
                "timeout = \"2s\"\nsetup = \"sleep 6 && touch {}\"\ntest = ",
                late.display()
            ),
        ),
    );
    r.commit("slow setup");
    let started = std::time::Instant::now();
    let child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("check")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(
        err.contains("passed its time limit of 2s ([sandbox] timeout)"),
        "{err}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(6),
        "{err}"
    );
    assert_eq!(worktrees(&r), 1);
    assert_eq!(run_folders(pid), 0);
    std::thread::sleep(std::time::Duration::from_secs(6));
    assert!(!late.exists(), "the setup command outlived the time limit");
}

#[test]
fn a_run_stops_its_command_without_a_kill_command() {
    // Slim images ship only the shell's builtin kill: a failing `kill` first on PATH stands for that.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let late = r.dir.join("late");
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace(
            "test = ",
            &format!(
                "timeout = \"2s\"\nsetup = \"sleep 6 && touch {}\"\ntest = ",
                late.display()
            ),
        ),
    );
    r.commit("slow setup");
    let bin = r.dir.join("no-kill");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("kill"), "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(
        bin.join("kill"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert_eq!(code, 3, "{out}{err}");
    std::thread::sleep(std::time::Duration::from_secs(6));
    assert!(!late.exists(), "the setup command outlived the time limit");
}

#[test]
fn a_time_limit_that_is_not_a_duration_is_refused() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace("test = ", "timeout = \"ten minutes\"\ntest = "),
    );
    r.commit("bad timeout");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        format!("{out}{err}").contains(
            "[sandbox] timeout: \"ten minutes\" is not a duration such as 90s, 30m or 2h"
        ),
        "{out}{err}"
    );
}

#[test]
fn a_run_cleans_up_what_a_killed_run_left_behind() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    // What `kill -9` leaves: a run folder of a process that no longer exists, holding a registered worktree.
    let dead = 4_294_967; // above any pid_max
    // A temp folder of its own: every other test's run sweeps dead runs' folders out of the shared one, and could take
    // this one before or while it is built.
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let own_tmp = std::env::temp_dir().join(format!("migate-sweep-test-{unique}"));
    let _gone = Gone(own_tmp.clone());
    fs::create_dir_all(&own_tmp).unwrap();
    let left = own_tmp.join("migate").join(format!("run-{dead}-1"));
    r.git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        &left.join("base").to_string_lossy(),
        "main",
    ]);
    assert_eq!(worktrees(&r), 2);
    let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!left.exists(), "the dead run's folder is still there");
    assert_eq!(worktrees(&r), 1);
}

#[test]
fn sqlite_a_migration_whose_result_depends_on_the_time_zone_is_mg108() {
    // SQLite's localtime reads TZ: a fixed UTC time turned local differs by zone, not by clock.
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo(
        &seeded,
        "ALTER TABLE users ADD COLUMN day TEXT; UPDATE users SET day = datetime('2026-03-29 01:30', 'localtime');",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG108") && l.contains("main.users.day")),
        "{out}"
    );
    let r = sandbox_repo(
        &seeded,
        "ALTER TABLE users ADD COLUMN day TEXT; UPDATE users SET day = datetime('2026-03-29 01:30');",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(
        code != 3 && !out.lines().any(|l| l.contains("MG108")),
        "{out}{err}"
    );
}

#[test]
fn sqlite_commands_run_in_utc_or_the_zone_production_runs() {
    // SQLite's localtime follows the process's TZ, so the commands get production's zone, UTC when unstated.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let seen = r.dir.join("zone");
    r.write(
        "old_app.py",
        &format!(
            "import os\nopen({:?}, 'a').write(os.environ.get('TZ', '-') + '\\n')\n{OLD_APP}",
            seen.to_string_lossy()
        ),
    );
    on_main(&r, "record the zone");
    for (toml, zone) in [
        (SANDBOX_TOML.to_string(), "UTC"),
        (
            format!("{SANDBOX_TOML}time_zone = \"Asia/Tokyo\"\n"),
            "Asia/Tokyo",
        ),
    ] {
        r.write("migate.toml", &toml);
        r.git(&["commit", "-q", "--allow-empty", "-am", "zone"]);
        let (code, out, err) = sandbox_check(&r, &[("TZ", "Pacific/Auckland")]);
        assert_eq!(code, 0, "{out}{err}");
        let text = fs::read_to_string(&seen).unwrap_or_default();
        assert!(
            !text.is_empty() && text.lines().all(|l| l == zone),
            "{text}"
        );
        let _ = fs::write(&seen, "");
    }
}

#[test]
fn a_url_a_command_prints_reaches_no_report_with_its_password() {
    const SECRET: &str = "hunter2-not-real";
    let shout = format!("echo postgres://app:{SECRET}@db.example/app; exit 1");
    // Before any migration the base tests fail: the run cannot check, and says why with their output.
    let early = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", &shout),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    // After one, the old version fails on the migrated database: its output is in the MG810 finding.
    let late = sandbox_repo(
        &SANDBOX_TOML.replace(
            "python3 old_app.py",
            &format!("python3 old_app.py || {{ {shout}; }}"),
        ),
        "ALTER TABLE users DROP COLUMN legacy;",
    );
    // A migrate command that fails at the base: retried once, its output in the progress line, then could not check.
    let setup = sandbox_repo(
        &SANDBOX_TOML.replace("python3 apply.py", &shout),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    for (r, code) in [(&early, 3), (&late, 2), (&setup, 3)] {
        for format in ["text", "json", "sarif"] {
            let out = r.migate(&["check", "--format", format]);
            let all = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(out.status.code(), Some(code), "{format}: {all}");
            assert!(
                all.contains("***@db.example") && !all.contains(SECRET),
                "{format}: {all}"
            );
        }
    }
}

#[test]
fn a_password_a_command_prints_as_a_parameter_reaches_no_report() {
    const SECRET: &str = "hunter2-not-real";
    for printed in [
        format!("postgres://db.example/app?user=u&password={SECRET}&sslmode=require"),
        format!("host=db.example password={SECRET} dbname=app"),
        format!("host=db.example password='{SECRET} and more' dbname=app"),
        format!("PGPASSWORD={SECRET}"),
        format!("libsql://db.example?authToken={SECRET}"),
    ] {
        let shout = format!("echo \"{printed}\" >&2; exit 1");
        let r = sandbox_repo(
            &SANDBOX_TOML.replace("python3 old_app.py", "sh shout.sh"),
            "ALTER TABLE users ADD COLUMN nickname TEXT;",
        );
        new_on_main(&r, "shout.sh", &shout);
        for args in [vec!["check"], vec!["history", "--history-command", &shout]] {
            for format in ["text", "json", "sarif"] {
                let out = r.migate(&[&args[..], &["--format", format]].concat());
                let all = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                assert_eq!(out.status.code(), Some(3), "{args:?} {format}: {all}");
                assert!(
                    all.contains("=***") && !all.contains(SECRET) && !all.contains("and more"),
                    "{args:?} {format}: {all}"
                );
            }
        }
    }
}

#[test]
fn a_live_runs_folder_is_kept_whatever_the_kill_command_says() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let own_tmp = std::env::temp_dir().join(format!("migate-alive-test-{}", std::process::id()));
    let _gone = Gone(own_tmp.clone());
    fs::create_dir_all(own_tmp.join("bin")).unwrap();
    // A `kill` that always fails stands for one that cannot run: slim images ship only the shell's builtin.
    let fake = own_tmp.join("bin/kill");
    fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut live = Command::new("sleep").arg("300").spawn().unwrap();
    // A live run of this user, and pid 1: alive, another user's, so a signal to it is refused (EPERM).
    let kept: Vec<PathBuf> = [live.id(), 1]
        .iter()
        .map(|pid| own_tmp.join("migate").join(format!("run-{pid}-0")))
        .collect();
    for dir in &kept {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("planted"), "").unwrap();
    }
    let path = format!(
        "{}:{}",
        own_tmp.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let (code, out, err) = sandbox_check(
        &r,
        &[("TMPDIR", &*own_tmp.to_string_lossy()), ("PATH", &path)],
    );
    let _ = live.kill();
    let _ = live.wait();
    assert_eq!(code, 0, "{out}{err}");
    for dir in &kept {
        assert!(
            dir.join("planted").exists(),
            "{} was removed",
            dir.display()
        );
    }
}

#[test]
fn a_killed_runs_worktree_records_are_pruned_in_its_own_repository() {
    // Two repositories, one temp folder: a run in `a` is killed while its tests run; the next run is in `b`.
    let slow = SANDBOX_TOML.replace("test = \"python3 old_app.py\"", "test = \"sleep 30\"");
    let a = sandbox_repo(&slow, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let b = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let own_tmp = std::env::temp_dir().join(format!("migate-prune-test-{}", std::process::id()));
    let _gone = Gone(own_tmp.clone());
    fs::create_dir_all(&own_tmp).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&a.dir)
        .args(["check"])
        .env("TMPDIR", &own_tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..400 {
        if worktrees(&a) >= 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child.kill().unwrap(); // SIGKILL: no handler runs
    child.wait().unwrap();
    assert!(
        worktrees(&a) >= 2,
        "a killed run leaves its worktrees registered (the precondition)"
    );
    let (code, out, err) = sandbox_check(&b, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        worktrees(&a),
        1,
        "the killed run's worktree records are still in its repository"
    );
}

#[test]
fn sandbox_finds_the_database_among_files_the_tool_writes() {
    // Like Wrangler's --persist-to folder: the database under a name migate cannot know, and a metadata.sqlite beside it.
    let config = SANDBOX_TOML
        .replace("migrate = \"python3 apply.py\"", "migrate = \"python3 apply.py && python3 -c 'import os, sqlite3; sqlite3.connect(os.environ[\\\"META\\\"]).execute(\\\"CREATE TABLE IF NOT EXISTS mf (k)\\\")'\"\ndatabase = \"{dir}/*.sqlite\"")
        .replace("env = { D1_PATH = \"{db}\" }", "env = { D1_PATH = \"{dir}/3f2a9c.sqlite\", META = \"{dir}/metadata.sqlite\" }");
    let r = sandbox_repo(&config, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("MG210"), "{out}");
}

#[test]
fn schema_findings_point_at_the_migration_that_made_them() {
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        OLD_APP_WITHOUT_LEGACY,
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    r.write(
        "migrations/0003_drop.sql",
        "-- legacy_notes stays; this drops the other one\nALTER TABLE users DROP COLUMN legacy;\n",
    );
    r.commit("drop");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("main.users.legacy (migrations/0003_drop.sql:2): column dropped"),
        "{out}"
    );
    assert!(
        out.contains("main.users.nickname (migrations/0002_change.sql:1): column added"),
        "{out}"
    );
    let json = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["check", "--format", "json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    let dropped = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["rule"] == "MG201")
        .unwrap()
        .clone();
    assert_eq!(
        (dropped["file"].as_str(), dropped["line"].as_u64()),
        (Some("migrations/0003_drop.sql"), Some(2))
    );
}

#[test]
fn a_run_that_could_not_check_still_reports_to_machines() {
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("python3 old_app.py", "true"),
        "SELECT 1;",
    );
    let run = |format: &str| {
        Command::new(env!("CARGO_BIN_EXE_migate"))
            .current_dir(&r.dir)
            .args(["check", "--format", format])
            .output()
            .unwrap()
    };
    let json = run("json");
    assert_eq!(json.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v["outcome"], "could-not-check");
    assert!(v["error"].as_str().unwrap().contains("MG813"), "{v}");
    let sarif = run("sarif");
    assert_eq!(sarif.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&sarif.stdout).unwrap();
    let invocation = &v["runs"][0]["invocations"][0];
    assert_eq!(invocation["executionSuccessful"], false);
    assert!(
        invocation["toolExecutionNotifications"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("MG813")
    );
}

#[test]
fn a_migrator_that_finds_no_migrations_has_checked_nothing() {
    // Wrangler-D1 files, checked as Rails: nothing matches, which must never read as a pass.
    let r = Repo::new();
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id INTEGER);");
    r.commit("init");
    let (code, out, err) = r.check("rails");
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("no rails migrations") && err.contains("wrangler-d1"),
        "{err}"
    );
    let out = r.record("rails", &["--all"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !r.dir.join("migate-ledger.json").exists(),
        "an empty ledger was written"
    );
}

#[test]
fn an_old_branch_migration_is_flagged_before_any_ledger_exists() {
    let r = Repo::new();
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id INTEGER);");
    r.write("migrations/0003_c.sql", "CREATE TABLE c (id INTEGER);");
    r.commit("base");
    r.git(&["checkout", "-q", "-b", "pr"]);
    // It touches table c, which 0003, run before it, created.
    r.write("migrations/0002_b.sql", "CREATE INDEX c_id ON c (id);");
    r.commit("late branch");
    let (code, out, err) = r.check("wrangler-d1");
    assert_eq!(code, 0, "Wrangler warns: {out}{err}");
    assert!(
        out.contains("warning MG004") && out.contains("0002_b.sql"),
        "{out}"
    );
    // A late migration touching nothing the ones run after it touch: run late, it meets what it would have in order.
    r.write("migrations/0002_b.sql", "CREATE TABLE b (id INTEGER);");
    r.commit("late branch, its own table");
    let (code, out, err) = r.check("wrangler-d1");
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("note    MG004  0002_b.sql")
            && out.contains("touches nothing the 1 migration(s) production ran after it touch"),
        "{out}"
    );
    // Not SQL migate can read whole: a warning, as before.
    r.write(
        "migrations/0002_b.sql",
        "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 $$ LANGUAGE sql;",
    );
    r.commit("late branch, a function");
    let (_, out, _) = r.check("wrangler-d1");
    assert!(out.contains("warning MG004"), "{out}");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["checkout", "-q", "-b", "pr2"]);
    r.write("migrations/0004_d.sql", "CREATE TABLE d (id INTEGER);");
    r.commit("in order");
    let (_, out, _) = r.check("wrangler-d1");
    assert!(!out.contains("MG004"), "{out}");
}

#[test]
fn temp_files_the_project_makes_go_with_the_run() {
    // Test runners and Wrangler write temp folders; they must not outlive the run.
    let name = format!("migate-leftover-probe-{}", std::process::id());
    let probe = format!(
        "test = '''python3 -c 'import os, tempfile; open(os.path.join(tempfile.gettempdir(), \"{name}\"), \"w\").write(\"x\")' && python3 old_app.py'''"
    );
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("test = \"python3 old_app.py\"", &probe),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        !std::env::temp_dir().join(&name).exists(),
        "a temp file the test wrote outlived the run"
    );
}

#[test]
fn a_database_the_project_keeps_inside_its_checkout_is_shared_by_base_and_head() {
    // Like a local D1 under apps/web/.wrangler: the runner takes no setting and always writes inside the checkout.
    let fixed = SANDBOX_TOML
        .replace("migrate = \"python3 apply.py\"", "migrate = \"mkdir -p state && D1_PATH=state/db.sqlite python3 apply.py\"\nshared = \"state\"\ndatabase = \"{dir}/shared/db.sqlite\"")
        .replace("env = { D1_PATH = \"{db}\" }", "env = { D1_PATH = \"{dir}/shared/db.sqlite\" }");
    let r = sandbox_repo(&fixed, "ALTER TABLE users DROP COLUMN legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG201") && out.contains("main.users.legacy"),
        "{out}"
    );
    let escaping = fixed.replace("shared = \"state\"", "shared = \"../escape\"");
    let r = sandbox_repo(&escaping, "SELECT 1;");
    let (code, _, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("must be a folder inside the project"), "{err}");
}

#[test]
fn a_project_whose_runner_refuses_late_migrations_can_say_so() {
    let r = Repo::new();
    r.write(
        "migate.toml",
        "migrator = \"wrangler-d1\"\nbase = \"main\"\nout_of_order = \"block\"\n",
    );
    r.write("migrations/0001_init.sql", "CREATE TABLE a (id INTEGER);");
    r.write("migrations/0003_c.sql", "CREATE TABLE c (id INTEGER);");
    r.commit("base");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_b.sql", "CREATE TABLE b (id INTEGER);");
    r.commit("late branch");
    let out = r.migate(&["check"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("error   MG004") && text.contains("does not allow out-of-order"),
        "{text}"
    );
    r.write(
        "migate.toml",
        "migrator = \"wrangler-d1\"\nbase = \"main\"\nout_of_order = \"maybe\"\n",
    );
    let out = r.migate(&["check"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("out_of_order"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// The sandbox run on the PostgreSQL engine: a local server per run, migrated by a small psql script.
const PG_APPLY: &str = r#"set -e
q() { psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" "$@"; }
q -c "create table if not exists d1_migrations (id serial primary key, name text unique)"
for f in migrations/*.sql; do
  n=$(basename "$f")
  [ -n "$(psql -X -A -t -d "$DATABASE_URL" -c "select 1 from d1_migrations where name = '$n'")" ] && continue
  q -f "$f"
  q -c "insert into d1_migrations (name) values ('$n')"
done
"#;

const PG_OLD_APP: &str = r#"psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -c "insert into users (email, legacy) values ('a@b.c', 'x')" -c "select id, email, legacy from users"
"#;

const PG_TOML: &str = r#"migrator = "wrangler-d1"
base = "main"
[sandbox]
engine = "postgres"
migrate = "sh apply.sh"
env = { DATABASE_URL = "{url}" }
test = "sh old_app.sh"
"#;

/// Commit what is written to `main` too, the version whose tests the sandbox runs, and keep `pr` on top of it.
fn on_main(r: &Repo, message: &str) {
    r.git(&["stash", "-q"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&["stash", "pop", "-q"]);
    r.commit(message);
    r.git(&["checkout", "-q", "pr"]);
    r.git(&["rebase", "-q", "main"]);
}

/// Add a file to `main` and keep `pr` on top of it ([`on_main`] stashes, which leaves new files out).
fn new_on_main(r: &Repo, file: &str, text: &str) {
    r.git(&["checkout", "-q", "main"]);
    r.write(file, text);
    r.commit("add a file");
    r.git(&["checkout", "-q", "pr"]);
    r.git(&["rebase", "-q", "main"]);
}

#[test]
fn postgres_sessions_run_in_utc_or_the_zone_production_runs() {
    // The machine's zone (local on a laptop, UTC on CI) must not decide what a zone-dependent statement does.
    let r = pg_repo("alter table users add column nickname text;");
    let seen = r.dir.join("zone");
    r.write(
        "old_app.sh",
        &format!(
            "printf '%s %s\\n' \"$(psql -XAtc 'show timezone' -d \"$DATABASE_URL\")\" \"$TZ\" >> {}\n{PG_OLD_APP}",
            seen.display()
        ),
    );
    on_main(&r, "record the zone");
    let zones = |toml: &str| {
        r.write("migate.toml", toml);
        r.git(&["commit", "-q", "--allow-empty", "-am", "zone"]);
        let _ = fs::write(&seen, "");
        let (code, out, err) = sandbox_check(&r, &[("TZ", "Pacific/Auckland")]);
        assert_eq!(code, 0, "{out}{err}");
        fs::read_to_string(&seen).unwrap()
    };
    let every = |text: String, zone: &str| {
        assert!(
            !text.is_empty() && text.lines().all(|l| l == format!("{zone} {zone}")),
            "{text}"
        );
    };
    every(zones(PG_TOML), "UTC");
    every(
        zones(&format!("{PG_TOML}time_zone = \"Asia/Tokyo\"\n")),
        "Asia/Tokyo",
    );
    every(
        zones(&format!(
            "{PG_TOML}settings = {{ timezone = \"America/St_Johns\" }}\n"
        )),
        "America/St_Johns",
    );
}

fn pg_repo(second: &str) -> Repo {
    pg_repo_from(
        "create table users (id serial primary key, email text not null, legacy text);",
        second,
    )
}

fn pg_repo_from(first: &str, second: &str) -> Repo {
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write("old_app.sh", PG_OLD_APP);
    r.write("migrations/0001_init.sql", first);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    r
}

#[test]
fn postgres_a_migration_whose_result_depends_on_the_time_zone_is_mg108() {
    let first = "create table users (id serial primary key, email text not null, legacy text, \
                 at timestamp default '2026-03-29 01:30');";
    let seeded = |second: &str| {
        let r = pg_repo_from(first, second);
        r.write(
            "seed.sh",
            "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email) values ('s@x'), ('t@x')\"\n",
        );
        r.write("migate.toml", &format!("{PG_TOML}seed = \"sh seed.sh\"\n"));
        on_main(&r, "seed");
        r
    };
    // A bare conversion to timestamptz reads each stored value in the session's zone.
    let (code, out, err) =
        sandbox_check(&seeded("alter table users alter at type timestamptz;"), &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG108")
            && l.contains("public.users.at")),
        "{out}"
    );
    // An explicit zone, or values that follow the clock rather than the zone: no MG108.
    for second in [
        "alter table users alter at type timestamptz using at at time zone 'UTC';",
        "alter table users add column made timestamptz default now();",
    ] {
        let (code, out, err) = sandbox_check(&seeded(second), &[]);
        assert!(code != 3 && !out.contains("MG108"), "{second}: {out}{err}");
    }
    // No tests at all: the copy is kept just before the head migrations, and the seed's rows still show it.
    let r = seeded("alter table users alter at type timestamptz;");
    r.write(
        "migate.toml",
        &format!(
            "{}seed = \"sh seed.sh\"\n",
            PG_TOML.replace("test = \"sh old_app.sh\"\n", "")
        ),
    );
    r.git(&["commit", "-q", "-am", "no tests"]);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG108")
            && l.contains("public.users.at")),
        "{out}"
    );
    // No seed: the copy migate can migrate again holds no rows, though the base tests wrote some. Said, not passed.
    let r = pg_repo_from(first, "alter table users alter at type timestamptz;");
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(
        !out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG108"))
            && out
                .lines()
                .any(|l| l.starts_with("note    MG801  time zone") && l.contains("add a `seed`")),
        "{out}{err}"
    );
}

#[test]
fn postgres_tests_that_insert_a_fixed_row_run_twice_from_the_same_rows() {
    // The copy keeps what belongs to the database itself: a setting the old tests rely on.
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        do $$ begin execute format('alter database %I set app.flag = %L', current_database(), 'on'); end $$;";
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write(
        "old_app.sh",
        "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" \
         -c \"insert into users (id, email, legacy) values (1, 'a@b.c', current_setting('app.flag'))\"\n",
    );
    r.write("migrations/0001_init.sql", first);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "alter table users add column nickname text;",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn postgres_a_sequence_set_below_its_columns_values_is_mg604() {
    let (code, out, err) = sandbox_check(
        &pg_repo(
            "insert into users (email) values ('a'), ('b');\nalter sequence users_id_seq restart with 1;",
        ),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG604")
            && l.contains("public.users_id_seq")
            && l.contains("next value 1, but public.users.id already holds up to ")),
        "{out}"
    );
    // Moved past the values the column holds: inserts still get new ones.
    let (code, out, err) = sandbox_check(
        &pg_repo(
            "insert into users (email) values ('a'), ('b');\nalter sequence users_id_seq restart with 100;",
        ),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG604"), "{out}");
}

#[test]
fn postgres_a_published_table_left_without_replica_identity_is_mg213() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table events (at timestamptz, what text);\n\
        create publication changes for table users;";
    for second in [
        "alter table users replica identity nothing;",
        "alter table users drop constraint users_pkey;",
        "alter publication changes add table events;",
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 2, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with("error")
                && l.contains("MG213")
                && l.contains("UPDATE and DELETE on it fail")),
            "{second}: {out}"
        );
    }
    // FULL identifies a row by all its columns; a publication of inserts alone needs no identity.
    for (first, second) in [
        (
            first,
            "alter table events replica identity full;\nalter publication changes add table events;",
        ),
        (
            "create table users (id serial primary key, email text not null, legacy text);\n\
             create publication changes for table users with (publish = 'insert');",
            "alter table users replica identity nothing;",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(!out.contains("MG213"), "{second}: {out}");
    }
    // Published by its root, a partitioned table is judged by each partition's identity, not the root's.
    let partitioned = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table m (id int, v text) partition by range (id);\n\
        create table m1 partition of m for values from (0) to (100);\n\
        alter table m1 replica identity full;\n";
    let by_root = "create publication roots for table m with (publish_via_partition_root = true);";
    let (code, out, err) = sandbox_check(
        &pg_repo_from(
            &format!("{partitioned}{by_root}"),
            "create table m2 partition of m for values from (100) to (200);",
        ),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG213") && l.contains("public.m2")),
        "{out}"
    );
    let (code, out, err) = sandbox_check(&pg_repo_from(partitioned, by_root), &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG213"), "{out}");
}

#[test]
fn postgres_a_table_its_subscribers_receive_less_of_is_mg214() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        alter table users replica identity full;\n\
        create table events (id int primary key);\n\
        create publication changes for table users, events;";
    for (second, says) in [
        (
            "alter publication changes drop table users;",
            "left publication changes: its subscribers stop receiving its changes",
        ),
        (
            "alter table users replica identity default;",
            "replica identity no longer FULL",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with("warning")
                && l.contains("MG214")
                && l.contains("public.users")
                && l.contains(says)),
            "{second}: {out}"
        );
    }
    // Added to a second publication, or dropped (which MG101 reports): no table still there is narrowed.
    for second in [
        "create publication more for table users;",
        "drop table events;",
    ] {
        let (_, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert!(!out.contains("MG214"), "{second}: {out}{err}");
    }
}

#[test]
fn postgres_changes_squawk_alone_used_to_catch_are_warnings() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table orders (id serial primary key, user_id int references users(id));\n\
        create type mood as enum ('sad', 'ok');";
    let warned = |second: &str, rule: &str| {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        let hit = out
            .lines()
            .any(|l| l.starts_with("warning") && l.contains(rule));
        (code, hit, format!("{second}: {out}{err}"))
    };
    for (second, rule) in [
        (
            "alter table users alter column email drop not null;",
            "MG219",
        ),
        (
            "alter table orders drop constraint orders_user_id_fkey;",
            "MG304",
        ),
        ("begin;\nalter table users add column note text;", "MG808"),
        ("alter type mood add value 'happy';", "MG605"),
        ("alter table users add column props json;", "MG220"),
    ] {
        let (code, hit, said) = warned(second, rule);
        assert!(code == 0 && hit, "{said}");
    }
    // The key's column dropped too (MG201 reports it), a committed transaction, jsonb: none of these warnings.
    for (second, rule) in [
        ("alter table orders drop column user_id;", "MG304"),
        (
            "begin;\nalter table users add column note text;\ncommit;",
            "MG808",
        ),
        ("alter table users add column props jsonb;", "MG220"),
    ] {
        let (_, hit, said) = warned(second, rule);
        assert!(!hit, "{said}");
    }
}

#[test]
fn postgres_a_published_table_sending_a_new_column_is_mg218() {
    let users = "create table users (id serial primary key, email text not null, legacy text);\n";
    let warned = |first: &str, second: &str| {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        out.lines()
            .find(|l| l.starts_with("warning") && l.contains("MG218"))
            .map(str::to_string)
    };
    let all = format!("{users}create publication changes for table users;");
    let listed = format!("{users}create publication changes for table users (id, email);");
    let sends = |first: &str, second: &str, column: &str| {
        let line = warned(first, second);
        assert!(
            line.as_deref().is_some_and(
                |l| l.contains("public.users") && l.contains(&format!("now sends {column}:"))
            ),
            "{second}: {line:?}"
        );
    };
    sends(&all, "alter table users add column note text;", "note");
    sends(
        &listed,
        "alter publication changes set table users (id, email, legacy);",
        "legacy",
    );
    // Left out of the column list, or on a table no publication sends: no subscriber receives it.
    for (first, second) in [
        (listed.as_str(), "alter table users add column note text;"),
        (users, "alter table users add column note text;"),
    ] {
        assert_eq!(warned(first, second), None, "{second}");
    }
}

#[test]
fn postgres_a_table_renamed_behind_a_view_under_its_old_name_passes() {
    // The base version's test inserts into and reads users: through the view now.
    let (code, out, err) = sandbox_check(
        &pg_repo(
            "alter table users rename to accounts;\ncreate view users as select * from accounts;",
        ),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("note")
            && l.contains("MG101")
            && l.contains("renamed to accounts")),
        "{out}"
    );
    // Dropped and created again with the same columns: the same shape, but the rows are gone.
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table notes (id int primary key, body text);\n\
        insert into notes values (1, 'a'), (2, 'b');";
    let (code, out, err) = sandbox_check(
        &pg_repo_from(
            first,
            "drop table notes;\ncreate table pages (id int primary key, body text);\n\
             create view notes as select * from pages;",
        ),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG105")
            && l.contains("public.notes")
            && l.contains("2 rows before the migrations, 0 after")),
        "{out}"
    );
}

#[test]
fn postgres_a_type_change_the_table_kept_its_storage_through_is_a_note() {
    let first = "create table users (id serial primary key, email text not null, legacy varchar(20), at timestamp);\n\
        create index users_email on users (email);";
    let mg206 = |second: &str| {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        out.lines()
            .filter(|l| l.contains("MG206"))
            .map(|l| l.split_whitespace().next().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        mg206("alter table users alter column legacy type text;"),
        ["note"]
    );
    // A rewrite, an index rebuilt for a new collation, and a change that rewrites outside a UTC session. A new
    // collation changes how values sort and compare even where nothing is rebuilt.
    for second in [
        "alter table users alter column legacy type varchar(20) collate \"C\";",
        "alter table users alter column id type bigint;",
        "alter table users alter column email type text collate \"C\";",
        "alter table users alter column at type timestamptz;",
    ] {
        assert_eq!(mg206(second), ["warning"], "{second}");
    }
    // A migration that sets its own zone decides it in production too.
    assert_eq!(
        mg206("set time zone 'UTC';\nalter table users alter column at type timestamptz;"),
        ["note"]
    );
    // With production's zone declared, the sandbox's measurement stands for it.
    for (zone, says) in [("UTC", "note"), ("Africa/Tunis", "warning")] {
        let r = pg_repo_from(first, "alter table users alter column at type timestamptz;");
        r.write(
            "migate.toml",
            &format!("{PG_TOML}settings = {{ timezone = \"{zone}\" }}\n"),
        );
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 0, "{zone}: {out}{err}");
        assert!(
            out.lines()
                .any(|l| l.starts_with(says) && l.contains("MG206")),
            "{zone}: {out}"
        );
    }
}

#[test]
fn postgres_a_foreign_key_whose_delete_action_alone_changed_is_a_warning_unless_it_can_refuse_a_delete()
 {
    let swap = |action: &str| {
        format!(
            "alter table posts drop constraint posts_user_id_fkey;\n\
             alter table posts add constraint posts_user_id_fkey foreign key (user_id) references users (id) {action};"
        )
    };
    let nullable = "alter table posts alter column user_id drop not null;\n";
    for (column, was, change, code, says) in [
        // The delete was refused; now it goes through, and takes the rows along or unlinks them.
        (
            "int",
            "on delete restrict",
            swap("on delete cascade"),
            0,
            "are now deleted with it",
        ),
        (
            "int",
            "",
            swap("on delete set null"),
            0,
            "now lose the reference",
        ),
        ("int", "on delete restrict", swap(""), 0, "is still refused"),
        // It went through already, and still does.
        (
            "int",
            "on delete set null",
            swap("on delete cascade"),
            0,
            "are now deleted with it",
        ),
        (
            "int not null",
            "on delete cascade",
            format!("{nullable}{}", swap("on delete set null")),
            0,
            "now lose the reference",
        ),
        // A delete the running app makes is refused from now on.
        (
            "int",
            "on delete cascade",
            swap("on delete restrict"),
            2,
            "can now be refused",
        ),
        (
            "int",
            "on delete set null",
            swap(""),
            2,
            "can now be refused",
        ),
        (
            "int not null",
            "on delete cascade",
            swap("on delete set null"),
            2,
            "can now be refused by public.posts.user_id",
        ),
        // More than the delete action changed.
        (
            "int",
            "on delete restrict",
            swap("on delete cascade on update cascade"),
            2,
            "foreign key changed",
        ),
    ] {
        let first = format!(
            "create table users (id serial primary key, email text not null, legacy text);\n\
             create table posts (id serial primary key, user_id {column} references users (id) {was});"
        );
        let (got, out, err) = sandbox_check(&pg_repo_from(&first, &change), &[]);
        assert_eq!(got, code, "{column} {was} -> {change}: {out}{err}");
        let level = if code == 0 { "warning" } else { "error" };
        assert!(
            out.lines().any(|l| l.starts_with(level)
                && l.contains("MG303")
                && l.contains("public.posts.posts_user_id_fkey")
                && l.contains(says)),
            "{column} {was} -> {change}: {out}"
        );
    }
}

#[test]
fn postgres_a_column_whose_writes_now_behave_differently_is_flagged_by_what_breaks() {
    // Each kept in place, so no rewrite; what the running app's writes do is what is judged.
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table items (n int not null, name text, shout text generated always as (upper(name)) stored);\n\
        create table tags (id serial primary key, label text);";
    let has = |out: &str, level: &str, rule: &str| {
        out.lines()
            .any(|l| l.starts_with(level) && l.contains(rule))
    };
    // Rows the running app inserts no longer get the computed value.
    let (code, out, err) = sandbox_check(
        &pg_repo_from(
            first,
            "alter table items alter column shout drop expression;",
        ),
        &[],
    );
    assert_ne!(code, 0, "{out}{err}");
    assert!(has(&out, "error", "MG217"), "{out}");
    // Explicit ids the running app gives are refused.
    let (code, out, err) = sandbox_check(
        &pg_repo_from(
            first,
            "alter table items alter column n add generated always as identity;",
        ),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        has(&out, "warning", "MG208") && out.contains("GENERATED ALWAYS"),
        "{out}"
    );
    // BY DEFAULT takes given values, and serial to an identity keeps the column filled.
    for second in [
        "alter table items alter column n add generated by default as identity;",
        "alter table tags alter column id drop default;\n\
         alter table tags alter column id add generated by default as identity (start 100);",
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            !has(&out, "warning", "MG208") && !out.contains("MG207") && !out.contains("MG217"),
            "{second}: {out}"
        );
    }
}

#[test]
fn postgres_a_serial_made_an_identity_warns_and_an_app_naming_its_sequence_fails_if_the_name_moved()
{
    let q =
        |sql: &str| format!("psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"{sql}\"\n");
    let (insert, nextval) = (
        q("insert into tags (label) values ('a')"),
        q("select nextval('tags_id_seq')"),
    );
    let drop_first = "alter table tags alter column id drop default;\n\
        drop sequence tags_id_seq;\n\
        alter table tags alter column id add generated by default as identity (start 100);";
    // The old sequence still holds the name, so the identity's own one is tags_id_seq1.
    let identity_first = "alter table tags alter column id drop default;\n\
        alter table tags alter column id add generated by default as identity (start 100);\n\
        drop sequence tags_id_seq;";
    for (second, app, fails) in [
        (drop_first, &insert, false),
        (drop_first, &nextval, false),
        (identity_first, &nextval, true),
    ] {
        let r = Repo::new();
        r.write("migate.toml", PG_TOML);
        r.write("apply.sh", PG_APPLY);
        r.write("old_app.sh", app);
        r.write(
            "migrations/0001_init.sql",
            "create table tags (id serial primary key, label text);",
        );
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("migrations/0002_change.sql", second);
        r.commit("change");
        let (code, out, err) = sandbox_check(&r, &[]);
        let app = format!("{second}\n{app}");
        assert!(
            out.lines().any(|l| l.starts_with("warning")
                && l.contains("MG603")
                && l.contains("now an identity column")),
            "{app}: {out}{err}"
        );
        assert_eq!(code, if fails { 2 } else { 0 }, "{app}: {out}{err}");
        assert_eq!(
            out.lines()
                .any(|l| l.starts_with("error") && l.contains("MG810")),
            fails,
            "{app}: {out}"
        );
    }
}

#[test]
fn postgres_migrations_writing_more_log_than_the_data_is_mg413() {
    let first = |rows: u32| {
        format!(
            "create table users (id serial primary key, email text not null, legacy text);\n\
             insert into users (email) select 'user' || g || '@example.com' from generate_series(1, {rows}) g;"
        )
    };
    let (code, out, err) = sandbox_check(
        &pg_repo_from(&first(30_000), "update users set legacy = 'was ' || email;"),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("warning")
            && l.contains("MG413")
            && l.contains("of write-ahead log")),
        "{out}"
    );
    // A column added writes next to nothing; a backfill of 100 rows is too little data to judge by.
    for (rows, second) in [
        (30_000, "alter table users add column note text;"),
        (100, "update users set legacy = 'was ' || email;"),
    ] {
        let (_, out, err) = sandbox_check(&pg_repo_from(&first(rows), second), &[]);
        assert!(!out.contains("MG413"), "{rows} rows, {second}: {out}{err}");
    }
}

#[test]
fn postgres_a_commit_inside_the_tools_transaction_is_mg807() {
    // dbmate runs each migrate:up section in a transaction; psql here stands in for it, recording versions the same way.
    let dbmate = |second: &str| {
        let r = Repo::new();
        r.write(
            "migate.toml",
            &PG_TOML.replace("\"wrangler-d1\"", "\"dbmate\""),
        );
        r.write(
            "apply.sh",
            r#"set -e
q() { psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" "$@"; }
q -c "create table if not exists schema_migrations (version text primary key)"
for f in migrations/*.sql; do
  v=$(basename "$f"); v=${v%%_*}
  [ -n "$(psql -X -A -t -d "$DATABASE_URL" -c "select 1 from schema_migrations where version = '$v'")" ] && continue
  q -f "$f"
  q -c "insert into schema_migrations (version) values ('$v')"
done
"#,
        );
        r.write("old_app.sh", PG_OLD_APP);
        r.write(
            "migrations/0001_init.sql",
            "-- migrate:up\ncreate table users (id serial primary key, email text not null, legacy text);\n-- migrate:down\n",
        );
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("migrations/0002_change.sql", second);
        r.commit("change");
        r
    };
    let body = "begin;\nalter table users add column note text;\ncommit;\n-- migrate:down\n";
    let (code, out, err) = sandbox_check(&dbmate(&format!("-- migrate:up\n{body}")), &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("warning")
            && l.contains("MG807")
            && l.contains("0002_change.sql:4")
            && l.contains("COMMIT ends the transaction dbmate runs this migration in")),
        "{out}"
    );
    // Opted out of dbmate's transaction, or a tool that runs none: nothing to end.
    let (_, out, err) = sandbox_check(
        &dbmate(&format!("-- migrate:up transaction:false\n{body}")),
        &[],
    );
    assert!(!out.contains("MG807"), "{out}{err}");
    let (_, out, err) = sandbox_check(
        &pg_repo("begin;\nalter table users add column note text;\ncommit;"),
        &[],
    );
    assert!(!out.contains("MG807"), "{out}{err}");
}

#[test]
fn postgres_attaching_or_detaching_a_partition_is_mg216() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table events (at date not null, what text) partition by range (at);\n\
        create table events_2025 partition of events for values from ('2025-01-01') to ('2026-01-01');\n\
        create table events_2026 (at date not null, what text);\n\
        insert into events_2026 select date '2026-01-01' + g % 300, 'x' from generate_series(1, 1000) g;\n\
        create table events_2027 (at date not null, what text,\n\
          constraint bound check (at >= '2027-01-01' and at < '2028-01-01'));";
    let line = |out: &str, level: &str, says: &str| {
        out.lines()
            .any(|l| l.starts_with(level) && l.contains("MG216") && l.contains(says))
    };
    // Attached, the table and its rows are still there: no MG101, no MG801.
    for (second, level, says) in [
        (
            "alter table events attach partition events_2026 for values from ('2026-01-01') to ('2027-01-01');",
            "warning",
            "scans every row of public.events_2026",
        ),
        (
            "alter table events attach partition events_2027 for values from ('2027-01-01') to ('2028-01-01');",
            "note",
            "attached as a partition of public.events",
        ),
        (
            "alter table events detach partition events_2025;",
            "warning",
            "queries on public.events no longer see its rows",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(line(&out, level, says), "{second}: {out}");
        // No "not checked", the missing ledger's note aside (these fixtures keep no ledger).
        let unchecked = out
            .lines()
            .any(|l| l.contains("MG801") && !l.contains("no ledger"));
        assert!(!out.contains("MG101") && !unchecked, "{second}: {out}");
    }
    // A column added to a partitioned table: one lock warning, the parent's, not one per partition.
    let (_, out, err) = sandbox_check(
        &pg_repo_from(first, "alter table events add column note text;"),
        &[],
    );
    assert_eq!(out.matches("MG411").count(), 1, "{out}{err}");
    assert!(out.contains("MG411  public.events "), "{out}");
}

#[test]
fn postgres_a_table_the_migrations_rewrote_is_mg412() {
    for second in [
        "vacuum full users;",
        "alter table users add column seen timestamptz default clock_timestamp();",
    ] {
        let (code, out, err) = sandbox_check(&pg_repo(second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with("warning")
                && l.contains("MG412")
                && l.contains("public.users")
                && l.contains("rewritten")),
            "{second}: {out}"
        );
    }
    // A default PostgreSQL stores once, a new index, a type changed in place: the table keeps its files. A rewrite
    // MG206 already names is not reported twice.
    for second in [
        "alter table users alter column id type bigint;",
        "alter table users add column seen timestamptz default now();",
        "create index users_email on users (email);",
        "alter table users alter column legacy type text collate \"C\";",
    ] {
        let (code, out, err) = sandbox_check(&pg_repo(second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(!out.contains("MG412"), "{second}: {out}");
    }
    // A narrowing type change rewrites the table too; its own error says so.
    let second = "create type kind as enum ('x');\n\
        alter table users alter column legacy type kind using legacy::kind;";
    let (_, out, err) = sandbox_check(&pg_repo(second), &[]);
    assert!(
        out.contains("error   MG205  public.users.legacy"),
        "{out}{err}"
    );
    assert!(!out.contains("MG412"), "{out}");
}

#[test]
fn postgres_a_new_index_on_a_materialized_view_is_a_note_unless_unique() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create materialized view busy as select id from users;";
    for (second, level) in [
        ("create index busy_id on busy (id);", "note"),
        ("create unique index busy_id on busy (id);", "warning"),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with(level)
                && l.contains("MG801")
                && l.contains("index on a materialized view public.busy.busy_id")),
            "{second}: {out}"
        );
    }
}

#[test]
fn postgres_a_unique_index_the_dropped_partial_one_implied_is_a_note() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create unique index users_email_live on users (email) where legacy is null;";
    for (second, code_want, level) in [
        // Checks only rows the old index checked, on more columns: nothing it allowed is refused.
        (
            "drop index users_email_live;\n\
             create unique index users_email_id on users (email, id) where legacy is null and id > 0;",
            0,
            "note",
        ),
        // Rows with a legacy value were never checked; now they are.
        (
            "drop index users_email_live;\n\
             create unique index users_email_id on users (email, id) where id > 0;",
            2,
            "error",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, code_want, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with(level)
                && l.contains("MG302")
                && l.contains("public.users.users_email_id")),
            "{second}: {out}"
        );
    }
}

#[test]
fn postgres_an_index_the_migrations_dropped_and_built_again_is_no_rewrite() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create table posts (id serial primary key, message varchar(100));\n\
        create index posts_txt on posts (lower(message));";
    let widen = "alter table posts alter column message type varchar(200);";
    let rebuilt = "create index posts_txt on posts (lower(message));";
    for (second, level) in [
        // The ALTER rebuilds the expression index under its lock.
        (widen.to_string(), "warning"),
        (format!("drop index posts_txt;\n{widen}\n{rebuilt}"), "note"),
        (
            format!(
                "do $$ begin\n  drop index if exists posts_txt;\n  {widen}\nend $$;\n{rebuilt}"
            ),
            "note",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, &second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            out.lines().any(|l| l.starts_with(level)
                && l.contains("MG206")
                && l.contains("public.posts.message")),
            "{second}: {out}"
        );
        assert!(!out.contains("MG412"), "{second}: {out}");
    }
}

#[test]
fn postgres_a_table_made_unlogged_is_mg215() {
    let (code, out, err) = sandbox_check(&pg_repo("alter table users set unlogged;"), &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG215")
            && l.contains("public.users")
            && l.contains("a crash empties it")),
        "{out}"
    );
    // A new unlogged table holds nothing yet; making one logged again loses nothing.
    for (first, second) in [
        (
            "create table users (id serial primary key, email text not null, legacy text);",
            "create unlogged table cache (k text);",
        ),
        (
            "create unlogged table users (id serial primary key, email text not null, legacy text);",
            "alter table users set logged;",
        ),
    ] {
        let (_, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert!(!out.contains("MG215"), "{second}: {out}{err}");
    }
}

#[test]
fn postgres_a_lost_grant_option_is_an_mg211_warning() {
    let first = "create role app;\ncreate table users (id serial primary key, email text not null, legacy text);\n\
        grant select on users to app with grant option;";
    let (code, out, err) = sandbox_check(
        &pg_repo_from(first, "revoke grant option for select on users from app;"),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("warning")
            && l.contains("MG211")
            && l.contains("app loses the grant option on SELECT on this table")),
        "{out}"
    );
    // Losing SELECT itself is the one finding, an error.
    let (code, out, err) = sandbox_check(
        &pg_repo_from(first, "revoke select on users from app;"),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out.matches("MG211").count(), 1, "{out}");
    let (_, out, err) = sandbox_check(&pg_repo_from(first, "grant insert on users to app;"), &[]);
    assert!(!out.contains("MG211"), "{out}{err}");
}

#[test]
fn postgres_role_settings_and_default_privileges_are_named_as_not_checked() {
    let first = "create role app_reader;\n\
        create table users (id serial primary key, email text not null, legacy text);\n\
        alter default privileges grant select on tables to app_reader;";
    for (second, key) in [
        (
            "alter role app_reader set search_path to private;",
            "role setting app_reader",
        ),
        (
            "alter default privileges revoke select on tables from app_reader;",
            "default privileges of postgres on tables",
        ),
    ] {
        let (code, out, err) = sandbox_check(&pg_repo_from(first, second), &[]);
        assert_eq!(code, 0, "{second}: {out}{err}");
        assert!(
            out.lines()
                .any(|l| l.starts_with("warning") && l.contains("MG801") && l.contains(key)),
            "{second}: {out}"
        );
    }
    let (_, out, err) = sandbox_check(
        &pg_repo_from(first, "alter table users add column note text;"),
        &[],
    );
    // No "not checked" about roles or privileges: the missing ledger's note and the time-zone one (no seed) aside.
    assert!(
        !out.lines().any(|l| l.contains("MG801")
            && !l.contains("no ledger")
            && !l.contains("MG801  time zone")),
        "{out}{err}"
    );
}

#[test]
fn postgres_a_function_switched_to_security_invoker_is_mg505() {
    let first = |security: &str| {
        format!(
            "create table users (id serial primary key, email text not null, legacy text);\n\
             create function score(a int) returns int language sql security {security} as 'select a * 2';"
        )
    };
    let (code, out, err) = sandbox_check(
        &pg_repo_from(
            &first("definer"),
            "alter function score(int) security invoker;",
        ),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG505")
            && l.contains("public.score(a integer)")
            && l.contains("now SECURITY INVOKER")),
        "{out}"
    );
    // The other way round it runs with more rights, not fewer.
    let (_, out, err) = sandbox_check(
        &pg_repo_from(
            &first("invoker"),
            "alter function score(int) security definer;",
        ),
        &[],
    );
    assert!(!out.contains("MG505"), "{out}{err}");
}

#[test]
fn postgres_a_disabled_trigger_is_mg504() {
    let first = "create table users (id serial primary key, email text not null, legacy text);\n\
        create function touch() returns trigger language plpgsql as $$ begin new.legacy := 'x'; return new; end $$;\n\
        create trigger users_touch before insert on users for each row execute function touch();";
    let (code, out, err) = sandbox_check(
        &pg_repo_from(first, "alter table users disable trigger users_touch;"),
        &[],
    );
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG504")
            && l.contains("public.users.users_touch")
            && l.contains("-- disabled")),
        "{out}"
    );
    let (code, out, err) = sandbox_check(&pg_repo_from(first, "select 1;"), &[]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn an_extension_the_sandboxs_postgres_lacks_is_named_as_this_machines_set_up() {
    let r = pg_repo("create extension migate_absent;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG803")
            && out.contains(
                "The sandbox's PostgreSQL has no migate_absent extension: install migate_absent"
            ),
        "{out}"
    );
    let r = pg_repo("alter table users add column nickname text;");
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(!format!("{out}{err}").contains("has no"), "{out}{err}");
}

fn postgres_servers_under(dir: &std::path::Path) -> usize {
    postgres_server_lines(dir).len()
}

/// The `ps` lines of PostgreSQL servers whose data folder is under `dir`, with pid, parent and state.
fn postgres_server_lines(dir: &std::path::Path) -> Vec<String> {
    let ps = Command::new("ps")
        .args(["-Ao", "pid,ppid,stat,command"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&ps.stdout)
        .lines()
        .filter(|l| l.contains("postgres -D") && l.contains(&*dir.to_string_lossy()))
        .map(str::to_string)
        .collect()
}

#[test]
fn postgres_sandbox_sees_a_routine_lose_its_default() {
    // Same arguments, so the same routine to PostgreSQL; the old version's calls leaving `b` out stop resolving.
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write("old_app.sh", PG_OLD_APP);
    r.write(
        "migrations/0001_init.sql",
        "create table users (id serial primary key, email text not null, legacy text);\n\
         create function score(a int, b int default 0) returns int language sql as 'select a + b';",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "drop function score(int, int);\n\
         create function score(a int, b int) returns int language sql as 'select a + b';",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG505") && out.contains("default removed from b integer"),
        "{out}"
    );
}

#[test]
fn postgres_sandbox_catches_a_dropped_column_the_old_version_writes() {
    let r = pg_repo("alter table users drop column legacy;");
    // A temp folder of its own, so servers of other tests running in parallel are not counted.
    let own_tmp = std::env::temp_dir().join(format!(
        "migate-pg-tmp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&own_tmp).unwrap();
    let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG201") && out.contains("public.users.legacy"),
        "{out}"
    );
    assert!(out.contains("MG810") && out.contains("legacy"), "{out}");
    assert_eq!(
        postgres_servers_under(&own_tmp),
        0,
        "a postgres server outlived the run"
    );
    let _ = fs::remove_dir_all(&own_tmp);
}

#[test]
fn postgres_sandbox_passes_a_safe_addition() {
    let r = pg_repo("alter table users add column nickname text;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("MG210")
            && out.contains("public.users.nickname")
            && !out.contains("MG810")
            && out.contains(", sandbox: postgres 1"),
        "{out}"
    );
}

#[test]
fn postgres_counts_values_whatever_the_columns_are_named() {
    // The count query names its row; a column with that name must not be read in its place.
    let r = pg_repo("alter table users add column x text, add column r text, add column r_ text;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("MG210") && out.contains("public.users.x"),
        "{out}"
    );
}

#[test]
fn postgres_a_contract_accepts_a_drop_with_or_without_the_schema() {
    for object in ["users.legacy", "public.users.legacy"] {
        let r = Repo::new();
        r.write("migate.toml", PG_TOML);
        r.write("apply.sh", PG_APPLY);
        r.write(
            "old_app.sh",
            r#"psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -c "insert into users (email) values ('a@b.c')""#,
        );
        r.write(
            "migrations/0001_init.sql",
            "create table users (id serial primary key, email text not null, legacy text);",
        );
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write(
            "migrations/0002_change.sql",
            &format!("-- migate: contract drop-column {object} -- unused since v42\nalter table users drop column legacy;"),
        );
        r.commit("change");
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 0, "{object}: {out}{err}");
        assert!(
            out.contains("public.users.legacy")
                && out.contains("accepted by the contract at migrations/0002_change.sql:1")
                && !out.contains("MG901"),
            "{object}: {out}"
        );
    }
}

#[test]
fn an_unknown_engine_is_refused_where_the_config_is_read() {
    let r = pg_repo("select 1;");
    r.write(
        "migate.toml",
        &PG_TOML.replace("\"postgres\"", "\"postgress\""),
    );
    let (code, _, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("unknown variant `postgress`"), "{err}");
}

#[test]
fn an_interrupted_postgres_run_stops_its_server() {
    let r = pg_repo("alter table users add column nickname text;");
    let started = r.dir.join("started");
    r.write(
        "migate.toml",
        &PG_TOML.replace(
            "test = \"sh old_app.sh\"",
            &format!(
                "test = \"touch {} && sleep 5 && sh old_app.sh\"",
                started.display()
            ),
        ),
    );
    r.commit("slow tests");
    let child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("check")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..400 {
        if started.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(started.exists(), "the test command never started");
    let run = std::env::temp_dir()
        .join("migate")
        .join(format!("run-{}-0", child.id()));
    assert_eq!(
        postgres_servers_under(&run),
        1,
        "the run's server is up before the interrupt"
    );
    assert!(
        Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let left = postgres_server_lines(&run);
    assert!(
        left.is_empty(),
        "the server outlived the interrupt: {left:#?}"
    );
}

#[test]
fn the_next_run_stops_the_server_a_killed_run_left() {
    let r = pg_repo("alter table users add column nickname text;");
    let own_tmp = std::env::temp_dir().join(format!("migate-pg-kill-{}", std::process::id()));
    let _gone = Gone(own_tmp.clone());
    fs::create_dir_all(&own_tmp).unwrap();
    r.write(
        "slow.toml",
        &PG_TOML.replace("test = \"sh old_app.sh\"", "test = \"sleep 30\""),
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["check", "--config", "slow.toml"])
        .env("TMPDIR", &own_tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..400 {
        if postgres_servers_under(&own_tmp) == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child.kill().unwrap(); // SIGKILL: no handler runs
    child.wait().unwrap();
    assert_eq!(
        postgres_servers_under(&own_tmp),
        1,
        "a killed run's server keeps running (the precondition)"
    );
    let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        postgres_servers_under(&own_tmp),
        0,
        "the next run left the killed run's server running"
    );
    let _ = fs::remove_dir_all(&own_tmp);
}

/// The image the container tests run: on the machine they were written on already; another one pulls it.
const PG_IMAGE: &str = "postgres:18";

fn container_exists(name: &str) -> bool {
    let out = Command::new("docker")
        .args([
            "ps",
            "--all",
            "--quiet",
            "--filter",
            &format!("name=^{name}$"),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "docker ps: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    !out.stdout.is_empty()
}

/// `PG_TOML` from `image`, its migrate command first copying the run's container name to `named`.
fn image_toml(named: &std::path::Path, extra: &str) -> String {
    PG_TOML.replace(
        "migrate = \"sh apply.sh\"",
        &format!(
            "migrate = \"cat {{dir}}/container > {} && sh apply.sh\"",
            named.display()
        ),
    ) + &format!("image = \"{PG_IMAGE}\"\n{extra}")
}

#[test]
fn postgres_an_image_runs_the_sandbox_with_its_settings_then_goes() {
    let r = pg_repo(
        "do $$ begin if current_setting('lock_timeout') <> '5s' then raise 'lock_timeout is %', \
         current_setting('lock_timeout'); end if; end $$;\nalter table users add column nickname text;",
    );
    let named = r.dir.join("container-name");
    r.write(
        "migate.toml",
        &image_toml(&named, "settings = { lock_timeout = \"5s\" }\n"),
    );
    r.commit("image");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    let said = format!("{out}{err}");
    // The image's build, not the machine's: Debian's packages name themselves in the version.
    assert!(
        said.contains("sandbox: postgres 18") && said.contains("Debian"),
        "{said}"
    );
    let name = fs::read_to_string(&named).unwrap();
    assert!(name.starts_with("migate-"), "{name}");
    assert!(!container_exists(name.trim()), "{name} outlived the run");
}

#[test]
fn postgres_an_images_container_goes_on_an_interrupt_the_time_limit_or_a_kill() {
    for how in ["interrupt", "time limit", "kill"] {
        let r = pg_repo("alter table users add column nickname text;");
        let own_tmp = std::env::temp_dir().join(format!(
            "migate-image-{}-{}",
            std::process::id(),
            how.replace(' ', "-")
        ));
        let _gone = Gone(own_tmp.clone());
        fs::create_dir_all(&own_tmp).unwrap();
        let (named, started) = (r.dir.join("container-name"), r.dir.join("started"));
        let limit = if how == "time limit" {
            "timeout = \"25s\"\n"
        } else {
            ""
        };
        r.write(
            "slow.toml",
            &image_toml(&named, limit).replace(
                "test = \"sh old_app.sh\"",
                &format!("test = \"touch {} && sleep 60\"", started.display()),
            ),
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
            .current_dir(&r.dir)
            .args(["check", "--config", "slow.toml"])
            .env("TMPDIR", &own_tmp)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        for _ in 0..1200 {
            if started.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(started.exists(), "{how}: the tests never started");
        let name = fs::read_to_string(&named).unwrap();
        let name = name.trim();
        assert!(
            container_exists(name),
            "{how}: the container runs before (the precondition)"
        );
        if how == "kill" {
            child.kill().unwrap(); // SIGKILL: no handler runs
            child.wait().unwrap();
            assert!(
                container_exists(name),
                "a killed run's container keeps running (the precondition)"
            );
            let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
            assert_eq!(code, 0, "{out}{err}");
        } else {
            if how == "interrupt" {
                assert!(
                    Command::new("kill")
                        .args(["-TERM", &child.id().to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
            }
            let out = child.wait_with_output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(3), "{how}: {err}");
            if how == "time limit" {
                assert!(err.contains("time limit"), "{err}");
            }
        }
        assert!(!container_exists(name), "{how}: {name} outlived the run");
    }
}

#[test]
fn postgres_migrations_may_name_the_postgres_role() {
    // Real projects grant to the superuser every default install and managed service has.
    let r = pg_repo("grant select on users to postgres;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
}

/// A stand-in `supabase` for `migration up --db-url <url>`: applies supabase/migrations by version, each file in a
/// transaction, and never runs supabase/roles.sql, as CLI 2.121 does.
const FAKE_SUPABASE: &str = r#"#!/bin/sh
set -e
while [ $# -gt 0 ]; do [ "$1" = --db-url ] && url=$2; shift; done
q() { psql -X -q -v ON_ERROR_STOP=1 -d "$url" "$@"; }
q -c "create schema if not exists supabase_migrations" -c "create table if not exists supabase_migrations.schema_migrations (version text primary key)"
for f in supabase/migrations/*.sql; do
  v=$(basename "$f"); v=${v%%_*}
  [ -n "$(psql -X -A -t -d "$url" -c "select 1 from supabase_migrations.schema_migrations where version = '$v'")" ] && continue
  q -1 -f "$f" -c "insert into supabase_migrations.schema_migrations values ('$v')"
done
"#;

#[test]
fn supabase_runs_head_roles_sql_once_before_the_migrations() {
    // A migration may grant to a role supabase/roles.sql creates: production's deploy (`db push --include-roles`)
    // made it first. A plain `create role` fails if run twice.
    for roles in [None, Some("create role reporting nologin;")] {
        let r = Repo::new();
        r.write(
            "migate.toml",
            "migrator = \"supabase\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\n",
        );
        r.write(
            "supabase/migrations/20240101000000_init.sql",
            "create table t (id int);",
        );
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        match roles {
            Some(sql) => {
                r.write("supabase/roles.sql", sql);
                r.write(
                    "supabase/migrations/20240601000000_grant.sql",
                    "grant select on t to reporting;",
                );
            }
            None => r.write(
                "supabase/migrations/20240601000000_add.sql",
                "alter table t add column n text;",
            ),
        }
        r.commit("change");
        let path = fake_supabase(&r);
        let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
        assert_eq!(code, 0, "roles.sql {roles:?}: {out}{err}");
        assert!(!out.contains("MG803"), "{out}");
    }
}

#[test]
fn supabase_migrations_find_the_platform_schema_a_supabase_database_has() {
    // What real Supabase migrations lean on, none of it created by the project's own migrations. A project whose
    // setup makes a stand-in auth schema keeps it: the bundled baseline is skipped then.
    let migration = "create table profiles (id uuid primary key default uuid_generate_v4(), \
                     user_id uuid references auth.users (id) on delete cascade);\n\
                     alter table profiles enable row level security;\n\
                     create policy own on profiles for select to authenticated using (auth.uid() = user_id);\n\
                     grant select on profiles to anon, authenticated, service_role;\n\
                     insert into storage.buckets (id, name) values ('avatars', 'avatars');\n\
                     alter publication supabase_realtime add table profiles;";
    // Setup runs in each checkout, so a stand-in is written to run twice.
    let shim = "create schema if not exists auth; create table if not exists auth.users (id uuid primary key); \
                create or replace function auth.uid() returns uuid language sql as 'select null::uuid'; \
                do $$ begin if not exists (select from pg_roles where rolname = 'anon') then \
                create role anon; create role authenticated; create role service_role; \
                create publication supabase_realtime; end if; end $$; \
                create schema if not exists storage; \
                create table if not exists storage.buckets (id text primary key, name text); \
                create extension if not exists \"uuid-ossp\";";
    for setup in [None, Some(shim)] {
        let r = Repo::new();
        let mut config =
            "migrator = \"supabase\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\n"
                .to_string();
        if let Some(sql) = setup {
            r.write("shim.sql", sql);
            config.push_str("setup = 'psql \"{url}\" -X -q -v ON_ERROR_STOP=1 -f shim.sql'\n");
        }
        r.write("migate.toml", &config);
        r.write(
            "supabase/migrations/20240101000000_init.sql",
            "create table notes (id int);",
        );
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("supabase/migrations/20240601000000_profiles.sql", migration);
        r.commit("profiles");
        let path = fake_supabase(&r);
        let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
        assert_eq!(code, 0, "setup {}: {out}{err}", setup.is_some());
    }
}

#[test]
fn supabase_migrations_find_the_realtime_schema_the_realtime_service_makes() {
    // Broadcast authorization and database broadcasts: what real migrations do with realtime's own schema.
    let migration = "create policy \"members read\" on realtime.messages for select to authenticated \
                     using (realtime.topic() = 'room:' || auth.uid()::text);\n\
                     create table notes (id bigint generated always as identity primary key, body text);\n\
                     create function notes_broadcast() returns trigger language plpgsql security definer as $$ \
                     begin perform realtime.broadcast_changes('notes', tg_op, tg_op, tg_table_name, \
                     tg_table_schema, new, old); return null; end $$;\n\
                     create trigger notes_broadcast after insert on notes for each row \
                     execute function notes_broadcast();\n\
                     select realtime.send('{\"a\": 1}'::jsonb, 'ping', 'room:1', false);";
    let r = Repo::new();
    r.write(
        "migate.toml",
        "migrator = \"supabase\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\n",
    );
    r.write(
        "supabase/migrations/20240101000000_init.sql",
        "create table rooms (id int);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("supabase/migrations/20240601000000_realtime.sql", migration);
    r.commit("realtime");
    let path = fake_supabase(&r);
    let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn supabase_migrations_use_the_extensions_only_supabase_has_on_postgres_18() {
    // pg_net, vault and pg_cron exist only in Supabase's image; the sandbox has stand-ins that PostgreSQL 18 loads.
    // A trigger calling net.http_post runs at migration time here, through pg_net's own SQL.
    let migration = "create extension if not exists pg_net with schema extensions;\n\
                     create extension if not exists pg_cron with schema pg_catalog;\n\
                     select cron.schedule('nightly', '0 3 * * *', 'select 1');\n\
                     select vault.create_secret('s3cret', 'api_key');\n\
                     create function notify_hook() returns trigger language plpgsql as $$ begin \
                     perform net.http_post(url := 'https://example.invalid/hook', \
                     body := jsonb_build_object('id', new.id)); return new; end $$;\n\
                     create table events (id int primary key);\n\
                     create trigger hook after insert on events for each row execute function notify_hook();\n\
                     insert into events values (1);";
    let r = Repo::new();
    r.write(
        "migate.toml",
        "migrator = \"supabase\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\n",
    );
    r.write(
        "supabase/migrations/20240101000000_init.sql",
        "create table notes (id int);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("supabase/migrations/20240601000000_hooks.sql", migration);
    r.commit("hooks");
    let path = fake_supabase(&r);
    let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    if sandbox_major() >= 18 {
        assert_eq!(code, 0, "{out}{err}");
    } else {
        assert!(
            code != 0 && format!("{out}{err}").contains("extension \"pg_net\" is not available"),
            "{code} {out}{err}"
        );
    }
}

/// The PostgreSQL major the sandbox runs: `MIGATE_PG_BIN`'s, else the newest installed.
fn sandbox_major() -> u32 {
    if let Some(bin) = std::env::var_os("MIGATE_PG_BIN") {
        let v = Command::new(std::path::Path::new(&bin).join("postgres"))
            .arg("--version")
            .output()
            .unwrap();
        let v = String::from_utf8_lossy(&v.stdout);
        return v
            .split_whitespace()
            .nth(2)
            .and_then(|v| v.split('.').next()?.parse().ok())
            .unwrap();
    }
    ["/opt/homebrew/opt", "/usr/local/opt", "/usr/lib/postgresql"]
        .iter()
        .flat_map(|root| fs::read_dir(root).into_iter().flatten().flatten())
        .filter(|e| e.path().join("bin/postgres").is_file())
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .trim_start_matches("postgresql@")
                .parse()
                .ok()
        })
        .max()
        .unwrap()
}

/// The stand-in `supabase` in the repo's own folder, and the PATH that finds it first.
fn fake_supabase(r: &Repo) -> String {
    let bin = r.dir.join(".fake-bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("supabase"), FAKE_SUPABASE).unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(bin.join("supabase"))
        .status()
        .unwrap();
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())
}

#[test]
fn supabase_drop_of_a_column_its_generated_types_list_says_where_to_look() {
    let r = Repo::new();
    r.write(
        "migate.toml",
        "migrator = \"supabase\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\n",
    );
    r.write(
        "supabase/migrations/20240101000000_init.sql",
        "create table profiles (id int, name text, bio text);",
    );
    r.write(
        "lib/database.types.ts",
        "export type Json = string\nexport type Database = {\n  public: {\n    Tables: {\n      profiles: {\n        \
         Row: {\n          id: number\n          name: string | null\n        }\n      }\n    }\n  }\n}\n",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "supabase/migrations/20240601000000_drop.sql",
        "alter table profiles drop column name, drop column bio;",
    );
    r.commit("drop");
    let path = fake_supabase(&r);
    let (_, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    let line = |col: &str| {
        out.lines()
            .find(|l| l.contains("MG201") && l.contains(&format!("profiles.{col}")))
            .unwrap_or_else(|| panic!("no MG201 for {col}: {out}{err}"))
            .to_string()
    };
    let note = "column dropped; lib/database.types.ts lists it (generated from the schema)";
    assert!(line("name").contains(note), "{out}");
    assert!(!line("bio").contains(note), "{out}");
    assert!(!out.contains("MG212"), "{out}");
}

#[test]
fn drizzle_on_postgres_keeps_its_history_in_its_own_schema() {
    // Like drizzle-kit on Postgres: applied migrations are recorded in drizzle.__drizzle_migrations, each under its
    // journal time.
    let apply = r#"set -e
q() { psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" "$@"; }
q -c "create schema if not exists drizzle" -c "create table if not exists drizzle.__drizzle_migrations (id serial primary key, hash text unique, created_at bigint)"
i=0
for f in drizzle/*.sql; do
  i=$((i + 1)); n=$(basename "$f")
  [ -n "$(psql -X -A -t -d "$DATABASE_URL" -c "select 1 from drizzle.__drizzle_migrations where hash = '$n'")" ] && continue
  q -f "$f"
  q -c "insert into drizzle.__drizzle_migrations (hash, created_at) values ('$n', 1700000000000 + ($i - 1) * 500000)"
done
"#;
    let journal = |entries: &str| {
        format!(r#"{{"version":"7","dialect":"postgresql","entries":[{entries}]}}"#)
    };
    let first =
        r#"{"idx":0,"version":"7","when":1700000000000,"tag":"0000_init","breakpoints":true}"#;
    let second =
        r#"{"idx":1,"version":"7","when":1700000500000,"tag":"0001_drop","breakpoints":true}"#;
    let r = Repo::new();
    r.write("migate.toml", &PG_TOML.replace("wrangler-d1", "drizzle"));
    r.write("apply.sh", apply);
    r.write("old_app.sh", PG_OLD_APP);
    r.write("drizzle/meta/_journal.json", &journal(first));
    r.write(
        "drizzle/0000_init.sql",
        "create table users (id serial primary key, email text not null, legacy text);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "drizzle/meta/_journal.json",
        &journal(&format!("{first},{second}")),
    );
    r.write(
        "drizzle/0001_drop.sql",
        "alter table users drop column legacy;",
    );
    r.commit("drop");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("MG201") && out.contains("MG810"), "{out}");
}

/// Base 0001 and 0003; the change adds 0002, which sorts before the last one and touches 0003's table: MG004.
fn late_migration_repo(config: &str) -> Repo {
    let r = Repo::new();
    r.write("migate.toml", config);
    r.write("apply.py", APPLY);
    r.write("old_app.py", OLD_APP);
    r.write("seed.py", SEED);
    r.write("migrations/0001_init.sql", INIT);
    r.write("migrations/0003_c.sql", "CREATE TABLE c (id INTEGER);");
    r.commit("base");
    r.git(&["checkout", "-q", "-b", "pr"]);
    // On table c, which 0003 created: run late, it touches what a later migration touched, so MG004 stays a warning.
    r.write("migrations/0002_b.sql", "CREATE INDEX c_id ON c (id);");
    r.commit("late");
    r
}

#[test]
fn findings_the_sandbox_did_not_need_survive_when_it_cannot_check() {
    // The sandbox proves nothing (a stub test command: MG813), but the late migration is known without it.
    let stub = SANDBOX_TOML.replace("python3 old_app.py", "true");
    let blocking = stub.replace(
        "base = \"main\"",
        "base = \"main\"\nout_of_order = \"block\"",
    );
    let r = late_migration_repo(&blocking);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "an error was found, so it is exit 2: {out}{err}");
    assert!(
        out.contains("error   MG004") && out.contains("0002_b.sql"),
        "{out}"
    );
    assert!(
        err.contains("MG813"),
        "the sandbox part still says why it could not check: {err}"
    );

    // Only a warning without the sandbox: exit 3, since the part that could find errors did not run.
    let r = late_migration_repo(&stub);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        out.contains("warning MG004") && out.contains("could not check, so this is not a pass"),
        "{out}"
    );
    let json = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["check", "--format", "json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v["outcome"], "could-not-check");
    assert!(v["error"].as_str().unwrap().contains("MG813"), "{v}");
    assert_eq!(v["findings"][0]["rule"], "MG004", "{v}");
}

#[test]
fn a_change_adding_the_first_migrations_needs_no_base_database() {
    // Like Wrangler, the migrate command refuses a migrations folder that does not exist yet, as at base here.
    let refusing = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        "migrate = \"test -d migrations && python3 apply.py\"",
    );
    for (first, code_wanted, wanted) in [
        (
            "CREATE TABLE notes (id INTEGER PRIMARY KEY);",
            0,
            "no migrations",
        ),
        (
            "CREATE TABLE notes (id INTEGER);\nTRUNCATE legacy;",
            2,
            "MG107",
        ),
        // The first migrations still run: one that fails on an empty database fails at deploy.
        ("INSERT INTO missing (a) VALUES (1);", 2, "error   MG803"),
    ] {
        let r = Repo::new();
        r.write("migate.toml", &refusing);
        r.write("apply.py", APPLY);
        r.write("old_app.py", OLD_APP);
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("migrations/0001_first.sql", first);
        r.commit("first migrations");
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, code_wanted, "{first}\n{out}{err}");
        assert!(out.contains(wanted), "{out}{err}");
    }
}

#[test]
fn a_migration_emptying_a_table_is_data_loss_even_with_no_rows_to_count() {
    // No seed: the table is empty in the sandbox, so MG105 has nothing to count; the statement is the evidence.
    let r = sandbox_repo(SANDBOX_TOML, "DELETE FROM users;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG107") && out.contains("users") && !out.contains("MG105"),
        "{out}"
    );
    // A filtered delete, a table the same migration creates, and a marker naming why leave nothing to block.
    for second in [
        "DELETE FROM users WHERE id = 1;",
        "CREATE TABLE cache (k TEXT);\nDELETE FROM cache;",
        "-- migate: contract delete-all-rows users -- every user is re-imported next release\nDELETE FROM users;",
    ] {
        let r = sandbox_repo(SANDBOX_TOML, second);
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 0, "{second}\n{out}{err}");
    }
}

#[test]
fn a_migration_setting_a_column_to_one_value_in_every_row_is_data_loss() {
    let r = sandbox_repo(SANDBOX_TOML, "SELECT 1;\nUPDATE users SET email = 'x';");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG107")
            && l.contains("users.email (migrations/0002_change.sql:2)")
            && l.contains("every row's value replaced by one literal")),
        "{out}"
    );
    // A backfill of a column the change adds, a value computed per row, a filter, and a marker naming why pass.
    for second in [
        "ALTER TABLE users ADD COLUMN nick TEXT;\nUPDATE users SET nick = 'x';",
        "UPDATE users SET email = lower(email);",
        "UPDATE users SET email = 'x' WHERE id = 1;",
        "-- migate: contract delete-all-rows users.email -- every address is re-collected\nUPDATE users SET email = 'x';",
    ] {
        let r = sandbox_repo(SANDBOX_TOML, second);
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 0, "{second}\n{out}{err}");
    }
}

#[test]
fn sandbox_catches_values_a_migration_blanks_without_losing_rows() {
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    // The base migration leaves a row with a legacy value; the change blanks it but deletes nothing.
    let r = sandbox_repo_full(
        &seeded,
        OLD_APP,
        &format!("{INIT}\nINSERT INTO users (id, email, legacy) VALUES (1, 'a@b', 'kept');"),
        "UPDATE users SET legacy = NULL;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG106") && out.contains("main.users.legacy"),
        "{out}"
    );
}

#[test]
fn sandbox_catches_a_rebuild_that_nulls_children_through_set_null() {
    // The dogfood's case: a faithful parent rebuild, but the child's ON DELETE SET NULL blanks its reference.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users ON DELETE SET NULL);";
    let rebuild = "CREATE TABLE users_new (id INTEGER PRIMARY KEY, email TEXT, legacy TEXT);
INSERT INTO users_new SELECT id, email, legacy FROM users;
DROP TABLE users;
ALTER TABLE users_new RENAME TO users;";
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo_full(&seeded, OLD_APP, first, rebuild);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG106") && out.contains("main.posts.user_id"),
        "{out}"
    );
    assert!(!out.contains("MG105"), "no row was lost: {out}");
}

#[test]
fn postgres_labels_lost_values_with_their_schema() {
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write("old_app.sh", PG_OLD_APP);
    r.write(
        "migrations/0001_init.sql",
        "create table users (id serial primary key, email text not null, legacy text);
insert into users (email, legacy) values ('a@b', 'kept');",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "update users set legacy = null;",
    );
    r.commit("blank");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG106")
            && out.contains("public.users.legacy")
            && !out.contains("main.public"),
        "{out}"
    );
}

#[test]
fn postgres_settings_in_the_callers_environment_do_not_reach_the_server() {
    // A developer's shell or CI may set these for their real database; the throwaway server must not inherit them.
    let r = pg_repo("alter table users add column nickname text;");
    let (code, out, err) = sandbox_check(
        &r,
        &[
            ("PGSSLMODE", "require"),
            ("PGDATABASE", "production"),
            ("PGUSER", "admin"),
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
}

/// A bin folder with the real initdb and psql and a stand-in `postgres` script, for start-up failures on demand.
fn fake_pg_bin(dir: &std::path::Path, postgres: &str) -> std::path::PathBuf {
    let real = [
        "/opt/homebrew/opt/postgresql@18/bin",
        "/usr/local/opt/postgresql@18/bin",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .chain(
        fs::read_dir("/usr/lib/postgresql")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("bin")),
    )
    .find(|d| d.join("initdb").is_file())
    .expect("PostgreSQL server programs");
    let bin = dir.join("fake-pg-bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["initdb", "psql"] {
        std::os::unix::fs::symlink(real.join(tool), bin.join(tool)).unwrap();
    }
    fs::write(bin.join("postgres"), format!("#!/bin/sh\n{postgres}\n")).unwrap();
    Command::new("chmod")
        .args(["+x", &bin.join("postgres").to_string_lossy()])
        .status()
        .unwrap();
    bin
}

#[test]
fn a_postgres_that_dies_at_start_fails_the_run_at_once_with_its_own_error() {
    let r = pg_repo("select 1;");
    let bin = fake_pg_bin(
        &r.dir,
        "echo 'FATAL: the stand-in server refused to start' >&2; exit 1",
    );
    let started = std::time::Instant::now();
    let (code, _, err) = sandbox_check(&r, &[("MIGATE_PG_BIN", &*bin.to_string_lossy())]);
    assert_eq!(code, 3, "{err}");
    assert!(
        err.contains("the stand-in server refused to start"),
        "{err}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn an_interrupt_while_the_server_starts_stops_it() {
    let r = pg_repo("select 1;");
    let pid_file = r.dir.join("server.pid");
    let bin = fake_pg_bin(
        &r.dir,
        &format!("echo $$ > {}\nexec sleep 60", pid_file.display()),
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("check")
        .env("MIGATE_PG_BIN", &bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The checkouts and a real initdb come first; on a loaded shared CI machine they took over ten seconds.
    let started = std::time::Instant::now();
    while !fs::read_to_string(&pid_file).is_ok_and(|p| !p.trim().is_empty()) {
        if child.try_wait().unwrap().is_some()
            || started.elapsed() > std::time::Duration::from_secs(60)
        {
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            panic!(
                "the stand-in server never started:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let server = fs::read_to_string(&pid_file).unwrap().trim().to_string();
    std::thread::sleep(std::time::Duration::from_millis(300)); // migate is now waiting for it to accept connections
    assert!(
        Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::thread::sleep(std::time::Duration::from_millis(500));
    let alive = Command::new("kill")
        .args(["-0", &server])
        .status()
        .unwrap()
        .success();
    if alive {
        let _ = Command::new("kill").args(["-KILL", &server]).status();
    }
    assert!(!alive, "the starting server outlived the interrupt");
}

const AUDIT_TRIGGER: &str = "CREATE TABLE audit (at TEXT);
CREATE TRIGGER users_audit AFTER INSERT ON users BEGIN INSERT INTO audit VALUES (datetime('now')); END;";

#[test]
fn without_tests_the_schema_rule_still_decides() {
    let no_test = SANDBOX_TOML.replace("test = \"python3 old_app.py\"\n", "");
    let r = sandbox_repo(&no_test, AUDIT_TRIGGER);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG503"), "{out}");
}

#[test]
fn a_base_suite_that_flakes_once_is_retried_rather_than_refused() {
    // Fails the first time only, as a busy database at start-up does, then behaves like the old app.
    let flaky = SANDBOX_TOML.replace(
        "test = \"python3 old_app.py\"",
        "test = 'if [ ! -e .flaked ]; then touch .flaked; echo \"SQLITE_BUSY: database is locked\" >&2; exit 1; fi; python3 old_app.py'",
    );
    let r = sandbox_repo(&flaky, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        err.contains("SQLITE_BUSY") && err.contains("again"),
        "the flake is reported, not hidden: {err}"
    );
}

#[test]
fn a_base_suite_that_always_fails_is_still_refused_after_the_retry() {
    let failing = SANDBOX_TOML.replace(
        "test = \"python3 old_app.py\"",
        "test = 'echo broken >&2; exit 1'",
    );
    let r = sandbox_repo(&failing, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("MG813") && err.contains("fail on the database at"),
        "{err}"
    );
}

/// `old_app` after a line that makes its first run on the migrated database (the one with `nickname`) fail.
fn flaky_at_head(old_app: &str) -> String {
    format!(
        r#"import os, pathlib, sqlite3, sys
c = sqlite3.connect(os.environ["D1_PATH"])
if any(x[1] == "nickname" for x in c.execute("PRAGMA table_info(users)")) and not os.path.exists(".flaked"):
    pathlib.Path(".flaked").touch()
    sys.exit("FAIL clock.test: expected 12:00:00, got 12:00:01")
c.close()
{old_app}"#
    )
}

#[test]
fn an_old_version_test_that_flakes_once_after_the_migration_is_a_warning() {
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        &flaky_at_head(OLD_APP),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG810") && out.contains("FAIL clock.test"),
        "the flake is named: {out}"
    );
}

#[test]
fn a_flake_before_tests_that_never_use_the_database_is_still_no_pass() {
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        &flaky_at_head("print('ok')"),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("MG813"), "{out}{err}");
}

#[test]
fn a_break_the_tests_own_clean_up_hides_fails_the_second_run_too() {
    // The old app cannot read the row the migration rewrote; its tests delete every row on the way out, so a second
    // run on what the first left would pass.
    let app = r#"import os, sqlite3, sys
c = sqlite3.connect(os.environ["D1_PATH"])
kinds = [k for (k,) in c.execute("SELECT legacy FROM users")]
c.execute("DELETE FROM users")
c.commit()
if "v2" in kinds:
    sys.exit("FAIL users.test: unknown kind v2")
"#;
    let seeded = format!("{SANDBOX_TOML}seed = \"python3 seed.py\"\n");
    let r = sandbox_repo_with(&seeded, app, "UPDATE users SET legacy = 'v2' WHERE id = 7;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG810") && out.contains("unknown kind v2") && out.contains("twice"),
        "{out}"
    );
}

#[test]
fn postgres_an_old_version_test_is_run_again_on_the_same_migrated_database() {
    // The first run leaves a row, so a second one on the same rows would fail on the unique email.
    let app = r#"has() { psql "$DATABASE_URL" -XAtqc "select 1 from pg_attribute where attrelid = 'users'::regclass and attname = 'nickname'"; }
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -Xqc "insert into users (email) values ('a@b.c')" || exit 1
if [ -n "$(has)" ] && [ ! -e .flaked ]; then touch .flaked; echo "FAIL clock.test"; exit 1; fi
"#;
    let repo = |second: &str| {
        let r = pg_repo_from(
            "create table users (id serial primary key, email text not null unique, legacy text);",
            second,
        );
        r.git(&["checkout", "-q", "main"]);
        r.write("old_app.sh", app);
        r.commit("flaky tests");
        r.git(&["checkout", "-q", "pr"]);
        r.git(&["rebase", "-q", "main"]);
        r
    };
    let (code, out, err) = sandbox_check(&repo("alter table users add column nickname text;"), &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG810") && out.contains("FAIL clock.test"),
        "{out}{err}"
    );

    // A session the migrate command leaves open: PostgreSQL copies no database in use, so there is no same database
    // to run on again, and one failure stays an error.
    let r = repo("alter table users add column nickname text;");
    let held = format!(
        "{PG_APPLY}\nif [ -e migrations/0002_change.sql ]; then \
         (psql \"$DATABASE_URL\" -Xqc 'select pg_sleep(60)' > /dev/null 2>&1 &); sleep 1; fi\n"
    );
    r.write("apply.sh", &held);
    r.commit("a migrate command that leaves a session");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG810") && !out.contains("twice"),
        "{out}{err}"
    );
}

#[test]
fn postgres_says_what_it_did_not_check() {
    // A row-level security policy is outside migate's schema model: the change is named as not checked, never silent.
    let r = pg_repo(
        "alter table users enable row level security;\ncreate policy none_for_you on users using (false);",
    );
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(
        out.contains("MG801") && out.contains("policy public.users.none_for_you"),
        "{out}{err}"
    );
    // The tests connect as a superuser, which no policy restricts: they passed here, so they cannot be said to judge it.
    for key in [
        "policy public.users.none_for_you",
        "row-level security public.users",
    ] {
        let line = out.lines().find(|l| l.contains(key)).unwrap_or_default();
        assert!(
            line.contains("not judged by the base version's tests either")
                && !line.contains("only the base version's tests judged it"),
            "{key}: {out}"
        );
    }
}

/// A repository whose base grants `app` SELECT and INSERT on `users`, with `second` as the change's migration.
fn pg_grants_repo(second: &str) -> Repo {
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write("old_app.sh", PG_OLD_APP);
    r.write(
        "migrations/0001_init.sql",
        "create role app;\ncreate table users (id serial primary key, email text not null, legacy text);\n\
         grant select, insert on users to app;\ncreate function hello() returns int language sql as 'select 1';",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    r
}

/// A stand-in Squawk on PATH: it reports one constraint rule and one timeout rule, and says what it was given.
fn stub_squawk(r: &Repo) -> String {
    use std::os::unix::fs::PermissionsExt;
    let bin = r.dir.join("stub-bin");
    fs::create_dir_all(&bin).unwrap();
    let squawk = bin.join("squawk");
    fs::write(
        &squawk,
        r#"#!/bin/sh
sql=$(cat)
# The head checkout has the migration but not this stand-in, which only the repository folder holds.
here=elsewhere; [ -f migrations/0002_change.sql ] && [ ! -d stub-bin ] && here=head
cat <<JSON
[{"file":"x","line":0,"column":0,"level":"Warning","message":"index blocks writes; args: $*; run in: $here; sql: $sql","note":null,"help":"use concurrently","rule_name":"disallowed-unique-constraint","column_end":1,"line_end":0},
 {"file":"x","line":0,"column":0,"level":"Warning","message":"no lock_timeout","note":null,"help":null,"rule_name":"require-lock-timeout","column_end":1,"line_end":0}]
JSON
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&squawk, fs::Permissions::from_mode(0o755)).unwrap();
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

#[test]
fn squawk_findings_on_added_postgres_migrations_are_mg820() {
    let r = pg_grants_repo("create index users_email on users (email);");
    let path = stub_squawk(&r);
    let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert_eq!(code, 0, "{out}{err}");
    let lines: Vec<&str> = out.lines().filter(|l| l.contains("MG820")).collect();
    assert!(
        lines.len() == 1
            && lines[0].starts_with("warning")
            && lines[0].contains("disallowed-unique-constraint (migrations/0002_change.sql:1)")
            && lines[0].contains(
                "args: --reporter json --stdin-filepath migrations/0002_change.sql --exclude \
                     prefer-robust-stmts,ban-drop-column,renaming-column,adding-required-field;"
            )
            && lines[0].contains("run in: head;")
            && lines[0].contains("sql: create index users_email on users (email);"),
        "{out}"
    );
    // Production's version goes to Squawk, which judges some rules by it.
    r.write(
        "migate.toml",
        &format!("{PG_TOML}target_version = \"15\"\n"),
    );
    r.commit("production runs 15");
    let (_, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert!(out.contains("--pg-version 15;"), "{out}{err}");
    // A project that configures Squawk gets its own rules: `--exclude` would replace its list.
    r.write(".squawk.toml", "excluded_rules = []\n");
    r.commit("configure squawk");
    let (_, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert!(
        out.contains("--stdin-filepath migrations/0002_change.sql --pg-version 15;"),
        "{out}{err}"
    );
    // Not installed, it is simply not run. Without target_version: on a server of another major that alone is exit 3.
    r.write("migate.toml", PG_TOML);
    r.commit("production's version unstated");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(code == 0 && !out.contains("MG820"), "{out}{err}");
    // A SQLite sandbox does not run it.
    let r = sandbox_repo(SANDBOX_TOML, "CREATE INDEX users_email ON users (email);");
    let path = stub_squawk(&r);
    let (_, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert!(!out.contains("MG820"), "{out}{err}");
}

#[test]
fn sandbox_settings_are_refused_on_sqlite() {
    let r = sandbox_repo(
        &format!("{SANDBOX_TOML}settings = {{ lock_timeout = \"5s\" }}\n"),
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(
        code == 3 && err.contains("`settings` under [sandbox] apply to a PostgreSQL sandbox only"),
        "{code}: {out}{err}"
    );
}

#[test]
fn postgres_a_lock_taken_on_a_live_table_without_a_timeout_is_mg411() {
    let mg411 = |out: &str| {
        out.lines()
            .filter(|l| l.contains("MG411"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let (code, out, err) = sandbox_check(
        &pg_grants_repo("alter table users add column nickname text;"),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    let lines = mg411(&out);
    assert!(
        lines.len() == 1
            && lines[0].starts_with("warning")
            && lines[0].contains("public.users")
            && lines[0].contains("ALTER TABLE waits for a lock on this table with no lock timeout")
            && lines[0].contains("every query after it"),
        "{out}"
    );
    // A plain index build, and a new table that references a live one, lock the live one against writes.
    for (change, statement) in [
        ("create index users_email on users (email);", "CREATE INDEX"),
        (
            "create table posts (id int primary key, user_id int references users);",
            "CREATE TABLE",
        ),
    ] {
        let (_, out, err) = sandbox_check(&pg_grants_repo(change), &[]);
        let lines = mg411(&out);
        assert!(
            lines.len() == 1
                && lines[0].contains("public.users")
                && lines[0].contains(&format!("{statement} waits"))
                && lines[0].contains("every write after it"),
            "{change}: {out}{err}"
        );
    }
    // A migration running as a role that cannot write migate's record is still watched, not broken.
    let (code, out, err) = sandbox_check(
        &pg_grants_repo(
            "alter table users owner to app;\nset role app;\nalter table users add column nickname text;",
        ),
        &[],
    );
    assert!(code == 0 && mg411(&out).len() == 1, "{out}{err}");
    // A timeout production sets on the role or connection, given as a sandbox setting, counts too.
    let r = pg_grants_repo("alter table users add column nickname text;");
    r.write(
        "migate.toml",
        &format!("{PG_TOML}settings = {{ lock_timeout = \"5s\" }}\n"),
    );
    r.commit("production's role sets a lock timeout");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(code == 0 && mg411(&out).is_empty(), "{out}{err}");
    // A timeout, a lock that lets writes through, and a table the same change creates are fine; so is a lock the
    // migrator took on its own table earlier in the transaction, which is not the statement's.
    for change in [
        "begin;\nlock table d1_migrations in exclusive mode;\ncreate table posts (id int primary key);\ncommit;",
        "set lock_timeout = '5s';\nalter table users add column nickname text;",
        "set statement_timeout = '5s';\nalter table users add column nickname text;",
        "create index concurrently users_email on users (email);",
        "create table posts (id int primary key);\nalter table posts add column body text;",
    ] {
        let (code, out, err) = sandbox_check(&pg_grants_repo(change), &[]);
        assert_eq!(code, 0, "{change}: {out}{err}");
        assert!(mg411(&out).is_empty(), "{change}: {out}");
    }
}

#[test]
fn postgres_a_plain_index_build_on_a_live_table_is_mg414() {
    let mg414 = |out: &str| {
        out.lines()
            .filter(|l| l.contains("MG414"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    // A lock timeout bounds only the wait: the build still blocks writes for as long as it runs.
    for change in [
        "create index users_email on users (email);",
        "set lock_timeout = '5s';\ncreate index users_email on users (email);",
    ] {
        let (code, out, err) = sandbox_check(&pg_grants_repo(change), &[]);
        assert_eq!(code, 0, "{change}: {out}{err}");
        let lines = mg414(&out);
        assert!(
            lines.len() == 1
                && lines[0].starts_with("warning")
                && lines[0].contains("public.users")
                && lines[0].contains("CREATE INDEX CONCURRENTLY"),
            "{change}: {out}"
        );
    }
    for change in [
        "create index concurrently users_email on users (email);",
        "create table posts (id int primary key, body text);\ncreate index posts_body on posts (body);",
    ] {
        let (code, out, err) = sandbox_check(&pg_grants_repo(change), &[]);
        assert_eq!(code, 0, "{change}: {out}{err}");
        assert!(mg414(&out).is_empty(), "{change}: {out}");
    }
}

#[test]
fn postgres_a_revoked_privilege_the_old_version_may_need_is_mg211() {
    // The tests connect as a superuser and pass; the diff of privileges is what sees the revoke.
    let (code, out, err) = sandbox_check(&pg_grants_repo("revoke insert on users from app;"), &[]);
    assert_eq!(code, 2, "{out}{err}");
    let line = out
        .lines()
        .find(|l| l.contains("MG211"))
        .unwrap_or_default();
    assert!(
        line.starts_with("error")
            && line.contains("public.users (migrations/0002_change.sql:1)")
            && line.contains("app loses INSERT on this table"),
        "{out}"
    );
    // The last ordinary role with any right on the table losing them all: superusers keep theirs but are not listed,
    // so the table still exists although no listed privilege names it.
    let (code, out, err) = sandbox_check(&pg_grants_repo("revoke all on users from app;"), &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG211")
            && l.contains("app loses SELECT on this table")),
        "{out}"
    );
    let accepted = pg_grants_repo(
        "-- migate: contract privilege-revoked users -- the app connects as owner since v3\n\
         revoke insert on users from app;",
    );
    let (code, out, err) = sandbox_check(&accepted, &[]);
    assert_eq!(code, 0, "{out}{err}");
    // Granting more takes nothing away, a new owner is no loss (the superuser that owned it needs no privilege), and a
    // role keeps what it now inherits from another.
    for change in [
        "grant update on users to app;",
        "alter table users owner to app;",
        "create role writers;\ngrant insert on users to writers;\ngrant writers to app;\nrevoke insert on users from app;",
    ] {
        let (code, out, err) = sandbox_check(&pg_grants_repo(change), &[]);
        assert_eq!(code, 0, "{change}: {out}{err}");
        assert!(!out.contains("MG211"), "{change}: {out}");
    }
    // PUBLIC's EXECUTE narrowed to the app's role: a warning, not a block.
    let (code, out, err) = sandbox_check(
        &pg_grants_repo(
            "revoke execute on function hello() from public;\ngrant execute on function hello() to app;",
        ),
        &[],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("warning")
            && l.contains("MG211")
            && l.contains("public.hello()")
            && l.contains("every role but app (PUBLIC) loses EXECUTE")),
        "{out}"
    );
}

#[test]
fn postgres_counts_values_in_a_table_wider_than_fifty_columns() {
    // Postgres functions take at most 100 arguments; a count per column must not become one call's arguments.
    let cols: Vec<String> = (0..62).map(|i| format!("c{i} text")).collect();
    let r = pg_repo(&format!("create table wide ({});", cols.join(", ")));
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn a_constraint_on_a_new_column_the_migration_fills_stays_an_error() {
    // The column is new, but the migration backfills it: production rows can collide under the UNIQUE index.
    let seeded = SANDBOX_TOML
        .replace("test = \"python3 old_app.py\"\n", "")
        .replace("[sandbox]\n", "[sandbox]\nseed = \"python3 seed.py\"\n");
    let r = sandbox_repo(
        &seeded,
        "ALTER TABLE users ADD COLUMN slug TEXT;\nUPDATE users SET slug = lower(email);\nCREATE UNIQUE INDEX users_slug ON users (slug);",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG302"), "{out}");
}

#[test]
fn a_suite_that_only_reads_does_not_vouch_for_a_trigger_that_rejects_writes() {
    // The old app writes users in production; its tests only read them. Passing tests cannot clear this trigger.
    const READS_ONLY: &str = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
print(con.execute("SELECT id, email, legacy FROM users").fetchall())
"#;
    let r = sandbox_repo_with(
        SANDBOX_TOML,
        READS_ONLY,
        "CREATE TRIGGER no_new_users BEFORE INSERT ON users BEGIN SELECT RAISE(ABORT, 'closed'); END;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG503"), "{out}");
}

#[test]
fn a_migration_that_fails_on_the_rows_present_says_which_rows() {
    // Rows production holds already collide: the new UNIQUE index fails on them, not on its own SQL, and the message
    // must say so.
    let r = sandbox_repo_full(
        SANDBOX_TOML,
        OLD_APP,
        &format!("{INIT}\nINSERT INTO users (email) VALUES ('dup@b.c'), ('dup@b.c');"),
        "CREATE UNIQUE INDEX users_email ON users (email);",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG803") && out.contains("main.users ("),
        "{out}"
    );
}

#[test]
fn an_interrupt_as_initdb_finishes_leaves_no_server() {
    // The handler's clean-up takes a while (the new cluster's files); a server must not start meanwhile and then
    // outlive the run. The window is narrow, so three attempts: the old code left a server in 5 of 6 single attempts.
    for attempt in 0..3 {
        assert!(
            !interrupt_as_initdb_finishes(attempt),
            "attempt {attempt}: a server outlived the run"
        );
    }
}

/// Interrupt a run the moment initdb finishes; whether a server it started is still running afterwards.
fn interrupt_as_initdb_finishes(attempt: u32) -> bool {
    let r = pg_repo("select 1;");
    let done = r.dir.join(format!("initdb.done.{attempt}"));
    let pid_file = r.dir.join(format!("server.pid.{attempt}"));
    let bin = fake_pg_bin(
        &r.dir,
        &format!("echo $$ > {}\nexec sleep 60", pid_file.display()),
    );
    let real_initdb = fs::read_link(bin.join("initdb")).unwrap();
    fs::remove_file(bin.join("initdb")).unwrap();
    fs::write(
        bin.join("initdb"),
        format!(
            "#!/bin/sh\n{} \"$@\"; s=$?; touch {}; sleep 0.02; exit $s\n",
            real_initdb.display(),
            done.display()
        ),
    )
    .unwrap();
    Command::new("chmod")
        .args(["+x", &bin.join("initdb").to_string_lossy()])
        .status()
        .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("check")
        .env("MIGATE_PG_BIN", &bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Bounded: if migate stops before initdb finishes, fail with its own words instead of waiting forever.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut child = child;
    while !done.exists() {
        if child.try_wait().unwrap().is_some() {
            let out = child.wait_with_output().unwrap();
            panic!(
                "migate stopped before initdb finished: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert!(
            std::time::Instant::now() < deadline,
            "initdb did not finish within 60 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert_eq!(child.wait_with_output().unwrap().status.code(), Some(3));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let Ok(server) = fs::read_to_string(&pid_file) else {
        return false; // never started
    };
    let alive = Command::new("kill")
        .args(["-0", server.trim()])
        .status()
        .unwrap()
        .success();
    if alive {
        let _ = Command::new("kill").args(["-KILL", server.trim()]).status();
    }
    alive
}

#[test]
fn sqlite_names_a_changed_virtual_table_as_not_checked() {
    let r = sandbox_repo_full(
        SANDBOX_TOML,
        OLD_APP,
        &format!("{INIT}\nCREATE VIRTUAL TABLE docs USING fts5(title, body, tokenize = 'porter');"),
        "DROP TABLE docs;\nCREATE VIRTUAL TABLE docs USING fts5(title, body, tokenize = 'unicode61');",
    );
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(
        out.contains("MG801") && out.contains("virtual table main.docs"),
        "{out}{err}"
    );
}

/// The applier, then the header bytes a newer SQLite writes: bytes 96-99 hold the version of the last writer, and
/// SQLite itself never reads them, so this is what a file from SQLite 3.99.0 looks like to a reader.
const APPLY_AS_NEWER_SQLITE: &str = r#"python3 apply.py && python3 -c "import os; f = open(os.environ['D1_PATH'], 'r+b'); f.seek(96); f.write((3099000).to_bytes(4, 'big'))" "#;

#[test]
fn a_database_written_by_a_newer_sqlite_is_flagged() {
    let newer = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        &format!("migrate = \"\"\"{APPLY_AS_NEWER_SQLITE}\"\"\""),
    );
    let r = sandbox_repo(&newer, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "a warning, not an error: {out}{err}");
    assert!(
        out.contains("warning MG805") && out.contains("SQLite 3.99.0"),
        "{out}"
    );
}

#[test]
fn a_database_written_by_an_older_or_the_same_sqlite_is_not_flagged() {
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG805"), "{out}");
}

fn with_target(config: &str, target: &str) -> String {
    config.replacen(
        "[sandbox]\n",
        &format!("[sandbox]\ntarget_version = \"{target}\"\n"),
        1,
    )
}

#[test]
fn sqlite_syntax_newer_than_production_is_an_error() {
    let r = sandbox_repo(
        &with_target(SANDBOX_TOML, "3.31"),
        "CREATE TABLE plain (id INTEGER);\nCREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT) STRICT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG701  STRICT table (migrations/0002_change.sql:2)")
            && out.contains("3.37.0"),
        "{out}"
    );
    assert!(
        out.contains("note    MG806"),
        "the sandbox's SQLite is newer than 3.31: {out}"
    );
}

/// A Payload-shaped project: migrations are TypeScript files whose SQL sits in a template string; `apply_ts.py` runs
/// it and records each migration in `payload_migrations`, as Payload does.
const APPLY_TS: &str = r#"import os, pathlib, re, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"], isolation_level=None)
con.execute("CREATE TABLE IF NOT EXISTS payload_migrations (id INTEGER PRIMARY KEY, name TEXT UNIQUE, batch INTEGER)")
done = {r[0] for r in con.execute("SELECT name FROM payload_migrations")}
for f in sorted(pathlib.Path("migrations").glob("*.ts")):
    if f.stem not in done:
        con.executescript(re.search(r"sql`([^`]*)`", f.read_text()).group(1))
        con.execute("INSERT INTO payload_migrations (name, batch) VALUES (?, 1)", (f.stem,))
"#;

#[test]
fn a_non_sql_migration_is_checked_through_the_schema_it_leaves() {
    let config = SANDBOX_TOML
        .replace("wrangler-d1", "payload")
        .replace("apply.py", "apply_ts.py");
    let r = Repo::new();
    r.write("migate.toml", &with_target(&config, "3.31"));
    r.write("apply_ts.py", APPLY_TS);
    r.write("old_app.py", OLD_APP);
    r.write(
        "migrations/20260101_000000_init.ts",
        &format!("export const up = sql`{INIT}`\n"),
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/20260102_000000_notes.ts",
        "export const up = sql`CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT) STRICT;`\n",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG701  main.notes (migrations/20260102_000000_notes.ts:1): STRICT table in the table this change leaves")
            && out.contains("3.37.0"),
        "{out}"
    );
    assert!(
        out.contains("warning MG801")
            && out.contains("such as ALTER TABLE ... DROP COLUMN, was not"),
        "what the schema cannot show is still said: {out}"
    );
    assert!(
        out.contains("the schema other migrations leave"),
        "MG806 claims only what ran: {out}"
    );
}

#[test]
fn only_what_a_non_sql_migration_adds_or_changes_is_scanned() {
    // Base already holds a STRICT table (production runs it, whatever target_version says); head only adds a column.
    let config = SANDBOX_TOML
        .replace("wrangler-d1", "payload")
        .replace("apply.py", "apply_ts.py");
    let r = Repo::new();
    r.write("migate.toml", &with_target(&config, "3.31"));
    r.write("apply_ts.py", APPLY_TS);
    r.write("old_app.py", OLD_APP);
    r.write(
        "migrations/20260101_000000_init.ts",
        &format!("export const up = sql`{INIT} CREATE TABLE old_strict (id INTEGER) STRICT;`\n"),
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/20260102_000000_nickname.ts",
        "export const up = sql`ALTER TABLE users ADD COLUMN nickname TEXT;`\n",
    );
    r.commit("change");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG701  main.old_strict"), "{out}");
    assert!(out.contains("warning MG801"), "{out}");
}

#[test]
fn sqlite_syntax_production_can_run_passes() {
    let r = sandbox_repo(
        &with_target(SANDBOX_TOML, "3.99"),
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT) STRICT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG701") && !out.contains("MG806"), "{out}");
}

#[test]
fn a_target_version_that_names_no_release_cannot_check() {
    let r = sandbox_repo(&with_target(SANDBOX_TOML, "latest"), "SELECT 1;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("target_version") && err.contains("latest"),
        "{err}"
    );
}

#[test]
fn postgres_without_productions_version_installed_says_so() {
    let r = pg_repo("alter table users add column nickname text;");
    std::fs::write(r.dir.join("migate.toml"), with_target(PG_TOML, "9")).unwrap();
    r.commit("target 9");
    let (code, out, err) = sandbox_check(&r, &[]);
    // PostgreSQL has no list of newer syntax: on another major, nothing version-specific was checked, so no pass.
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("could not check") && err.contains("MG806"),
        "{err}"
    );
    assert!(
        out.contains("warning MG806")
            && out.contains("PostgreSQL 9")
            && out.contains("syntax and behaviour that differ between the two were not checked"),
        "{out}"
    );
}

#[test]
fn postgres_runs_on_productions_major_when_it_is_installed() {
    if std::env::var_os("MIGATE_PG_BIN").is_some() {
        eprintln!("skipped: MIGATE_PG_BIN chooses the server explicitly");
        return;
    }
    let mut majors: Vec<u32> = ["/opt/homebrew/opt", "/usr/local/opt", "/usr/lib/postgresql"]
        .iter()
        .flat_map(|root| fs::read_dir(root).into_iter().flatten().flatten())
        .filter(|e| e.path().join("bin/postgres").is_file())
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .trim_start_matches("postgresql@")
                .parse()
                .ok()
        })
        .collect();
    majors.sort_unstable();
    majors.dedup();
    let [oldest, .., _] = majors[..] else {
        eprintln!("skipped: needs two PostgreSQL majors installed, found {majors:?}");
        return;
    };
    let r = pg_repo("alter table users add column nickname text;");
    std::fs::write(
        r.dir.join("migate.toml"),
        with_target(PG_TOML, &oldest.to_string()),
    )
    .unwrap();
    r.commit("target oldest");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains(&format!("sandbox: postgres {oldest}.")) && !out.contains("MG806"),
        "{out}"
    );
}

/// SANDBOX_TOML without the base tests: the rows a trigger is judged by come from the migrations alone.
fn without_tests() -> String {
    SANDBOX_TOML.replace("test = \"python3 old_app.py\"\n", "")
}

/// Two users from the base migration: one with a legacy value, one without.
const TWO_USERS: &str =
    "INSERT INTO users (id, email, legacy) VALUES (1, 'a@x', 'old'), (2, 'b@x', NULL);";

fn trigger_run(first: &str, second: &str) -> (i32, String) {
    let r = sandbox_repo_full(&without_tests(), OLD_APP, first, second);
    let (code, out, err) = sandbox_check(&r, &[]);
    (code, format!("{out}{err}"))
}

#[test]
fn a_trigger_that_refuses_a_row_the_database_holds_is_an_error_with_the_count() {
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "CREATE TRIGGER needs_legacy BEFORE INSERT ON users WHEN new.legacy IS NULL BEGIN SELECT RAISE(ABORT, 'legacy required'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.needs_legacy")
            && out.contains("1 of the 2 rows the database holds would already be refused")
            && out.contains("legacy required"),
        "{out}"
    );
}

#[test]
fn a_trigger_no_stored_row_breaks_stays_an_error() {
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "CREATE TRIGGER no_zzz BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.no_zzz")
            && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn a_trigger_on_an_empty_table_stays_an_error() {
    let (code, out) = trigger_run(
        INIT,
        "CREATE TRIGGER no_zzz BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.no_zzz")
            && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn a_row_written_back_is_not_refused_as_its_own_duplicate() {
    // Uniqueness enforced by a trigger: a copy of the row would be refused; the row itself must not be.
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "CREATE TRIGGER one_email BEFORE INSERT ON users WHEN EXISTS (SELECT 1 FROM users u WHERE u.email = new.email)
         BEGIN SELECT RAISE(ABORT, 'email taken'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.one_email")
            && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn only_the_trigger_being_judged_can_refuse() {
    // The base already has a trigger refusing every insert and one refusing every delete; neither is the new one's.
    let first = format!(
        "{INIT}\n{TWO_USERS}
CREATE TRIGGER no_inserts BEFORE INSERT ON users BEGIN SELECT RAISE(ABORT, 'closed'); END;
CREATE TRIGGER no_deletes BEFORE DELETE ON users BEGIN SELECT RAISE(ABORT, 'never delete'); END;"
    );
    let (code, out) = trigger_run(
        &first,
        "CREATE TRIGGER no_zzz BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.no_zzz")
            && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn each_kind_of_trigger_event_is_judged() {
    let first = format!("{INIT}\n{TWO_USERS}");
    for (name, body, refusal) in [
        (
            "on_update",
            "BEFORE UPDATE OF legacy ON users WHEN new.legacy = 'old' BEGIN SELECT RAISE(ABORT, 'frozen'); END",
            "frozen",
        ),
        (
            "on_delete",
            "BEFORE DELETE ON users WHEN old.id = 2 BEGIN SELECT RAISE(ABORT, 'keep two'); END",
            "keep two",
        ),
        (
            "after_insert",
            "AFTER INSERT ON users WHEN new.legacy IS NULL BEGIN SELECT RAISE(ABORT, 'set legacy'); END",
            "set legacy",
        ),
        (
            "ignored",
            "BEFORE INSERT ON users WHEN new.legacy IS NULL BEGIN SELECT RAISE(IGNORE); END",
            "did not stay written",
        ),
        (
            "rolled_back",
            "BEFORE INSERT ON users WHEN new.legacy = 'old' BEGIN SELECT RAISE(ROLLBACK, 'undo'); END",
            "undo",
        ),
    ] {
        let (code, out) = trigger_run(&first, &format!("CREATE TRIGGER {name} {body};"));
        assert_eq!(code, 2, "{name}: {out}");
        assert!(
            out.contains(&format!("error   MG503  main.users.{name}"))
                && out.contains("1 of the 2 rows the database holds would already be refused")
                && out.contains(refusal),
            "{name}: {out}"
        );
    }
}

#[test]
fn each_kind_of_table_keeps_its_rows_and_ids() {
    // A hidden rowid, AUTOINCREMENT (with a UNIQUE column), WITHOUT ROWID and a generated column: one row of two is refused
    // in each, so a row written back under a new id, or a generated value not recomputed, would show in the count.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('keep'), ('bad');
CREATE TABLE tags (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE); INSERT INTO tags (name) VALUES ('ok'), ('bad');
CREATE TABLE codes (code TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID; INSERT INTO codes VALUES ('k1', 'ok'), ('k2', 'bad');
CREATE TABLE prices (id INTEGER PRIMARY KEY, net INTEGER, gross INTEGER GENERATED ALWAYS AS (net * 2) STORED);
INSERT INTO prices (id, net) VALUES (1, 10), (2, 600);";
    let second = "CREATE TRIGGER notes_ok BEFORE INSERT ON notes WHEN new.body = 'bad' BEGIN SELECT RAISE(ABORT, 'bad note'); END;
CREATE TRIGGER tags_ok BEFORE INSERT ON tags WHEN new.name = 'bad' BEGIN SELECT RAISE(ABORT, 'bad tag'); END;
CREATE TRIGGER codes_ok BEFORE INSERT ON codes WHEN new.v = 'bad' BEGIN SELECT RAISE(ABORT, 'bad code'); END;
CREATE TRIGGER prices_ok BEFORE INSERT ON prices WHEN new.gross > 1000 BEGIN SELECT RAISE(ABORT, 'too dear'); END;";
    let (code, out) = trigger_run(first, second);
    assert_eq!(code, 2, "{out}");
    for (table, refusal) in [
        ("notes", "bad note"),
        ("tags", "bad tag"),
        ("codes", "bad code"),
        ("prices", "too dear"),
    ] {
        let line = out
            .lines()
            .find(|l| l.contains(&format!("main.{table}.{table}_ok")))
            .unwrap_or_else(|| panic!("{table}: {out}"));
        assert!(
            line.starts_with("error   MG503")
                && line.contains("1 of the 2 rows the database holds would already be refused")
                && line.contains(refusal),
            "{line}"
        );
    }
}

#[test]
fn a_changed_trigger_is_judged_and_a_dropped_one_is_not() {
    let first = format!(
        "{INIT}\n{TWO_USERS}
CREATE TRIGGER guard BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;
CREATE TRIGGER gone BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;"
    );
    let (code, out) = trigger_run(
        &first,
        "DROP TRIGGER guard;
CREATE TRIGGER guard BEFORE INSERT ON users WHEN new.legacy = 'old' BEGIN SELECT RAISE(ABORT, 'no old'); END;
DROP TRIGGER gone;",
    );
    assert_eq!(code, 2, "{out}");
    let line = |name: &str| {
        out.lines()
            .find(|l| l.contains(&format!("main.users.{name}")))
            .unwrap_or_else(|| panic!("{name}: {out}"))
            .to_string()
    };
    assert!(
        line("guard").starts_with("error   MG504")
            && line("guard")
                .contains("1 of the 2 rows the database holds would already be refused"),
        "{out}"
    );
    assert!(
        !line("gone").contains("rows"),
        "a dropped trigger refuses nothing new: {out}"
    );
}

#[test]
fn postgres_says_it_cannot_judge_a_trigger_by_its_rows_yet() {
    let r = pg_repo(
        "create function no_zzz() returns trigger language plpgsql as $$ begin raise exception 'no zzz'; end $$;
create trigger no_zzz before insert on users for each row when (new.email = 'zzz') execute function no_zzz();",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG503") && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn postgres_a_trigger_changed_through_its_function_body_is_an_error() {
    // The trigger's own definition stays the same; what it does is the function it executes.
    let first = "create table users (id serial primary key, email text not null, legacy text);
create function check_user() returns trigger language plpgsql as $$ begin return new; end $$;
create trigger check_user before insert on users for each row execute function check_user();";
    let r = pg_repo_from(
        first,
        "create or replace function check_user() returns trigger language plpgsql as $$ begin
  if new.email not like '%@corp.example' then raise exception 'only corp emails'; end if;
  return new;
end $$;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG504  public.users.check_user")
            && out.contains("changed through its function, which has a new body"),
        "{out}"
    );
    // The same function replaced by itself changes nothing.
    let same = pg_repo_from(
        first,
        "create or replace function check_user() returns trigger language plpgsql as $$ begin return new; end $$;",
    );
    let (code, out, err) = sandbox_check(&same, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG504"), "{out}");
}

#[test]
fn a_row_that_fails_for_another_reason_cannot_judge_the_trigger() {
    // A row stored while CHECK constraints were ignored: writing it again fails on the CHECK, not on the trigger.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE stock (id INTEGER PRIMARY KEY, n INTEGER CHECK (n >= 0));
PRAGMA ignore_check_constraints = ON; INSERT INTO stock VALUES (1, -5); PRAGMA ignore_check_constraints = OFF;";
    let (code, out) = trigger_run(
        first,
        "CREATE TRIGGER cap BEFORE INSERT ON stock WHEN new.n > 100 BEGIN SELECT RAISE(ABORT, 'too many'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.stock.cap") && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn a_trigger_on_a_view_stays_an_error() {
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}\nCREATE VIEW people AS SELECT id, email FROM users;"),
        "CREATE TRIGGER people_in INSTEAD OF INSERT ON people BEGIN INSERT INTO users (email) VALUES (new.email); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.people.people_in")
            && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn a_trigger_naming_its_table_in_another_case_is_judged_not_fatal() {
    // SQLite names are case-insensitive; the trigger keeps the table's name as written in its own SQL.
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "CREATE TRIGGER g BEFORE INSERT ON USERS WHEN new.legacy IS NULL BEGIN SELECT RAISE(ABORT, 'legacy required'); END;
",
    );
    assert_ne!(code, 3, "the run must not be lost: {out}");
    assert!(
        out.contains("error   MG503") && out.contains("legacy required"),
        "{out}"
    );
}

#[test]
fn rows_that_satisfy_a_trigger_do_not_clear_it_when_the_old_app_writes_differently() {
    // The migration fills a new column and requires it: every stored row passes, every insert from the old app (which
    // does not know the column) is refused. Rows the database holds cannot vouch for the old app's writes.
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "ALTER TABLE users ADD COLUMN tenant TEXT; UPDATE users SET tenant = 't1';
CREATE TRIGGER need_tenant BEFORE INSERT ON users WHEN new.tenant IS NULL BEGIN SELECT RAISE(ABORT, 'tenant required'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.need_tenant"),
        "{out}"
    );
}

#[test]
fn a_column_named_rowid_does_not_make_up_refusals() {
    // The table's own `rowid` column hides SQLite's row id under that name; the probe must find rows by another alias.
    let (code, out) = trigger_run(
        "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE t (rowid TEXT, v TEXT); INSERT INTO t VALUES (NULL, 'ok'), (NULL, 'ok2');",
        "CREATE TRIGGER never BEFORE INSERT ON t WHEN new.v = 'never' BEGIN SELECT RAISE(ABORT, 'never'); END;",
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.t.never") && !out.contains("would already be refused"),
        "{out}"
    );
}

#[test]
fn a_trigger_that_undoes_a_write_is_described_as_such() {
    // No RAISE in the body: the row is written, then deleted by the trigger itself.
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        "CREATE TRIGGER undo AFTER INSERT ON users WHEN new.legacy IS NULL BEGIN DELETE FROM users WHERE id = new.id; END;",
    );
    assert_eq!(code, 2, "{out}");
    let line = out
        .lines()
        .find(|l| l.contains("main.users.undo"))
        .unwrap_or_default();
    assert!(
        line.contains("1 of the 2 rows")
            && line.contains("did not stay written")
            && !line.contains("RAISE(IGNORE)"),
        "{line}"
    );
}

#[test]
fn a_trigger_error_prints_the_marker_that_accepts_it() {
    let trigger = "CREATE TRIGGER no_zzz BEFORE INSERT ON users WHEN new.legacy = 'zzz' BEGIN SELECT RAISE(ABORT, 'no zzz'); END;";
    let (code, out) = trigger_run(&format!("{INIT}\n{TWO_USERS}"), trigger);
    assert_eq!(code, 2, "{out}");
    let line = out
        .lines()
        .find(|l| l.contains("main.users.no_zzz"))
        .unwrap_or_default();
    let start = line
        .find("`migate: contract")
        .unwrap_or_else(|| panic!("no marker offered: {line}"))
        + 1;
    let marker = &line[start..start + line[start..].find('`').unwrap()];
    assert_eq!(
        marker,
        "migate: contract add-trigger users.no_zzz -- <why the old app never writes a row it refuses>"
    );
    // Pasted unedited, its placeholder is no reason: the error stays and the marker is MG901.
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        &format!("-- {marker}\n{trigger}"),
    );
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG503  main.users.no_zzz")
            && out.contains("error   MG901")
            && out.contains("placeholder"),
        "{out}"
    );
    // Pasted into the migration with a reason, it accepts the finding.
    let pasted = marker.replace(
        "<why the old app never writes a row it refuses>",
        "the old app never sets legacy",
    );
    let (code, out) = trigger_run(
        &format!("{INIT}\n{TWO_USERS}"),
        &format!("-- {pasted}\n{trigger}"),
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("note    MG503  main.users.no_zzz")
            && out.contains("accepted by the contract"),
        "{out}"
    );
}

#[test]
fn a_migrate_command_that_cannot_run_is_reported_as_itself() {
    // The dogfood's case: the tool is not installed where the command runs. Nothing says the database was at fault.
    let broken = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        "migrate = \"echo 'npx canceled due to missing packages' >&2; exit 1\"",
    );
    let r = sandbox_repo(&broken, "SELECT 1;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("the migrate command failed at main")
            && err.contains("npx canceled due to missing packages")
            && err.contains("exit 1")
            && !err.contains("empty database"),
        "{err}"
    );
}

#[test]
fn the_bundled_npx_command_runs_in_a_project_that_pins_pnpm() {
    // npm 10.9 and later refuse every npx call (EBADDEVENGINES) where devEngines names another package manager, as
    // `pnpm init` writes it. A stand-in for Wrangler: `npx` itself is the real one, and downloads nothing.
    let config = "migrator = \"wrangler-d1\"\nbase = \"main\"\n[sandbox]\ndatabase_name = \"app\"\nsetup = \"sh install.sh\"\n";
    let r = sandbox_repo(config, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.write(
        "package.json",
        r#"{"name": "app", "version": "1.0.0", "devEngines": {"packageManager": {"name": "pnpm", "onFail": "error"}}}"#,
    );
    // Like Wrangler, it writes where --persist-to (its last argument) says.
    r.write(
        "wrangler.sh",
        "#!/bin/sh\nfor dir; do :; done\ndir=$dir/v3/d1/miniflare-D1DatabaseObject\nmkdir -p \"$dir\" && D1_PATH=$dir/app.sqlite exec python3 apply.py\n",
    );
    r.write(
        "install.sh",
        "mkdir -p node_modules/.bin && cp wrangler.sh node_modules/.bin/wrangler && chmod +x node_modules/.bin/wrangler\n",
    );
    r.write(".gitignore", "node_modules\n");
    r.commit("pnpm");
    r.git(&["branch", "-f", "main", "pr"]);
    r.write(
        "migrations/0003_more.sql",
        "ALTER TABLE users ADD COLUMN age INTEGER;",
    );
    r.commit("more");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("main.users.age"), "the migration ran: {out}");
}

#[test]
fn a_base_migrate_that_fails_once_is_retried() {
    // Fails the first time only, as a dropped connection does, then applies normally.
    let flaky = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        "migrate = 'if [ ! -e {dir}/blip ]; then touch {dir}/blip; echo \"read ECONNRESET\" >&2; exit 1; fi; python3 apply.py'",
    );
    let r = sandbox_repo(&flaky, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        err.contains("ECONNRESET") && err.contains("again"),
        "the first failure is shown: {err}"
    );
}

#[test]
fn a_head_migrate_failure_is_never_retried() {
    // Fails once in each checkout: base is retried (set-up), head is not (its failure is the finding MG803).
    let flaky = SANDBOX_TOML.replace(
        "migrate = \"python3 apply.py\"",
        "migrate = 'if [ ! -e .blip ]; then touch .blip; echo \"read ECONNRESET\" >&2; exit 1; fi; python3 apply.py'",
    );
    let r = sandbox_repo(&flaky, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG803"), "{out}");
}

#[test]
fn setup_writes_the_gitignored_config_a_suite_needs() {
    // The suite reads a gitignored .env; checkouts are fresh, so only setup can provide it, from the committed example.
    let needs_env = "import os, sys\nif not os.path.exists('.env'):\n    sys.exit('missing .env')\nexec(open('old_app_real.py').read())\n";
    let build = |config: &str| {
        let r = Repo::new();
        r.write("migate.toml", config);
        r.write("apply.py", APPLY);
        r.write("old_app_real.py", OLD_APP);
        r.write("old_app.py", needs_env);
        r.write(".gitignore", ".env\n");
        r.write(".env.example", "SECRET=made-up\n");
        r.write("migrations/0001_init.sql", INIT);
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write(
            "migrations/0002_change.sql",
            "ALTER TABLE users ADD COLUMN nickname TEXT;",
        );
        r.commit("change");
        sandbox_check(&r, &[])
    };
    let (code, _, err) = build(SANDBOX_TOML);
    assert_eq!(
        code, 3,
        "without setup the suite cannot even run at base: {err}"
    );
    let with_setup = SANDBOX_TOML.replace(
        "[sandbox]\n",
        "[sandbox]\nsetup = \"cp .env.example .env\"\n",
    );
    let (code, out, err) = build(&with_setup);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn project_tools_keep_their_logs_and_registry_inside_the_run() {
    // Wrangler writes its debug logs and dev registry under HOME unless told otherwise; telemetry is off in a sandbox.
    let seen = std::env::temp_dir().join(format!("migate-env-seen-{}", std::process::id()));
    let _gone = Gone(seen.clone());
    let probe = format!(
        "migrate = 'printf \"%s|%s|%s|%s\" \"$WRANGLER_LOG_PATH\" \"$WRANGLER_REGISTRY_PATH\" \"$WRANGLER_SEND_METRICS\" \"$(ls -a {{dir}}/.. | grep -c metadata_never_index)\" > {}; python3 apply.py'",
        seen.display()
    );
    let config = SANDBOX_TOML.replace("migrate = \"python3 apply.py\"", &probe);
    let r = sandbox_repo(&config, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    let got = fs::read_to_string(&seen).unwrap();
    let parts: Vec<&str> = got.split('|').collect();
    assert!(
        parts[0].contains("/migate/run-") && parts[1].contains("/migate/run-"),
        "{got}"
    );
    assert_eq!((parts[2], parts[3]), ("false", "1"), "{got}");
}

#[test]
fn the_full_output_of_every_command_can_be_kept() {
    let kept = std::env::temp_dir().join(format!("migate-kept-{}", std::process::id()));
    let _gone = Gone(kept.clone());
    let config = SANDBOX_TOML.replace(
        "[sandbox]\n",
        &format!("[sandbox]\nkeep_output = \"{}\"\n", kept.display()),
    );
    let r = sandbox_repo(&config, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    let mut names: Vec<String> = fs::read_dir(&kept)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert!(
        names.iter().any(|n| n.ends_with("base-migrate.log"))
            && names.iter().any(|n| n.ends_with("head-test.log")),
        "{names:?}"
    );
    let head_test = names.iter().find(|n| n.ends_with("head-test.log")).unwrap();
    assert!(
        fs::read_to_string(kept.join(head_test))
            .unwrap()
            .contains("a@b.c"),
        "the old app's own output is kept whole"
    );
}

#[test]
fn a_column_is_placed_in_the_migration_that_adds_it() {
    // Two new migrations: the first adds the column, the second only mentions it.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.write(
        "migrations/0003_rules.sql",
        "CREATE INDEX users_nickname ON users (nickname);",
    );
    r.commit("rules");
    let (_, out, err) = sandbox_check(&r, &[]);
    let line = out
        .lines()
        .find(|l| l.contains("main.users.nickname "))
        .unwrap_or_else(|| panic!("{out}{err}"));
    assert!(line.contains("(migrations/0002_change.sql:1)"), "{line}");
}

#[test]
fn a_finding_the_migrations_never_name_says_its_line_is_unknown() {
    // A parent rebuild nulls the children's reference: the migration never names posts.user_id, so no line is it.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users ON DELETE SET NULL);";
    let rebuild = "CREATE TABLE users_new (id INTEGER PRIMARY KEY, email TEXT, legacy TEXT);
INSERT INTO users_new SELECT id, email, legacy FROM users;
DROP TABLE users;
ALTER TABLE users_new RENAME TO users;";
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo_full(&seeded, OLD_APP, first, rebuild);
    let (_, out, err) = sandbox_check(&r, &[]);
    let line = out
        .lines()
        .find(|l| l.contains("main.posts.user_id"))
        .unwrap_or_else(|| panic!("{out}{err}"));
    assert!(line.contains("(migrations/0002_change.sql)"), "{line}");
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["check", "--format", "json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let f = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["object"] == "main.posts.user_id")
        .unwrap()
        .clone();
    assert!(f["line"].is_null(), "{f}");
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .args(["check", "--format", "sarif"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let res = v["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["message"]["text"]
                .as_str()
                .unwrap()
                .starts_with("main.posts.user_id")
        })
        .unwrap()
        .clone();
    assert!(
        res["locations"][0]["physicalLocation"]
            .get("region")
            .is_none(),
        "{res}"
    );
}

/// SHA-256 of `bytes` in hex, as a project's own tooling would compute it (Python's hashlib, present wherever CI is).
fn raw_sha256(bytes: &[u8]) -> String {
    let path =
        std::env::temp_dir().join(format!("migate-sha-{}-{}", std::process::id(), bytes.len()));
    let _gone = Gone(path.clone());
    fs::write(&path, bytes).unwrap();
    let out = Command::new("python3")
        .args([
            "-I",
            "-c",
            "import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],'rb').read()).hexdigest())",
        ])
        .arg(&path)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

const OWN_LEDGER_TOML: &str = "migrator = \"rails\"\nbase = \"main\"\nledger = \"deployed.json\"\nledger_format = \"sha256\"\n";

#[test]
fn a_projects_own_sha256_ledger_is_read_with_raw_bytes() {
    // CRLF line endings: the raw bytes' hash is what the project's tooling records, and it differs from a normalised one.
    let source = "class CreateOrders < ActiveRecord::Migration[8.1]\r\n  def change\r\n    create_table :orders\r\n  end\r\nend\r\n";
    let r = Repo::new();
    r.write("migate.toml", OWN_LEDGER_TOML);
    r.write(ORDERS, source);
    // A second, later migration that production has not run, so moving the first away leaves a project to check.
    r.write(
        TOTAL,
        "class AddTotal < ActiveRecord::Migration[8.1]\nend\n",
    );
    r.write(
        "deployed.json",
        &format!(
            "{{\"20260101000000_create_orders\": \"{}\"}}\n",
            raw_sha256(source.as_bytes())
        ),
    );
    r.commit("base");
    r.git(&["checkout", "-q", "-b", "pr"]);
    let run = || {
        let out = r.migate(&["check"]);
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = run();
    assert_eq!(code, 0, "unchanged: {out}{err}");
    r.write(ORDERS, &source.replace(":orders", ":purchases"));
    let (code, out, _) = run();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("error   MG001")
            && out.contains("the record holds the whole file's hash only"),
        "{out}"
    );
    // Moved out of the migrations folder: gone, as far as the migrator is concerned.
    r.git(&["mv", "-f", ORDERS, "elsewhere.rb"]);
    let (code, out, err) = run();
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG002"), "{out}");
}

#[test]
fn ledger_record_runs_at_once_keep_every_entry() {
    // Each run reads the ledger, adds its id and writes it back: unserialized, the last write drops the others.
    let r = Repo::new();
    r.write("migate.toml", "migrator = \"wrangler-d1\"\n");
    let ids: Vec<String> = (1..=16).map(|i| format!("{i:04}_t{i}.sql")).collect();
    for id in &ids {
        r.write(&format!("migrations/{id}"), "select 1;");
    }
    r.commit("init");
    let runs: Vec<_> = ids
        .iter()
        .map(|id| {
            Command::new(env!("CARGO_BIN_EXE_migate"))
                .current_dir(&r.dir)
                .args(["ledger", "record", id])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for run in runs {
        let out = run.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let ledger: serde_json::Value = serde_json::from_str(&r.read("migate-ledger.json")).unwrap();
    let lost: Vec<&String> = ids
        .iter()
        .filter(|id| ledger.get(id.as_str()).is_none())
        .collect();
    assert!(lost.is_empty(), "recorded, then lost: {lost:?}");
}

#[test]
fn recording_into_a_sha256_ledger_keeps_its_format() {
    let source = "class CreateOrders < ActiveRecord::Migration[8.1]\r\nend\r\n";
    let r = Repo::new();
    r.write("migate.toml", OWN_LEDGER_TOML);
    r.write(ORDERS, source);
    r.write("deployed.json", "{}\n");
    let out = r.migate(&["ledger", "record", "20260101000000_create_orders"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(&r.read("deployed.json")).unwrap();
    assert_eq!(
        v["20260101000000_create_orders"],
        serde_json::json!(raw_sha256(source.as_bytes())),
        "{v}"
    );
}

const DROP_LEGACY: &str = "ALTER TABLE users DROP COLUMN legacy;";

#[test]
fn a_projects_own_contract_marker_accepts_its_file() {
    let config = SANDBOX_TOML.replace("[sandbox]\n", "[sandbox]\ncontract_marker = \"CONTRACT\"\n");
    let marked = sandbox_repo_with(
        &config,
        OLD_APP_WITHOUT_LEGACY,
        &format!("-- CONTRACT: the app stopped reading legacy in v42\n{DROP_LEGACY}"),
    );
    let (code, out, err) = sandbox_check(&marked, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("note    MG201") && out.contains("the app stopped reading legacy in v42"),
        "{out}"
    );
    let unmarked = sandbox_repo_with(&config, OLD_APP_WITHOUT_LEGACY, DROP_LEGACY);
    let (code, out, _) = sandbox_check(&unmarked, &[]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("error   MG201"), "{out}");
    // The docs' `CONTRACT: <why>` copied as it is accepts nothing.
    let placeholder = sandbox_repo_with(
        &config,
        OLD_APP_WITHOUT_LEGACY,
        &format!("-- CONTRACT: <why>\n{DROP_LEGACY}"),
    );
    let (code, out, _) = sandbox_check(&placeholder, &[]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("error   MG201"), "{out}");
}

#[test]
fn a_projects_marker_does_not_accept_a_finding_whose_line_is_unknown() {
    // The rebuild never names posts.user_id: its place in the marked file is a guess, so the file's marker cannot cover it.
    let first = "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, legacy TEXT);
CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users ON DELETE SET NULL);";
    let rebuild = "-- CONTRACT: rebuilding users to drop a constraint
CREATE TABLE users_new (id INTEGER PRIMARY KEY, email TEXT, legacy TEXT);
INSERT INTO users_new SELECT id, email, legacy FROM users;
DROP TABLE users;
ALTER TABLE users_new RENAME TO users;";
    let config = SANDBOX_TOML
        .replace("[sandbox]\n", "[sandbox]\ncontract_marker = \"CONTRACT\"\n")
        .replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo_full(&config, OLD_APP, first, rebuild);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("error   MG106  main.posts.user_id"), "{out}");
}

#[test]
fn a_hosts_own_table_is_neither_schema_nor_data() {
    // Cloudflare D1 keeps _cf_KV in every database for itself (listed in tools.toml); what happens to it is not the
    // project's change.
    let r = sandbox_repo_full(
        &without_tests(),
        OLD_APP,
        &format!(
            "{INIT}\nCREATE TABLE _cf_KV (key TEXT PRIMARY KEY, value BLOB);\nINSERT INTO _cf_KV VALUES ('k', 'v');"
        ),
        "DELETE FROM _cf_KV;\nALTER TABLE _cf_KV ADD COLUMN extra TEXT;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(!out.contains("_cf_KV"), "{out}{err}");
    assert_ne!(code, 2, "{out}{err}");
}

#[test]
fn a_tools_folder_is_never_searched_for_migrations() {
    // A dependency shipping its own migrations, committed (so git does not ignore it): not the project's.
    let r = Repo::new();
    r.write("migrations/0001_init.sql", "CREATE TABLE t (a);");
    r.write(
        "node_modules/some-dep/migrations/0002_dep.sql",
        "CREATE TABLE dep (a);",
    );
    r.commit("init");
    let out = r.migate(&["check", "--migrator", "wrangler-d1", "--base", "HEAD"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("in 1 migration(s)"),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_language_managers_variables_reach_the_sandbox_and_others_do_not() {
    let seen = std::env::temp_dir().join(format!("migate-pass-seen-{}", std::process::id()));
    let _gone = Gone(seen.clone());
    let probe = format!(
        "migrate = 'printf \"%s|%s\" \"$GEM_HOME\" \"$UNLISTED_SETTING\" > {}; python3 apply.py'",
        seen.display()
    );
    let r = sandbox_repo(
        &SANDBOX_TOML.replace("migrate = \"python3 apply.py\"", &probe),
        "SELECT 1;",
    );
    let (code, out, err) = sandbox_check(
        &r,
        &[("GEM_HOME", "/gems/here"), ("UNLISTED_SETTING", "leaked")],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(&seen).unwrap(), "/gems/here|");
}

#[test]
fn runs_live_in_one_shared_folder_the_way_tmp_is_shared() {
    use std::os::unix::fs::PermissionsExt;
    let own_tmp = std::env::temp_dir().join(format!("migate-layout-test-{}", std::process::id()));
    let _gone = Gone(own_tmp.clone());
    fs::create_dir_all(&own_tmp).unwrap();
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 0, "{out}{err}");
    let mode = fs::metadata(own_tmp.join("migate"))
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(
        mode, 0o1777,
        "anyone may add a run, only its owner may remove it"
    );
    assert_eq!(
        fs::read_dir(&own_tmp).unwrap().count(),
        1,
        "one folder in the shared temp folder, nothing else"
    );
}

#[test]
fn a_symbolic_link_in_place_of_the_runs_folder_is_refused() {
    let own_tmp = std::env::temp_dir().join(format!("migate-link-test-{}", std::process::id()));
    let _gone = Gone(own_tmp.clone());
    let elsewhere = own_tmp.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, own_tmp.join("migate")).unwrap();
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("is a symbolic link"), "{err}");
    assert_eq!(
        fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing was written through the link"
    );
}

/// "Production" for a rehearsal: a PostgreSQL server of its own, with the first migration applied by the project's
/// own command, three users (two sharing an email) and a ledger recording what it ran. The repository's `pr` branch
/// adds `second`. `rehearsal` is the [rehearsal] section, where `{admin}` is a superuser URL to `template1` and `{base}`
/// the server's URL without a database.
fn rehearsal_repo(second: &str, rehearsal: &str) -> (Repo, migate_engine_postgres::Server, String) {
    let r = Repo::new();
    fs::create_dir_all(r.dir.join("production")).unwrap();
    let server = migate_engine_postgres::Server::start(
        &r.dir.join("production"),
        None,
        &migate_migrators::tools().postgres_bin_dirs,
        &std::collections::BTreeMap::new(),
        &mut |c| c.spawn(),
    )
    .unwrap();
    let url = server.url().to_string();
    let base = url.rsplit_once('/').unwrap().0.to_string();
    let admin = format!("{base}/template1");
    r.write(".gitignore", "production/\n");
    r.write("apply.sh", PG_APPLY);
    r.write(
        "migrations/0001_init.sql",
        "create table users (id serial primary key, email text not null, legacy text);",
    );
    let apply = Command::new("sh")
        .arg("apply.sh")
        .current_dir(&r.dir)
        .env("DATABASE_URL", &url)
        .env("PATH", pg_path())
        .output()
        .unwrap();
    assert!(apply.status.success(), "{apply:?}");
    psql_at(
        &url,
        "insert into users (email) values ('a@x'), ('a@x'), ('b@x')",
    );
    let config = format!(
        "migrator = \"wrangler-d1\"\nbase = \"main\"\n[sandbox]\nengine = \"postgres\"\nmigrate = \"sh apply.sh\"\n\
         env = {{ DATABASE_URL = \"{{url}}\" }}\n[rehearsal]\n{}",
        rehearsal
            .replace("{admin}", &admin)
            .replace("{base}", &base)
    );
    r.write("migate.toml", &config);
    r.commit("init");
    let rec = r.migate(&["ledger", "record", "--all"]);
    assert!(rec.status.success(), "{rec:?}");
    r.commit("ledger");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    (r, server, url)
}

/// The folder holding the machine's PostgreSQL client programs, first on a `PATH`.
fn pg_path() -> String {
    let bin = std::env::var("MIGATE_PG_BIN").ok().unwrap_or_else(|| {
        migate_migrators::tools()
            .postgres_bin_dirs
            .iter()
            .flat_map(|d| {
                (15..=19)
                    .rev()
                    .map(move |m| d.replace("{major}", &m.to_string()))
            })
            .find(|d| std::path::Path::new(d).join("psql").is_file())
            .unwrap()
    });
    format!("{bin}:{}", std::env::var("PATH").unwrap_or_default())
}

/// One query's output, tuples only.
fn psql_at(url: &str, sql: &str) -> String {
    let out = Command::new("psql")
        .args(["-XAtq", url, "-c", sql])
        .env("PATH", pg_path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{sql}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

const COPY: &str = r#"copy = "psql -XAtq '{admin}' -c 'create database rehearsal_copy template migate' && echo '{base}/rehearsal_copy'"
destroy = "psql -XAtq '{admin}' -c 'drop database rehearsal_copy with (force)'"
data = "masked"
"#;

fn copies(url: &str) -> String {
    psql_at(
        url,
        "select count(*) from pg_database where datname like 'rehearsal_%'",
    )
}

#[test]
fn rehearse_counts_production_rows_a_migration_deletes() {
    let (r, _prod, url) = rehearsal_repo("delete from users where email = 'a@x';", COPY);
    let out = r.migate(&["rehearse"]);
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{text}{err}");
    assert!(
        text.contains("MG105") && text.contains("3 rows before the migrations, 1 after"),
        "{text}"
    );
    assert!(err.contains("the migrations took"), "{err}");
    assert!(text.contains("a copy of production"), "{text}");
    // Production is untouched, and the copy is gone.
    assert_eq!(psql_at(&url, "select count(*) from users"), "3");
    assert_eq!(copies(&url), "0");
}

#[test]
fn rehearse_reads_the_text_rules_on_what_production_has_not_run() {
    // Every email set to one literal: the counts do not move, and production loses each address. A DELETE without
    // WHERE is MG107 too, whatever the copy's table holds.
    for (sql, object) in [
        ("update users set email = 'x';", "users.email"),
        ("delete from users;", "every row deleted"),
    ] {
        let (r, _prod, url) = rehearsal_repo(sql, COPY);
        let out = r.migate(&["rehearse"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(2), "{sql}: {text}");
        assert!(
            text.contains("MG107") && text.contains(object) && text.contains("0002_change.sql"),
            "{sql}: {text}"
        );
        assert_eq!(copies(&url), "0");
    }
}

#[test]
fn rehearse_fails_a_migration_production_rows_break_and_still_removes_the_copy() {
    let (r, _prod, url) = rehearsal_repo(
        "alter table users add constraint one_email unique (email);",
        COPY,
    );
    let out = r.migate(&["rehearse"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("MG803") && text.contains("copy of production"),
        "{text}"
    );
    assert_eq!(copies(&url), "0");
    // The same migration on the copy's empty twin would pass: only production's rows break it.
}

#[test]
fn a_rehearsal_whose_command_left_a_migration_out_is_not_a_pass() {
    let (r, _prod, url) = rehearsal_repo("delete from users where email = 'a@x';", COPY);
    r.write(
        "apply.sh",
        &PG_APPLY.replace("migrations/*.sql", "migrations/0001*.sql"),
    );
    r.commit("a migrate command that skips");
    let out = r.migate(&["rehearse"]);
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{text}{err}");
    assert!(
        err.contains("MG804") && err.contains("0002_change.sql"),
        "{err}"
    );
    assert_eq!(copies(&url), "0");
}

#[test]
fn rehearse_refuses_unmasked_rows_without_a_recorded_reason() {
    let unmasked = COPY.replace("data = \"masked\"", "data = \"unmasked\"");
    let (r, _prod, url) = rehearsal_repo("alter table users add column nickname text;", &unmasked);
    let out = r.migate(&["rehearse"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(err.contains("unmasked_reason"), "{err}");
    assert_eq!(copies(&url), "0", "refused before any copy was made");
    // With a reason it runs, and says so.
    r.write(
        "migate.toml",
        &r.read("migate.toml").replace(
            "data = \"unmasked\"",
            "data = \"unmasked\"\nunmasked_reason = \"no personal data in this test\"",
        ),
    );
    let out = r.migate(&["rehearse"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(
        err.contains("unmasked rows (no personal data in this test)"),
        "{err}"
    );
}

#[test]
fn rehearse_puts_the_copy_back_through_its_own_commands() {
    // No destroy: the copy stays, put back to production's state by the provider's own commands.
    let hooks = r#"copy = "psql -XAtq '{admin}' -c 'create database rehearsal_copy template migate' && echo '{base}/rehearsal_copy'"
set_aside = "psql -XAtq '{admin}' -c 'create database rehearsal_saved template rehearsal_copy'"
put_back = "psql -XAtq '{admin}' -c 'drop database rehearsal_copy with (force)' -c 'alter database rehearsal_saved rename to rehearsal_copy'"
data = "masked"
"#;
    let (r, _prod, url) = rehearsal_repo("delete from users where email = 'b@x';", hooks);
    let out = r.migate(&["rehearse"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("MG105"), "{text}");
    let copy = format!("{}/rehearsal_copy", url.rsplit_once('/').unwrap().0);
    assert_eq!(psql_at(&copy, "select count(*) from users"), "3");
    assert_eq!(psql_at(&copy, "select count(*) from d1_migrations"), "1");
}

#[test]
fn rehearse_removes_the_copy_when_interrupted_or_after_a_kill() {
    let (r, _prod, url) = rehearsal_repo("alter table users add column nickname text;", COPY);
    // A migrate command slow enough to stop in the middle of.
    r.write(
        "migate.toml",
        &r.read("migate.toml").replace(
            "migrate = \"sh apply.sh\"",
            "migrate = \"sleep 30; sh apply.sh\"",
        ),
    );
    let stop_midway = |signal: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
            .current_dir(&r.dir)
            .arg("rehearse")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while copies(&url) != "1" {
            assert!(std::time::Instant::now() < deadline, "no copy was made");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        Command::new("kill")
            .args([signal, &child.id().to_string()])
            .status()
            .unwrap();
        child.wait().unwrap()
    };
    // Ctrl-C: the rehearsal removes its own copy before it exits.
    let status = stop_midway("-INT");
    assert_eq!(status.code(), Some(3));
    assert_eq!(copies(&url), "0", "an interrupted rehearsal left its copy");
    // SIGKILL leaves the copy; the next rehearsal removes it first, or its own copy could not be made.
    stop_midway("-KILL");
    assert_eq!(copies(&url), "1");
    r.write(
        "migate.toml",
        &r.read("migate.toml").replace(
            "migrate = \"sleep 30; sh apply.sh\"",
            "migrate = \"sh apply.sh\"",
        ),
    );
    let out = r.migate(&["rehearse"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(copies(&url), "0");
}

#[test]
fn check_tests_the_deployed_version_not_the_base_tip() {
    // Production runs A, whose code reads `legacy`. main has since stopped reading it (B, not deployed yet), and the
    // pull request drops it: B's tests pass, A's fail, and A is what serves traffic while the change deploys.
    let r = Repo::new();
    r.write("migate.toml", SANDBOX_TOML);
    r.write("apply.py", APPLY);
    r.write("old_app.py", OLD_APP);
    r.write("seed.py", SEED);
    r.write("migrations/0001_init.sql", INIT);
    r.commit("A");
    let rec = r.migate(&["ledger", "record", "--all"]);
    assert!(rec.status.success(), "{rec:?}");
    assert!(String::from_utf8_lossy(&rec.stdout).contains("deployed: "));
    r.commit("record the deploy of A");
    r.write("old_app.py", OLD_APP_WITHOUT_LEGACY);
    r.commit("B: stop reading legacy");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0002_change.sql",
        "ALTER TABLE users DROP COLUMN legacy;",
    );
    r.commit("drop legacy");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG810"),
        "the deployed version's tests must run: {out}"
    );
    assert!(err.contains("the live version is"), "{err}");
}

#[test]
fn check_warns_when_the_base_holds_migrations_production_has_not_run() {
    // No deployed commit recorded, and main holds a migration its ledger does not: production runs older code than
    // main's tip, so the sandbox's verdict is about the wrong version.
    let r = Repo::new();
    r.write("migate.toml", SANDBOX_TOML);
    r.write("apply.py", APPLY);
    r.write("old_app.py", OLD_APP);
    r.write("migrations/0001_init.sql", INIT);
    r.commit("A");
    assert!(r.migate(&["ledger", "record", "--all"]).status.success());
    fs::remove_file(r.dir.join("migate-ledger.json.deployed")).unwrap();
    r.write(
        "migrations/0002_nickname.sql",
        "ALTER TABLE users ADD COLUMN nickname TEXT;",
    );
    r.commit("record, and a migration not deployed yet");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(
        "migrations/0003_bio.sql",
        "ALTER TABLE users ADD COLUMN bio TEXT;",
    );
    r.commit("bio");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG801")
            && out.contains("1 migration(s) on main are not in its ledger"),
        "{out}"
    );
}

/// A PostgreSQL project whose base version's tests are `app`, and whose `pr` branch adds `second`.
fn pg_repo_app(app: &str, second: &str) -> Repo {
    let r = Repo::new();
    r.write("migate.toml", PG_TOML);
    r.write("apply.sh", PG_APPLY);
    r.write("old_app.sh", app);
    r.write(
        "migrations/0001_init.sql",
        "create table users (id serial primary key, email text not null, legacy text);",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    r
}

const PG_STAR_APP: &str = r#"psql -X -q -v ON_ERROR_STOP=1 -d "$DATABASE_URL" -c "insert into users (email) values ('a@b.c')" -c "select * from users where id = 1"
"#;

#[test]
fn postgres_a_prepared_select_star_meets_a_new_column_as_mg814_warning() {
    // GitLab #5171: a running app's prepared SELECT * fails once the table gains a column; a fresh process does not.
    let r = pg_repo_app(PG_STAR_APP, "alter table users add column nick text;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("warning MG814") && out.contains("cached plan must not change result type"),
        "{out}"
    );
    assert!(!out.contains("MG810"), "the fresh tests pass: {out}");
}

#[test]
fn postgres_a_prepared_statement_naming_a_dropped_column_is_mg814_error() {
    let r = pg_repo_app(PG_OLD_APP, "alter table users drop column legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG814") && out.contains("column \"legacy\""),
        "{out}"
    );
    // A change the old statements do not touch leaves them all planning.
    let r = pg_repo_app(PG_STAR_APP, "create table audit (id serial primary key);");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG814"), "{out}");
}

#[test]
fn postgres_a_bulk_insert_of_over_100_values_is_planned_again() {
    let rows = vec!["('a@b.c', 'x')"; 120].join(", ");
    let app = format!(
        "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email, legacy) values {rows}\"\n"
    );
    let r = pg_repo_app(&app, "create table audit (id serial primary key);");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG814"), "{out}");
    // Still planned, not skipped: the same insert fails once its column is gone.
    let r = pg_repo_app(&app, "alter table users drop column legacy;");
    let (_, out, err) = sandbox_check(&r, &[]);
    assert!(
        out.contains("error   MG814") && out.contains("column \"legacy\""),
        "{out}{err}"
    );
}

#[test]
fn a_run_past_its_time_limit_still_prints_its_json_and_sarif() {
    // A CI step that reads the machine output must not get an empty file when the run is stopped.
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace("test = ", "timeout = \"2s\"\nsetup = \"sleep 6\"\ntest = "),
    );
    r.commit("slow setup");
    for format in ["json", "sarif"] {
        let out = r.migate(&["check", "--format", format]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(3), "{text}");
        let doc: serde_json::Value = serde_json::from_str(&text).expect(&text);
        assert!(text.contains("passed its time limit"), "{format}: {doc}");
    }
}

#[test]
fn moving_the_ledger_in_the_same_change_does_not_unfreeze_migrations() {
    // The bypass: edit an applied migration, and point migate.toml at a new, empty ledger in the same change.
    let r = rails();
    r.write("migate.toml", "migrator = \"rails\"\nbase = \"main\"\n");
    r.commit("settings");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write(TOTAL, &r.read(TOTAL).replace(":integer", ":bigint"));
    r.write(
        "migate.toml",
        "migrator = \"rails\"\nbase = \"main\"\nledger = \"db/ledger.json\"\n",
    );
    r.commit("edit, and a fresh ledger");
    let out = r.migate(&["check"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("MG001") && text.contains("add_total"),
        "{text}"
    );
    assert!(
        text.contains("the ledger moved from migate-ledger.json"),
        "{text}"
    );
}

#[test]
fn a_column_named_far_from_its_table_is_a_possible_use() {
    // The column is named six lines from the table, beyond the migrator's three-line window: no longer silent.
    let far = r#"import os, sqlite3
con = sqlite3.connect(os.environ["D1_PATH"])
print(con.execute("SELECT id FROM users").fetchall())
#
#
#
#
FIELDS = ("legacy",)
"#;
    let drop = "-- migate: contract drop-column users.legacy -- the app stopped writing it\nALTER TABLE users DROP COLUMN legacy;";
    let r = sandbox_repo_with(SANDBOX_TOML, far, drop);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "a warning: {out}{err}");
    assert!(
        out.contains("warning MG212")
            && out.contains("cannot be ruled out")
            && out.contains("old_app.py:8"),
        "{out}"
    );
}

#[test]
fn sandbox_catches_values_overwritten_in_place() {
    // Rows and non-NULL counts stay the same; the values do not.
    let seeded = SANDBOX_TOML.replace("test = ", "seed = \"python3 seed.py\"\ntest = ");
    let r = sandbox_repo(&seeded, "UPDATE users SET email = 'x';");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG106")
            && out.contains("main.users.email")
            && out.contains("values overwritten"),
        "{out}"
    );
    // A migration that leaves the values alone.
    let r = sandbox_repo(&seeded, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG106"), "{out}");
}

#[test]
fn postgres_values_overwritten_in_place_are_mg106() {
    // The base tests' own rows hold the values; the migration rewrites them.
    let r = pg_repo("update users set legacy = 'y';");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("MG106") && out.contains("public.users.legacy"),
        "{out}"
    );
}

/// Applies a Rails project's migrations without Rails: each `execute "..."` line of `db/migrate/*.rb`, recorded in
/// schema_migrations by version, as Rails records it.
const RAILS_APPLY: &str = r#"import glob, os, re, sqlite3
c = sqlite3.connect(os.environ["D1_PATH"])
c.execute("CREATE TABLE IF NOT EXISTS schema_migrations (version TEXT PRIMARY KEY)")
for f in sorted(glob.glob("db/migrate/*.rb")):
    v = os.path.basename(f)[:14]
    if c.execute("SELECT 1 FROM schema_migrations WHERE version = ?", (v,)).fetchone():
        continue
    for sql in re.findall(r'execute "([^"]+)"', open(f).read()):
        c.execute(sql)
    c.execute("INSERT INTO schema_migrations VALUES (?)", (v,))
c.commit()
"#;

#[test]
fn rails_a_dropped_column_the_old_models_load_is_mg212_unless_ignored() {
    // Rails loads every column a model's table has, unless the model lists it in ignored_columns.
    let run = |model: &str| {
        let r = Repo::new();
        r.write(
            "migate.toml",
            "migrator = \"rails\"\nbase = \"main\"\n[sandbox]\nmigrate = \"python3 apply.py\"\nenv = { D1_PATH = \"{db}\" }\n",
        );
        r.write("apply.py", RAILS_APPLY);
        r.write(
            "db/migrate/20260101000000_create_users.rb",
            "class CreateUsers < ActiveRecord::Migration[8.1]\n  def up\n    execute \"CREATE TABLE users (id INTEGER PRIMARY KEY, legacy TEXT)\"\n  end\nend\n",
        );
        r.write("app/models/user.rb", model);
        r.commit("init");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write(
            "db/migrate/20260102000000_drop_legacy.rb",
            "class DropLegacy < ActiveRecord::Migration[8.1]\n  # migate: contract drop-column users.legacy -- the app stopped writing it\n  def up\n    execute \"ALTER TABLE users DROP COLUMN legacy\"\n  end\nend\n",
        );
        r.commit("drop");
        sandbox_check(&r, &[])
    };
    let (code, out, err) = run("class User < ApplicationRecord\nend\n");
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("error   MG212") && out.contains("loads every column of users"),
        "{out}"
    );
    let (code, out, err) =
        run("class User < ApplicationRecord\n  self.ignored_columns = [\"legacy\"]\nend\n");
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG212"), "{out}");
}

#[test]
fn a_command_whose_child_keeps_its_output_open_does_not_hang_the_run() {
    // The setup exits at once, but a process it started keeps the output pipe: the run used to wait for the time
    // limit (an hour by default).
    let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
    r.write(
        "migate.toml",
        &SANDBOX_TOML.replace("test = ", "setup = \"sleep 120 & echo started\"\ntest = "),
    );
    r.commit("setup with a lingering child");
    let started = std::time::Instant::now();
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "{err}"
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.contains("kept its output open"), "{err}");
}

#[test]
fn postgres_a_container_a_dead_run_left_is_removed_by_the_next() {
    // A cancel while `docker run` created the container left it: the next container run removes what dead runs left.
    // A pid no live process has, and a name of its own, so an earlier run's leftover cannot clash with it.
    let orphan = format!("migate-999999-orphan{}", std::process::id());
    let made = Command::new("docker")
        .args([
            "create",
            "--name",
            &orphan,
            "--label",
            "migate=sandbox",
            PG_IMAGE,
        ])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let r = pg_repo("alter table users add column nickname text;");
    let named = r.dir.join("container-name");
    r.write("migate.toml", &image_toml(&named, ""));
    r.commit("image");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    let left = Command::new("docker")
        .args([
            "ps",
            "--all",
            "--filter",
            &format!("name={orphan}"),
            "--format",
            "{{.Names}}",
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&left.stdout).trim(),
        "",
        "the dead run's container is still there"
    );
}

#[test]
fn postgres_a_generated_columns_new_values_are_not_overwritten_data() {
    // A generated column's values follow its expression: a new expression changes them by design, and its source
    // data stays (MG208 says the expression changed).
    let first = "create table users (id serial primary key, email text not null, legacy text, name text, \
                 lname text generated always as (lower(name)) stored);";
    let r = pg_repo_from(
        first,
        // SET EXPRESSION is PostgreSQL 17 and later; dropping and adding the column again runs on every version CI tests.
        "alter table users drop column lname, add column lname text generated always as (upper(name)) stored;",
    );
    r.write(
        "old_app.sh",
        "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email, name) values ('a@b.c', 'Ann')\" -c \"select id, email from users\"\n",
    );
    r.git(&["checkout", "-q", "main"]);
    r.write(
        "old_app.sh",
        "psql -X -q -v ON_ERROR_STOP=1 -d \"$DATABASE_URL\" -c \"insert into users (email, name) values ('a@b.c', 'Ann')\" -c \"select id, email from users\"\n",
    );
    r.commit("old app writes a name");
    r.git(&["checkout", "-q", "pr"]);
    r.git(&["merge", "-q", "--no-edit", "main"]);
    let (code, out, err) = sandbox_check(&r, &[]);
    assert!(!out.contains("MG106"), "{out}{err}");
    assert!(out.contains("MG208"), "{out}{err}");
    assert_ne!(code, 3, "{out}{err}");
}

#[test]
fn a_sandbox_database_outside_the_run_folder_is_refused_and_left_alone() {
    // A developer's own database, named as the sandbox's: migate empties the database it checks, so it must refuse.
    for named in ["local-dev.db", "{dir}/../../local-dev.db"] {
        let r = sandbox_repo(SANDBOX_TOML, "ALTER TABLE users ADD COLUMN nickname TEXT;");
        let canary = r.dir.join("local-dev.db");
        let c = Command::new("sqlite3")
            .arg(&canary)
            .arg("CREATE TABLE precious (id INTEGER); INSERT INTO precious VALUES (1);")
            .status()
            .unwrap();
        assert!(c.success());
        r.write(".gitignore", "local-dev.db\n");
        r.write(
            "migate.toml",
            &SANDBOX_TOML.replace("test = ", &format!("database = \"{named}\"\ntest = ")),
        );
        r.commit("a database setting");
        let (code, out, err) = sandbox_check(&r, &[]);
        assert_eq!(code, 3, "{named}: {out}{err}");
        assert!(err.contains("inside the run's folder"), "{named}: {err}");
        let left = Command::new("sqlite3")
            .arg(&canary)
            .arg("SELECT count(*) FROM precious;")
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&left.stdout).trim(),
            "1",
            "{named}: the canary was touched"
        );
    }
}

#[test]
fn rehearse_says_when_the_copy_could_not_be_destroyed() {
    // A destroy that fails leaves a copy of production behind: that is exit 3 and a message, never a silent 0.
    let failing = COPY.replace(
        "destroy = \"psql -XAtq '{admin}' -c 'drop database rehearsal_copy with (force)'\"",
        "destroy = \"exit 1\"",
    );
    let (r, _prod, url) = rehearsal_repo("alter table users add column nickname text;", &failing);
    let out = r.migate(&["rehearse"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(err.contains("was not destroyed"), "{err}");
    assert_eq!(copies(&url), "1");
}

#[test]
fn rehearse_runs_its_hooks_in_the_project_root() {
    // The guide's relative commands, with migate started from another folder.
    let (r, _prod, url) = rehearsal_repo("alter table users add column nickname text;", COPY);
    let drop_copy = r
        .read("migate.toml")
        .lines()
        .find(|l| l.starts_with("destroy = "))
        .unwrap()
        .to_string();
    let command = drop_copy
        .trim_start_matches("destroy = \"")
        .trim_end_matches('"')
        .to_string();
    r.write("drop-copy.sh", &format!("{command}\n"));
    r.write(
        "migate.toml",
        &r.read("migate.toml")
            .replace(&drop_copy, "destroy = \"sh ./drop-copy.sh\""),
    );
    r.commit("a relative destroy");
    let elsewhere = r.dir.parent().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(elsewhere)
        .args(["rehearse", "--root", &r.dir.to_string_lossy()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(copies(&url), "0", "the relative destroy did not run");
}

#[test]
fn a_killed_rehearsals_copy_is_kept_on_record_until_destroy_works() {
    let (r, _prod, url) = rehearsal_repo("alter table users add column nickname text;", COPY);
    // The destroy fails for every run until `allow-destroy` exists in the project root.
    let toml = r.read("migate.toml");
    let destroy = toml
        .lines()
        .find(|l| l.starts_with("destroy = "))
        .unwrap()
        .to_string();
    let gated = destroy.replacen("destroy = \"", "destroy = \"test -f allow-destroy && ", 1);
    let good = toml.replace(&destroy, &gated);
    r.write(
        "migate.toml",
        &good.replace(
            "migrate = \"sh apply.sh\"",
            "migrate = \"sleep 30; sh apply.sh\"",
        ),
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
        .current_dir(&r.dir)
        .arg("rehearse")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Killed once the run has recorded its copy (a kill before that is a known gap: the copy has no record yet).
    let runs = std::env::temp_dir().join("migate");
    let prefix = format!("run-{}-", child.id());
    let recorded = || {
        std::fs::read_dir(&runs)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                e.file_name().to_string_lossy().starts_with(&prefix)
                    && e.path().join("db/external").exists()
            })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !recorded() {
        assert!(
            std::time::Instant::now() < deadline,
            "the copy was never recorded"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Command::new("kill")
        .args(["-KILL", &child.id().to_string()])
        .status()
        .unwrap();
    child.wait().unwrap();
    // The next run's sweep cannot destroy the copy: it says so and keeps the record (its own copy then collides).
    r.write("migate.toml", &good);
    let out = r.migate(&["rehearse"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(err.contains("its record is kept"), "{err}");
    assert_eq!(copies(&url), "1");
    // Once destroy works, a later run finds the record and removes the copy.
    r.write("allow-destroy", "");
    let out = r.migate(&["rehearse"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(copies(&url), "0", "the killed run's copy was forgotten");
}

// The sandbox run on the MySQL engine: a container per run, migrated by a small script through the container's own
// client (`{mysql}`), so the machine needs no MySQL install.
const MY_APPLY: &str = r#"set -e
$MYSQL --execute="create table if not exists d1_migrations (id int auto_increment primary key, name varchar(255) unique)"
for f in migrations/*.sql; do
  n=$(basename "$f")
  [ -n "$($MYSQL --skip-column-names --execute="select 1 from d1_migrations where name = '$n'")" ] && continue
  $MYSQL < "$f"
  $MYSQL --execute="insert into d1_migrations (name) values ('$n')"
done
"#;

const MY_OLD_APP: &str = r#"$MYSQL --execute="insert into users (email, legacy) values ('a@b.c', 'x'); select id, email, legacy from users"
"#;

/// The image the MySQL tests run: `mysql:8.4`, on the machine they were written on already; another one pulls it.
/// `MIGATE_TEST_MYSQL_IMAGE` runs them on another release (`mysql:latest`).
fn my_image() -> String {
    std::env::var("MIGATE_TEST_MYSQL_IMAGE").unwrap_or_else(|_| "mysql:8.4".into())
}

/// The MySQL sandbox, its migrate command first copying the run's container name to `named`.
fn my_toml(named: &std::path::Path, extra: &str) -> String {
    format!(
        "migrator = \"wrangler-d1\"\nbase = \"main\"\n[sandbox]\nengine = \"mysql\"\n\
         migrate = \"cat {{dir}}/mysql-container > {} && sh apply.sh\"\n\
         env = {{ MYSQL = \"{{mysql}}\" }}\ntest = \"sh old_app.sh\"\nimage = \"{}\"\n{extra}",
        named.display(),
        my_image()
    )
}

/// A repository whose first migration creates `users` and whose pull request adds `second`; the run's container name
/// lands in the returned file.
fn my_repo(second: &str) -> (Repo, PathBuf) {
    my_repo_from(
        "create table users (id int auto_increment primary key, email varchar(200) not null, legacy text);",
        second,
    )
}

fn my_repo_from(first: &str, second: &str) -> (Repo, PathBuf) {
    let r = Repo::new();
    let named = r.dir.join("container-name");
    r.write("migate.toml", &my_toml(&named, ""));
    r.write("apply.sh", MY_APPLY);
    r.write("old_app.sh", MY_OLD_APP);
    r.write("migrations/0001_init.sql", first);
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    r.write("migrations/0002_change.sql", second);
    r.commit("change");
    (r, named)
}

#[test]
fn mysql_catches_a_dropped_column_the_old_version_reads() {
    let (r, named) = my_repo("alter table users drop column legacy;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG201")
            && l.contains("migate.users.legacy")),
        "{out}"
    );
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG810")
            && out.contains("Unknown column 'legacy'")),
        "{out}"
    );
    // The image's release, as the server reports it: `mysql:8.4` gives 8.4.x; a tag such as `latest` names none.
    let tag = my_image()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_string();
    let release = if tag.starts_with(|c: char| c.is_ascii_digit()) {
        tag
    } else {
        String::new()
    };
    assert!(
        format!("{out}{err}").contains(&format!("sandbox: mysql {release}")),
        "{out}{err}"
    );
    let name = fs::read_to_string(&named).unwrap();
    assert!(!container_exists(name.trim()), "{name} outlived the run");
}

#[test]
fn mysql_passes_a_safe_added_column_and_says_what_it_did_not_check() {
    let (r, named) = my_repo("alter table users add column nickname text;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("MG210") && out.contains("migate.users.nickname"),
        "{out}"
    );
    assert!(
        out.lines().any(|l| l.starts_with("note")
            && l.contains("MG801")
            && l.contains("not checked on MySQL")
            && l.contains("MG411")),
        "{out}"
    );
    assert!(!out.contains("MG810"), "{out}");
    let name = fs::read_to_string(&named).unwrap();
    assert!(!container_exists(name.trim()), "{name} outlived the run");
    // Settings are PostgreSQL's: refused before any container starts.
    r.write(
        "migate.toml",
        &my_toml(&named, "settings = { lock_timeout = \"5s\" }\n"),
    );
    r.commit("settings");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("`settings`"), "{err}");
}

#[test]
fn mysql_a_migration_that_deletes_the_rows_the_old_tests_wrote_is_mg105() {
    let (r, _) = my_repo("delete from users where email = 'a@b.c';");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG105") && l.contains("migate.users")),
        "{out}"
    );
    assert!(!out.contains("MG810"), "{out}");
}

#[test]
fn mysql_a_revoked_grant_is_judged_and_the_tests_still_run() {
    // Grants belong to the server, not the database: the seeded copy put back must get them back too, or the REVOKE
    // replayed on it fails ("there is no such grant") and the run says it could not check.
    let (r, _) = my_repo_from(
        "create table users (id int auto_increment primary key, email varchar(200) not null, legacy text);\n\
         create user 'app'@'%' identified by 'app-not-secret';\n\
         grant select, insert on migate.users to 'app'@'%';",
        "revoke insert on migate.users from 'app'@'%';",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG211") && l.contains("INSERT")),
        "{out}"
    );
    assert!(
        !format!("{out}{err}").contains("could not check"),
        "{out}{err}"
    );
}

#[test]
fn mysql_a_check_not_enforced_constrains_nothing_until_it_is_enforced() {
    // NOT ENFORCED: MySQL checks no write against it, so adding one cannot break the running version.
    let (r, _) =
        my_repo("alter table users add constraint no_x check (legacy <> 'x') not enforced;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("MG301"), "{out}");
    // Enforcing it later is when writes start to be refused: that is the check being added.
    let (r, _) = my_repo_from(
        "create table users (id int auto_increment primary key, email varchar(200) not null, legacy text, \
         constraint short check (char_length(email) < 500) not enforced);",
        "alter table users alter check short enforced;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG301") && l.contains("short")),
        "{out}"
    );
}

#[test]
fn mysql_an_image_without_the_mysql_client_is_refused_at_once() {
    // MariaDB 11's image names its client `mariadb`: the readiness probe can never succeed, so do not wait for it.
    let (r, _) = my_repo("alter table users add column nickname text;");
    r.write(
        "migate.toml",
        &fs::read_to_string(r.dir.join("migate.toml"))
            .unwrap()
            .replace(
                &format!("image = \"{}\"", my_image()),
                "image = \"mariadb:11.4\"",
            ),
    );
    r.commit("mariadb");
    let started = std::time::Instant::now();
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("no `mysql` client"), "{err}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(120),
        "waited {:?}",
        started.elapsed()
    );
}

#[test]
fn mysql_a_migration_whose_result_depends_on_the_time_zone_is_mg108() {
    // DATETIME to TIMESTAMP reads each value in the session's zone and stores it as UTC.
    let (r, _) = my_repo_from(
        "create table users (id int auto_increment primary key, email varchar(200) not null, legacy text, \
         at datetime default '2026-03-29 01:30:00');",
        "alter table users modify at timestamp null;",
    );
    r.write(
        "seed.sh",
        "$MYSQL --execute=\"insert into users (email) values ('s@x'), ('t@x')\"\n",
    );
    r.write(
        "migate.toml",
        &fs::read_to_string(r.dir.join("migate.toml"))
            .unwrap()
            .replace("test = ", "seed = \"sh seed.sh\"\ntest = "),
    );
    on_main(&r, "seed");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG108")
            && l.contains("migate.users.at")),
        "{out}"
    );
}

#[test]
fn mysql_values_a_migration_overwrites_are_mg106() {
    // No row lost, every value replaced: only the server's digest of each column's values sees it.
    let (r, _) = my_repo("update users set legacy = 'y';");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("error") && l.contains("MG106") && l.contains("legacy")),
        "{out}"
    );
}

#[test]
fn mysql_rows_a_view_now_stands_in_for_are_counted_through_it() {
    // Dropped, and a view under its name over a new, empty table: the rows are gone, read through the view.
    let first = "create table users (id int auto_increment primary key, email varchar(200) not null, legacy text);\n\
        create table notes (id int primary key, body text);\n\
        insert into notes values (1, 'a'), (2, 'b');";
    let (r, _) = my_repo_from(
        first,
        "drop table notes;\ncreate table pages (id int primary key, body text);\n\
         create view notes as select * from pages;",
    );
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.lines().any(|l| l.starts_with("error")
            && l.contains("MG105")
            && l.contains("migate.notes")
            && l.contains("2 rows before the migrations, 0 after")),
        "{out}"
    );
}

#[test]
fn mysql_a_container_goes_on_an_interrupt_the_time_limit_or_a_kill() {
    for how in ["interrupt", "time limit", "kill"] {
        let (r, named) = my_repo("alter table users add column nickname text;");
        let own_tmp = std::env::temp_dir().join(format!(
            "migate-mysql-{}-{}",
            std::process::id(),
            how.replace(' ', "-")
        ));
        let _gone = Gone(own_tmp.clone());
        fs::create_dir_all(&own_tmp).unwrap();
        let started = r.dir.join("started");
        let limit = if how == "time limit" {
            // Past the server start (35 s alone on a Linux laptop, more with other tests running), within the sleep.
            "timeout = \"120s\"\n"
        } else {
            ""
        };
        r.write(
            "slow.toml",
            &my_toml(&named, limit).replace(
                "test = \"sh old_app.sh\"",
                &format!("test = \"touch {} && sleep 600\"", started.display()),
            ),
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_migate"))
            .current_dir(&r.dir)
            .args(["check", "--config", "slow.toml"])
            .env("TMPDIR", &own_tmp)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // MySQL starts slower than PostgreSQL, a busy daemon has held a container in Created for a minute, and eleven
        // MySQL tests at once on a Linux laptop took over two minutes to start one.
        for _ in 0..4800 {
            if started.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(started.exists(), "{how}: the tests never started");
        let name = fs::read_to_string(&named).unwrap();
        let name = name.trim();
        assert!(
            container_exists(name),
            "{how}: the container runs before (the precondition)"
        );
        if how == "kill" {
            child.kill().unwrap(); // SIGKILL: no handler runs
            child.wait().unwrap();
            assert!(
                container_exists(name),
                "a killed run's container keeps running (the precondition)"
            );
            let (code, out, err) = sandbox_check(&r, &[("TMPDIR", &*own_tmp.to_string_lossy())]);
            assert_eq!(code, 0, "{out}{err}");
        } else {
            if how == "interrupt" {
                assert!(
                    Command::new("kill")
                        .args(["-TERM", &child.id().to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
            }
            let out = child.wait_with_output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(3), "{how}: {err}");
            if how == "time limit" {
                assert!(err.contains("time limit"), "{err}");
            }
        }
        assert!(!container_exists(name), "{how}: {name} outlived the run");
    }
}

#[test]
fn mysql_a_container_a_dead_run_left_is_removed_by_the_next() {
    // A cancel while `docker run` created the container left it: the next MySQL run removes what dead runs left.
    let orphan = format!("migate-999999-myorphan{}", std::process::id());
    let made = Command::new("docker")
        .args([
            "create",
            "--name",
            &orphan,
            "--label",
            "migate=sandbox",
            &my_image(),
        ])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(container_exists(&orphan), "the precondition");
    let (r, _) = my_repo("alter table users add column nickname text;");
    let (code, out, err) = sandbox_check(&r, &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        !container_exists(&orphan),
        "the dead run's container is still there"
    );
}

#[test]
fn mysql_dbmate_gets_a_url_its_driver_reads_and_no_transaction_rule() {
    // A stand-in for dbmate that refuses PostgreSQL's `sslmode`, as its MySQL driver does (it sends the URL's options
    // to the server as variables), and records versions as dbmate does.
    let r = Repo::new();
    let args = r.dir.join("dbmate-args");
    r.write(
        "migate.toml",
        &format!(
            "migrator = \"dbmate\"\nbase = \"main\"\n[sandbox]\nengine = \"mysql\"\nimage = \"{}\"\n\
             env = {{ MYSQL = \"{{mysql}}\", DBMATE_ARGS = \"{}\" }}\ntest = \"sh old_app.sh\"\n",
            my_image(),
            args.display()
        ),
    );
    r.write(
        "bin/dbmate",
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$DBMATE_ARGS"
case "$*" in *sslmode*) echo "Error 1193 (HY000): Unknown system variable 'sslmode'" >&2; exit 1;; esac
set -e
$MYSQL --execute="create table if not exists schema_migrations (version varchar(128) primary key)"
for f in migrations/*.sql; do
  v=$(basename "$f"); v=${v%%_*}
  [ -n "$($MYSQL --skip-column-names --execute="select 1 from schema_migrations where version = '$v'")" ] && continue
  $MYSQL < "$f"
  $MYSQL --execute="insert into schema_migrations (version) values ('$v')"
done
"#,
    );
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(r.dir.join("bin/dbmate"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    r.write("old_app.sh", MY_OLD_APP);
    r.write(
        "migrations/0001_init.sql",
        "-- migrate:up\ncreate table users (id int auto_increment primary key, email varchar(200) not null, \
         legacy text);\n-- migrate:down\n",
    );
    r.commit("init");
    r.git(&["checkout", "-q", "-b", "pr"]);
    // A COMMIT inside dbmate's transaction: MG807 on PostgreSQL; MySQL commits each DDL statement anyway.
    r.write(
        "migrations/0002_change.sql",
        "-- migrate:up\nbegin;\nalter table users add column note text;\ncommit;\n-- migrate:down\n",
    );
    r.commit("change");
    let path = format!(
        "{}:{}",
        r.dir.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let (code, out, err) = sandbox_check(&r, &[("PATH", &path)]);
    assert_eq!(code, 0, "{out}{err}");
    // The note naming what MySQL does not check mentions MG807; no finding is one.
    assert!(
        !out.lines()
            .any(|l| l.split_whitespace().nth(1) == Some("MG807")),
        "{out}"
    );
    let called = fs::read_to_string(&args).unwrap();
    assert!(
        called
            .lines()
            .all(|l| l.starts_with("--url mysql://root:") && l.ends_with(" up")),
        "{called}"
    );
}

/// `migate init` in `r` with `stdin` as the answers, outside any agent or CI: (exit code, stdout, stderr).
fn init(r: &Repo, args: &[&str], env: &[(&str, &str)], stdin: &str) -> (i32, String, String) {
    use std::io::Write as _;
    let mut c = Command::new(env!("CARGO_BIN_EXE_migate"));
    c.current_dir(&r.dir)
        .arg("init")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for v in [
        "CI",
        "AI_AGENT",
        "CLAUDECODE",
        "CLAUDE_CODE",
        "CURSOR_AGENT",
        "CURSOR_TRACE_ID",
        "GEMINI_CLI",
        "CODEX_SANDBOX",
        "CODEX_CI",
        "CODEX_THREAD_ID",
        "OPENCODE_CLIENT",
        "AUGMENT_AGENT",
        "ANTIGRAVITY_AGENT",
        "REPL_ID",
        "COPILOT_MODEL",
    ] {
        c.env_remove(v);
    }
    c.envs(env.iter().copied());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A Supabase project (its migrations also fit dbmate's pattern) with pnpm and a test script.
fn supabase_project(marked: bool) -> Repo {
    let r = Repo::new();
    r.write(
        "supabase/migrations/20260101000000_init.sql",
        "create table t (id int);\n",
    );
    if marked {
        r.write("supabase/config.toml", "project_id = \"app\"\n");
    }
    r.write(
        "package.json",
        "{\"scripts\": {\"test\": \"vitest run\"}}\n",
    );
    r.write("pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    r.commit("base");
    r
}

#[test]
fn init_writes_what_the_repository_shows_without_asking() {
    let r = supabase_project(true);
    let (code, out, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 0, "{out}{err}");
    // The marker file decides between Supabase and dbmate, whose pattern fits the same files.
    assert_eq!(
        r.read("migate.toml")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n"),
        format!("required_version = \">={}\"\n", env!("CARGO_PKG_VERSION"))
            + "migrator = \"supabase\"\nbase = \"main\"\n\n[sandbox]\nengine = \"postgres\"\n\
         setup = \"pnpm install --frozen-lockfile\"\ntest = \"pnpm test\""
    );
    assert!(
        out.contains("migate ledger record --all") && out.contains("migate check"),
        "{out}"
    );
    assert!(err.is_empty(), "nothing is asked: {err}");
    // What it wrote is what migate reads: the next step it names takes the tool from the file.
    let out = r.migate(&["ledger", "record", "--all"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(r.read("migate-ledger.json").contains("20260101000000_init"));
}

#[test]
fn init_tells_drizzle_1_0_folders_from_the_0_x_journal() {
    let r = Repo::new();
    r.write(
        "drizzle.config.ts",
        "export default { dialect: 'sqlite' };\n",
    );
    r.write(
        "drizzle/20260101000000_init/migration.sql",
        "CREATE TABLE a (id integer);\n",
    );
    r.commit("base");
    let (code, out, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        r.read("migate.toml").contains("migrator = \"drizzle-v1\""),
        "{}",
        r.read("migate.toml")
    );

    let r = Repo::new();
    r.write(
        "drizzle.config.ts",
        "export default { dialect: 'sqlite' };\n",
    );
    r.write("drizzle/0000_init.sql", "CREATE TABLE a (id integer);\n");
    r.write(
        "drizzle/meta/_journal.json",
        r#"{"version":"7","dialect":"sqlite","entries":[{"idx":0,"version":"6","when":1000,"tag":"0000_init","breakpoints":true}]}"#,
    );
    r.commit("base");
    let (code, out, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        r.read("migate.toml").contains("migrator = \"drizzle\""),
        "{}",
        r.read("migate.toml")
    );
}

#[test]
fn init_without_a_way_to_tell_the_tool_asks_for_the_flag() {
    let r = supabase_project(false);
    let (code, out, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("supabase") && err.contains("dbmate") && err.contains("--migrator"),
        "{err}"
    );
    assert!(!r.dir.join("migate.toml").exists());
    let (code, _, err) = init(
        &r,
        &["--yes", "--migrator", "dbmate", "--engine", "none"],
        &[],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        r.read("migate.toml").contains("migrator = \"dbmate\"")
            && !r.read("migate.toml").contains("[sandbox]")
    );
    let empty = Repo::new();
    empty.write("README.md", "x\n");
    empty.commit("base");
    let (code, _, err) = init(&empty, &["--yes"], &[], "");
    assert_eq!(code, 3);
    assert!(
        err.contains("no migrations") && err.contains("--migrator"),
        "{err}"
    );
}

#[test]
fn init_never_replaces_a_config_unless_told() {
    let r = supabase_project(true);
    r.write("migate.toml", "migrator = \"rails\"\n");
    let (code, _, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 3);
    assert!(err.contains("--force"), "{err}");
    assert_eq!(r.read("migate.toml"), "migrator = \"rails\"\n");
    // Asked at the terminal, Enter keeps it.
    let (code, _, _) = init(&r, &["--interactive"], &[], "\n");
    assert_eq!(code, 3);
    assert_eq!(r.read("migate.toml"), "migrator = \"rails\"\n");
    let (code, _, err) = init(&r, &["--yes", "--force"], &[], "");
    assert_eq!(code, 0, "{err}");
    assert!(r.read("migate.toml").contains("migrator = \"supabase\""));
}

#[test]
fn init_asks_each_question_with_what_it_found_as_the_default() {
    let r = rails();
    // Migrator: Enter takes rails; base: Enter takes main; engine, variable, no setup, tests.
    let (code, out, err) = init(
        &r,
        &["--interactive"],
        &[],
        "\n\npostgres\nMY_DB_URL\n-\nbin/rails test\n",
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        err.contains("Migration tool") && err.contains("[rails]") && err.contains("[main]"),
        "{err}"
    );
    let toml = r.read("migate.toml");
    assert!(toml.contains("migrator = \"rails\""), "{toml}");
    assert!(toml.contains("env = { MY_DB_URL = \"{url}\" }"), "{toml}");
    assert!(
        toml.contains("test = \"bin/rails test\"") && !toml.contains("setup"),
        "{toml}"
    );
    // A name that is no variable is refused, and nothing is written.
    let (code, _, err) = init(
        &r,
        &["--interactive", "--force"],
        &[],
        "\n\npostgres\nnot a name\n",
    );
    assert_eq!(code, 3);
    assert!(err.contains("not a variable name"), "{err}");
    assert!(toml == r.read("migate.toml"));
}

#[test]
fn init_for_an_agent_asks_nothing_and_answers_in_json() {
    let r = supabase_project(true);
    let (code, out, err) = init(&r, &[], &[("AI_AGENT", "some-agent")], "rails\n");
    assert_eq!(code, 0, "{out}{err}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["migrator"], "supabase");
    assert_eq!(doc["engine"], "postgres");
    assert_eq!(doc["found"][0]["marker"], "supabase/config.toml");
    assert!(
        doc["next"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "migate check")
    );
    // A failure is JSON too, for the agent to read.
    let (code, out, _) = init(&r, &[], &[("CLAUDECODE", "1")], "");
    assert_eq!(code, 3);
    assert!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["error"]
            .as_str()
            .unwrap()
            .contains("--force")
    );
    // --agent no: a person's text.
    let (code, out, _) = init(&r, &["--agent", "no", "--force"], &[("AI_AGENT", "x")], "");
    assert_eq!(code, 0);
    assert!(out.starts_with("migate: wrote"), "{out}");
}

#[test]
fn init_names_a_tool_it_sees_but_cannot_read_and_never_chooses_it() {
    // A Prisma schema whose migration folder holds no migration.sql (so Prisma has nothing to run), and ClickHouse
    // files that fit other tools' patterns.
    let r = Repo::new();
    r.write(
        "prisma/schema.prisma",
        "datasource db {\n  provider = \"postgresql\"\n}\n",
    );
    r.write("prisma/migrations/01_init/README.md", "notes\n");
    r.write("db/clickhouse/migrations/01_edit_keys.sql", "select 1;\n");
    r.commit("base");
    let (code, _, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 3, "{err}");
    assert!(
        err.contains(
            "prisma (prisma/schema.prisma, but no migration in the file layout migate reads)"
        ),
        "{err}"
    );
    assert!(!r.dir.join("migate.toml").exists());
    // With the migration in place (renamed folders, as in a real Prisma app), Prisma is read, and its marker decides.
    r.write(
        "prisma/migrations/01_init/migration.sql",
        "create table t (id int);\n",
    );
    r.commit("migration");
    let (code, _, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        r.read("migate.toml").contains("migrator = \"prisma\""),
        "{}",
        r.read("migate.toml")
    );
}

#[test]
fn init_takes_rspec_over_rails_own_runner() {
    let r = rails();
    r.write(".rspec", "--require spec_helper\n");
    r.write("bin/rails", "#!/usr/bin/env ruby\n");
    r.commit("rspec");
    let (code, _, err) = init(&r, &["--yes", "--engine", "postgres"], &[], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        r.read("migate.toml")
            .contains("test = \"bundle exec rspec\""),
        "{}",
        r.read("migate.toml")
    );
}

#[test]
fn init_runs_the_package_manager_the_project_pins_or_its_lockfile_needs() {
    // pnpm 9 and later refuse a lockfile 6.0 as broken: the project's own pnpm 8 must install it.
    let r = supabase_project(true);
    r.write("pnpm-lock.yaml", "lockfileVersion: '6.0'\n");
    r.commit("old lockfile");
    let (code, _, err) = init(&r, &["--yes"], &[], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        r.read("migate.toml")
            .contains("setup = \"npx --yes --force pnpm@8 install --frozen-lockfile\""),
        "{}",
        r.read("migate.toml")
    );
    // A pinned packageManager wins, without its hash.
    r.write(
        "package.json",
        "{\"packageManager\": \"pnpm@9.15.4+sha512.abc\", \"scripts\": {\"test\": \"vitest\"}}\n",
    );
    r.commit("pinned");
    let (code, _, err) = init(&r, &["--yes", "--force"], &[], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        r.read("migate.toml")
            .contains("setup = \"npx --yes --force pnpm@9.15.4 install --frozen-lockfile\""),
        "{}",
        r.read("migate.toml")
    );
}

#[test]
fn prisma_migration_folders_with_any_name_are_read_in_prismas_order() {
    // Prisma runs every folder under prisma/migrations, sorted by name (listMigrations.ts, Prisma 6.19), so renamed
    // folders (`01_init`) are migrations too, as in a real Prisma app.
    let r = Repo::new();
    r.write(
        "prisma/schema.prisma",
        "datasource db {\n  provider = \"postgresql\"\n}\n",
    );
    r.write(
        "prisma/migrations/01_init/migration.sql",
        "CREATE TABLE a (id int);\n",
    );
    r.write(
        "prisma/migrations/9_add/migration.sql",
        "ALTER TABLE a ADD COLUMN b int;\n",
    );
    let out = r.migate(&["ledger", "record", "--all", "--migrator", "prisma"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ledger = r.read("migate-ledger.json");
    assert!(
        ledger.contains("\"01_init\"") && ledger.contains("\"9_add\""),
        "{ledger}"
    );
    r.commit("base");
    // An edit to an applied one is caught.
    r.write(
        "prisma/migrations/01_init/migration.sql",
        "CREATE TABLE a (id bigint);\n",
    );
    let (code, out, _) = r.check("prisma");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("MG001") && out.contains("01_init"), "{out}");
    r.write(
        "prisma/migrations/01_init/migration.sql",
        "CREATE TABLE a (id int);\n",
    );
    // `10_more` sorts before `9_add` by name, so a fresh database runs it first, unlike production.
    r.write(
        "prisma/migrations/10_more/migration.sql",
        "ALTER TABLE a ADD COLUMN c int;\n",
    );
    let (code, out, _) = r.check("prisma");
    assert_ne!(code, 3, "{out}");
    assert!(out.contains("MG004") && out.contains("10_more"), "{out}");
}

#[test]
fn a_project_that_needs_another_migate_version_is_never_checked() {
    let r = rails();
    let version = env!("CARGO_PKG_VERSION");
    // A newer migate than this one: every command that reads migate.toml refuses (exit 3), and says which.
    r.write(
        "migate.toml",
        "required_version = \">=99\"\nmigrator = \"rails\"\n",
    );
    for args in [
        &["check", "--base", "main"][..],
        &["ledger", "record", "--all"],
        &["history", "--history-command", "true"],
    ] {
        let out = r.migate(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{args:?}: {err}");
        assert!(
            err.contains(">=99") && err.contains(&format!("this is migate {version}")),
            "{args:?}: {err}"
        );
    }
    // JSON output says so too: no clean document from a run that never checked.
    let out = r.migate(&["check", "--base", "main", "--format", "json"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("\"findings\": []"));
    // This version, or a range holding it, runs as usual.
    for ok in [
        format!(">={version}"),
        ">=0.1, <99".to_string(),
        version.to_string(),
    ] {
        r.write(
            "migate.toml",
            &format!("required_version = \"{ok}\"\nmigrator = \"rails\"\n"),
        );
        let (code, out, err) = r.check("rails");
        assert_eq!(code, 0, "{ok}: {out}{err}");
    }
    // A requirement migate cannot read is no pass either.
    r.write(
        "migate.toml",
        "required_version = \"^0.1\"\nmigrator = \"rails\"\n",
    );
    let (code, _, err) = r.check("rails");
    assert_eq!(code, 3);
    assert!(err.contains("is not a version requirement"), "{err}");
}
