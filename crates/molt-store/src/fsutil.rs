//! Small filesystem helpers shared by the store: atomic writes, error mapping, stamps.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use molt_core::MoltError;

/// Maps an `io::Error` to [`MoltError::Io`], for `.map_err(io_err("read", path))`.
pub(crate) fn io_err<'a>(
    op: &'a str,
    path: &'a Path,
) -> impl FnOnce(std::io::Error) -> MoltError + 'a {
    move |e| MoltError::Io {
        op: op.to_string(),
        path: path.display().to_string(),
        detail: e.to_string(),
    }
}

/// `Ok(None)` when the file does not exist.
pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, MoltError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err("read", path)(e)),
    }
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn tmp_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    target.with_file_name(name)
}

/// Write `bytes` to `path` so a crash leaves either the old file or the new one: a temp
/// file in the same folder, fsynced, renamed over the target, then the folder fsynced
/// (Unix). Creates the folder if needed. The temp file is removed on failure.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), MoltError> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir).map_err(io_err("create folder", dir))?;
    let tmp = tmp_path(path);
    let written = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        rename_retrying(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io_err("write", path)(e));
    }
    sync_dir(dir);
    Ok(())
}

/// Windows refuses a rename while an antivirus scanner or indexer has the target open;
/// that clears within moments, so retry briefly. Elsewhere a permission error is final.
fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let attempts = if cfg!(windows) { 8 } else { 1 };
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Err(e) if attempt < attempts && e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(15 * attempt));
                attempt += 1;
            }
            other => return other,
        }
    }
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

pub(crate) fn now_millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// `YYYYMMDDTHHMMSSmmmZ`, UTC, fixed width so names sort by time.
pub(crate) fn stamp(unix_millis: i64) -> String {
    let secs = unix_millis.div_euclid(1000);
    let ms = unix_millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}{ms:03}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

/// Whether `s` has the shape [`stamp`] produces. Backup rotation only ever touches names
/// that match, so a user's own `config.json.mine.bak` is never deleted.
pub(crate) fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            8 => *c == b'T',
            18 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

/// The inverse of [`stamp`].
pub(crate) fn parse_stamp(s: &str) -> Option<i64> {
    if !is_stamp(s) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s[r].parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (h, mi, sec, ms) = (n(9..11)?, n(11..13)?, n(13..15)?, n(15..18)?);
    Some((days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + sec) * 1000 + ms)
}

/// Proleptic Gregorian date to days since 1970-01-01 (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days since 1970-01-01 to a proleptic Gregorian date (H. Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_fixed_width_utc() {
        assert_eq!(stamp(0), "19700101T000000000Z");
        // 2026-12-11 10:15:30.123 UTC
        assert_eq!(stamp(1_796_984_130_123), "20261211T101530123Z");
        // leap day
        assert_eq!(stamp(1_709_164_800_000), "20240229T000000000Z");
        assert!(is_stamp(&stamp(1_796_984_130_123)));
        assert!(!is_stamp("mine"));
        assert!(!is_stamp("20261211T101530123"));
        assert!(!is_stamp("2026121xT101530123Z"));
    }

    #[test]
    fn stamps_parse_back() {
        for ms in [0, 1_709_164_800_000, 1_796_984_130_123, 4_102_444_799_999] {
            assert_eq!(parse_stamp(&stamp(ms)), Some(ms));
        }
        assert_eq!(parse_stamp("nonsense"), None);
    }

    #[test]
    fn stamps_sort_by_time() {
        assert!(stamp(1_000) < stamp(1_001));
        assert!(stamp(999_999_999_999) < stamp(1_796_984_130_123));
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sub").join("f.json");
        atomic_write(&target, b"one").unwrap();
        atomic_write(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["f.json"]);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // The target is a non-empty directory: the rename must fail.
        let target = dir.path().join("t");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"x").unwrap();
        assert!(atomic_write(&target, b"new").is_err());
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["t"]);
        assert!(target.join("keep").exists());
    }
}
