//! Automatic backup (#236): the app writes the encrypted profile backup by
//! itself every N days into a chosen folder, and keeps the last few. The
//! backup password is kept in the system keychain (`SECRET`), never in a
//! file and never inside a backup.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil;

/// Keychain entry of the automatic backup password.
pub const SECRET: &str = "sauvegarde:auto";
const DAY: u64 = 86_400;
/// After a failure (folder unplugged…), try again one hour later.
const RETRY: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoBackup {
    pub enabled: bool,
    pub every_days: u32,
    pub folder: Option<PathBuf>,
    /// Automatic backups kept in the folder; older ones are deleted.
    pub keep: u32,
    pub last_at: u64,
    pub last_bytes: u64,
    pub last_error: Option<String>,
    pub last_try: u64,
    /// Public key of the account that turned the backups on and chose the
    /// folder and password: another account signed in on the same PC must
    /// not have its profile sealed with them (#243).
    pub owner: Option<String>,
}

impl Default for AutoBackup {
    fn default() -> Self {
        Self {
            enabled: false,
            every_days: 7,
            folder: None,
            keep: 4,
            last_at: 0,
            last_bytes: 0,
            last_error: None,
            last_try: 0,
            owner: None,
        }
    }
}

impl AutoBackup {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Self>(&raw).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let raw = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        fsutil::write_private(path, &raw)
    }

    pub fn sanitized(mut self) -> Self {
        self.every_days = self.every_days.clamp(1, 30);
        self.keep = self.keep.clamp(1, 20);
        self
    }

    /// Next planned backup, if it is on.
    pub fn next_at(&self) -> Option<u64> {
        if !self.enabled || self.folder.is_none() {
            return None;
        }
        let planned = self.last_at + u64::from(self.every_days) * DAY;
        Some(if self.last_error.is_some() {
            planned.min(self.last_try + RETRY)
        } else {
            planned
        })
    }

    pub fn due(&self, now: u64) -> bool {
        self.next_at().is_some_and(|at| at <= now)
    }
}

/// Start of the names of the automatic backups of an account.
pub fn prefix(pseudo_file_name: &str) -> String {
    format!("veldra-mesh-{pseudo_file_name}-auto-")
}

/// Name of a new automatic backup, sortable by date.
pub fn file_name(pseudo_file_name: &str, now: u64) -> String {
    let (y, m, d, hh, mm) = civil(now);
    format!(
        "{}{y:04}{m:02}{d:02}-{hh:02}{mm:02}.{}",
        prefix(pseudo_file_name),
        crate::backup::EXTENSION
    )
}

/// Deletes the oldest automatic backups of this account beyond `keep`.
/// Only files carrying the automatic prefix are touched.
pub fn prune(folder: &Path, pseudo_file_name: &str, keep: u32) -> usize {
    let start = prefix(pseudo_file_name);
    let ext = format!(".{}", crate::backup::EXTENSION);
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(&start) && n.ends_with(&ext))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names
        .iter()
        .skip(keep as usize)
        .filter(|n| std::fs::remove_file(folder.join(n)).is_ok())
        .count()
}

/// UTC date of a Unix time (days from civil, Howard Hinnant).
fn civil(secs: u64) -> (i64, u32, u32, u32, u32) {
    let days = (secs / DAY) as i64;
    let rest = secs % DAY;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rest / 3600) as u32, ((rest % 3600) / 60) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_every_n_days_and_retry_after_a_failure() {
        let mut a = AutoBackup::default();
        assert!(!a.due(u64::MAX / 2), "off");
        a.enabled = true;
        assert!(!a.due(10 * DAY), "no folder");
        a.folder = Some(PathBuf::from("/tmp"));
        a.last_at = 100 * DAY;
        assert!(!a.due(106 * DAY));
        assert!(a.due(107 * DAY));
        a.last_error = Some("dossier absent".into());
        a.last_try = 101 * DAY;
        assert!(a.due(101 * DAY + RETRY));
        assert_eq!(
            AutoBackup {
                every_days: 99,
                keep: 0,
                ..a
            }
            .sanitized()
            .every_days,
            30
        );
    }

    #[test]
    fn names_sort_by_date_and_only_old_auto_files_go() {
        // 2026-12-16 14:05 UTC.
        assert_eq!(
            file_name("lucie", 1_797_429_900),
            "veldra-mesh-lucie-auto-20261216-1405.veldra"
        );
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=6u64 {
            std::fs::write(dir.path().join(file_name("lucie", day * DAY * 30)), b"x").unwrap();
        }
        std::fs::write(dir.path().join("veldra-mesh-lucie.veldra"), b"hand").unwrap();
        std::fs::write(dir.path().join(file_name("alice", 5)), b"other").unwrap();
        assert_eq!(prune(dir.path(), "lucie", 4), 2);
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left.len(), 6);
        assert!(left.contains(&"veldra-mesh-lucie.veldra".to_owned()));
        assert!(!left.contains(&file_name("lucie", DAY * 30)));
    }
}
