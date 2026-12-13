//! The ledger file: JSON, migration id -> its two digests, sorted by id so diffs stay readable.
//!
//! ```json
//! { "20260101000000_create_orders": { "sha256": "…", "code_sha256": "…" } }
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use migate_core::ledger::{Entry, Ledger};
use serde::{Deserialize, Serialize};

/// How a ledger file stores each entry (`ledger_format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// migate's own: `{id: {"sha256": …, "code_sha256": …}}`.
    Migate,
    /// A project's own record, `{name: sha256 of the file's raw bytes}`: no code-only hash, so any edit is MG001.
    Sha256,
}

impl Format {
    pub fn from_config(value: Option<&str>) -> Result<Format, String> {
        match value {
            None | Some("migate") => Ok(Format::Migate),
            Some("sha256") => Ok(Format::Sha256),
            Some(other) => Err(format!(
                "ledger_format `{other}`: use \"migate\" or \"sha256\""
            )),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    sha256: String,
    code_sha256: String,
}

/// Parse ledger text; `origin` names where it came from, for messages.
pub fn parse(text: &str, origin: &str, format: Format) -> Result<Ledger, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("{origin}: not valid JSON: {e}"))?;
    if format == Format::Sha256 {
        let names: BTreeMap<String, String> = serde_json::from_value(value)
            .map_err(|e| format!("{origin}: not a {{name: sha256}} record: {e}"))?;
        return Ok(names
            .into_iter()
            .map(|(id, sha256)| {
                (
                    id,
                    Entry {
                        sha256,
                        code_sha256: String::new(),
                    },
                )
            })
            .collect());
    }
    let old_format = value
        .as_object()
        .is_some_and(|map| map.values().any(serde_json::Value::is_string));
    if old_format {
        return Err(format!(
            "{origin}: entries are plain strings (the older {{name: hash}} format); migate needs \
             {{id: {{\"sha256\": …, \"code_sha256\": …}}}}: re-record them with `migate ledger record`, or read the file as it is with ledger_format = \"sha256\""
        ));
    }
    let stored: BTreeMap<String, Stored> =
        serde_json::from_value(value).map_err(|e| format!("{origin}: not a migate ledger: {e}"))?;
    Ok(stored
        .into_iter()
        .map(|(id, s)| {
            (
                id,
                Entry {
                    sha256: s.sha256,
                    code_sha256: s.code_sha256,
                },
            )
        })
        .collect())
}

/// The ledger in the working tree; a missing file is an empty ledger (a project adopting migate).
pub fn read(path: &Path, format: Format) -> Result<Ledger, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text, &path.display().to_string(), format),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Ledger::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn write(path: &Path, ledger: &Ledger, format: Format) -> Result<(), String> {
    if format == Format::Sha256 {
        let names: BTreeMap<&String, &String> =
            ledger.iter().map(|(id, e)| (id, &e.sha256)).collect();
        let mut text = serde_json::to_string_pretty(&names).map_err(|e| e.to_string())?;
        text.push('\n');
        return replace(path, &text);
    }
    let stored: BTreeMap<&String, Stored> = ledger
        .iter()
        .map(|(id, e)| {
            (
                id,
                Stored {
                    sha256: e.sha256.clone(),
                    code_sha256: e.code_sha256.clone(),
                },
            )
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&stored).map_err(|e| e.to_string())?;
    text.push('\n');
    replace(path, &text)
}

/// An exclusive hold on the ledger at `path`, kept from its read to its rewrite: two `ledger record` runs at once each
/// write back the ledger they read, so one run's entry would be lost. The lock file is in the temp folder, named by
/// the ledger's full path (a rename replaces the ledger's own inode, so it cannot hold a lock), and the project gets no
/// file of it.
pub fn lock(path: &Path) -> Result<fs::File, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let full = fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .join(path.file_name().unwrap_or_default());
    let hash = migate_core::hash::raw_sha256(full.as_os_str().as_encoded_bytes());
    let at = std::env::temp_dir().join(format!("migate-ledger-{}.lock", &hash[..16]));
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&at)
        .and_then(|f| f.lock().map(|()| f))
        .map_err(|e| format!("{}: {e}", at.display()))?;
    Ok(file)
}

/// Write `text` beside `path`, flush it to disk, then rename it over `path`: a crash or a full disk mid-write leaves
/// the old ledger whole rather than a truncated one.
fn replace(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.tmp"));
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let mut file = fs::File::create(&temp).map_err(|e| at(&temp, e))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| at(&temp, e))?;
    fs::rename(&temp, path).map_err(|e| at(path, e))
}

#[cfg(test)]
mod tests {
    use super::replace;

    #[test]
    fn a_write_that_fails_leaves_the_old_ledger_whole() {
        let dir = std::env::temp_dir().join(format!("migate-ledger-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ledger.json");
        replace(&path, "old\n").unwrap();
        replace(&path, "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        assert!(!dir.join(".ledger.json.tmp").exists());
        // The new text cannot be written (its temporary path is taken by a folder): the ledger keeps what it held.
        std::fs::create_dir(dir.join(".ledger.json.tmp")).unwrap();
        assert!(replace(&path, "lost\n").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
