// SPDX-License-Identifier: GPL-2.0-or-later

//! Local store of flash backups: `<root>/<YYYY-MM-DD>/<HH-MM-SS>_<label>.bin`.
//! Listing also picks up any other `.bin` under the root (e.g. older
//! `just backup` files or a hand-made full backup), so they can be restored.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{Error, Result};

/// Local date and time of a backup, supplied by the caller (the core has no
/// clock or time zone handling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timestamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// A `.bin` found under the backup root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupEntry {
    pub path: PathBuf,
    /// Path relative to the root, with `/` separators.
    pub relative: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

fn io_err(path: &Path, e: &std::io::Error) -> Error {
    Error::Io(format!("{}: {e}", path.display()))
}

/// Keeps `[A-Za-z0-9_-]`, maps everything else to `_`; empty gives `flash`.
#[must_use]
pub fn sanitize_label(label: &str) -> String {
    let clean: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "flash".into()
    } else {
        clean
    }
}

/// Where a backup taken at `ts` goes.
#[must_use]
pub fn backup_path(root: &Path, ts: Timestamp, label: &str) -> PathBuf {
    root.join(format!("{:04}-{:02}-{:02}", ts.year, ts.month, ts.day))
        .join(format!(
            "{:02}-{:02}-{:02}_{}.bin",
            ts.hour,
            ts.minute,
            ts.second,
            sanitize_label(label)
        ))
}

/// Label the GUI gives backups of an RP2040 in BOOTSEL: `rp2040_<serial>`,
/// where the serial is the boot ROM's (the flash unique ID).
#[must_use]
pub fn rp2040_label(serial: Option<&str>) -> String {
    serial.map_or_else(
        || "rp2040".to_owned(),
        |s| format!("rp2040_{}", sanitize_label(s)),
    )
}

/// The board serial recorded in a backup file name (`…_rp2040_<serial>.bin`),
/// if the name follows that pattern.
#[must_use]
pub fn serial_from_name(name: &str) -> Option<&str> {
    let file = name.rsplit(['/', '\\']).next()?;
    let stem = file
        .strip_suffix(".bin")
        .or_else(|| file.strip_suffix(".BIN"))?;
    let (_, serial) = stem.rsplit_once("rp2040_")?;
    (!serial.is_empty() && serial.chars().all(|c| c.is_ascii_alphanumeric())).then_some(serial)
}

/// Saves `data` as a new backup; never overwrites an existing file.
pub fn save_backup(root: &Path, ts: Timestamp, label: &str, data: &[u8]) -> Result<PathBuf> {
    let path = backup_path(root, ts, label);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| io_err(dir, &e))?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| io_err(&path, &e))?;
    file.write_all(data).map_err(|e| io_err(&path, &e))?;
    file.sync_all().map_err(|e| io_err(&path, &e))?;
    Ok(path)
}

/// Every `.bin` under `root`, newest first. A missing root is an empty list.
pub fn list_backups(root: &Path) -> Result<Vec<BackupEntry>> {
    let mut out = Vec::new();
    if root.is_dir() {
        collect(root, root, &mut out)?;
    }
    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.relative.cmp(&a.relative))
    });
    Ok(out)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<BackupEntry>) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| io_err(dir, &e))? {
        let entry = entry.map_err(|e| io_err(dir, &e))?;
        let path = entry.path();
        let meta = entry.metadata().map_err(|e| io_err(&path, &e))?;
        if meta.is_dir() {
            collect(root, &path, out)?;
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bin"))
        {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push(BackupEntry {
                path,
                relative,
                size: meta.len(),
                modified: meta.modified().ok(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TS: Timestamp = Timestamp {
        year: 2026,
        month: 11,
        day: 29,
        hour: 1,
        minute: 2,
        second: 3,
    };

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("keebscreen-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn paths_and_labels() {
        let p = backup_path(Path::new("/b"), TS, "rp2040 E660/58");
        assert_eq!(p, Path::new("/b/2026-11-29/01-02-03_rp2040_E660_58.bin"));
        assert_eq!(sanitize_label(""), "flash");
    }

    #[test]
    fn serials_in_names() {
        assert_eq!(rp2040_label(Some("E0C9125B0D9B")), "rp2040_E0C9125B0D9B");
        assert_eq!(rp2040_label(None), "rp2040");
        assert_eq!(
            serial_from_name("2026-11-29/01-37-02_rp2040_E0C9125B0D9B.bin"),
            Some("E0C9125B0D9B")
        );
        assert_eq!(serial_from_name("01-37-02_rp2040.bin"), None);
        assert_eq!(serial_from_name("khor_fw_full.bin"), None);
        let path = backup_path(Path::new("b"), TS, &rp2040_label(Some("ABC123")));
        assert_eq!(serial_from_name(&path.to_string_lossy()), Some("ABC123"));
    }

    #[test]
    fn save_and_list() {
        let root = temp_root("store");
        assert_eq!(list_backups(&root).unwrap(), []);
        let saved = save_backup(&root, TS, "board", &[1, 2, 3]).unwrap();
        assert!(
            save_backup(&root, TS, "board", &[4]).is_err(),
            "never overwrites"
        );
        fs::write(root.join("old_full.bin"), [0u8; 8]).unwrap();
        fs::write(root.join("notes.txt"), "x").unwrap();

        let list = list_backups(&root).unwrap();
        let names: Vec<&str> = list.iter().map(|e| e.relative.as_str()).collect();
        assert_eq!(list.len(), 2);
        assert!(names.contains(&"2026-11-29/01-02-03_board.bin"));
        assert!(names.contains(&"old_full.bin"));
        assert_eq!(fs::read(saved).unwrap(), [1, 2, 3]);
        let _ = fs::remove_dir_all(&root);
    }
}
