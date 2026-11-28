//! Timestamped library backups with retention.

use chrono::NaiveDateTime;
use std::fs;
use std::path::{Path, PathBuf};

const PREFIX: &str = "library-";

/// Copies `source` into `dir` as `library-YYYYmmdd-HHMMSS.json` and keeps only the newest `keep` backups.
pub fn backup(source: &Path, dir: &Path, now: NaiveDateTime, keep: usize) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let target = dir.join(format!("{PREFIX}{}.json", now.format("%Y%m%d-%H%M%S")));
    fs::copy(source, &target).map_err(|e| format!("Backup failed: {e}"))?;
    let mut all = list(dir)?;
    all.sort();
    let excess = all.len().saturating_sub(keep.max(1));
    for old in &all[..excess] {
        let _ = fs::remove_file(old);
    }
    Ok(target)
}

/// Backups in `dir`, oldest first.
pub fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(".json")))
        .collect();
    out.sort();
    Ok(out)
}

/// Seconds since the newest backup was written, if any.
pub fn newest_age_secs(dir: &Path) -> Option<u64> {
    let newest = list(dir).ok()?.pop()?;
    let modified = fs::metadata(newest).ok()?.modified().ok()?;
    modified.elapsed().ok().map(|d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn keeps_only_newest() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("library.json");
        fs::write(&source, "{}").unwrap();
        let backups = dir.path().join("backups");
        for minute in 0..5 {
            let t = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(10, minute, 0).unwrap();
            backup(&source, &backups, t, 3).unwrap();
        }
        let names: Vec<String> = list(&backups).unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, ["library-20260101-100200.json", "library-20260101-100300.json", "library-20260101-100400.json"]);
        assert!(newest_age_secs(&backups).is_some());
    }
}
