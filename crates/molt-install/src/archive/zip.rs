//! Zip extraction: the replacement for git-updater's `AdmZip.extractAllTo` followed by
//! `restoreZipModes`.
//!
//! A zip records Unix permissions in each entry's external-attribute field. Without
//! re-applying them every binary lands non-executable and the app fails at first launch,
//! long after the update reported success. A zip built on Windows carries no such
//! attributes; those entries are left alone.
//!
//! Behaviour kept from adm-zip, deliberately:
//! - an entry name is clamped at the destination root, never refused (`../x` becomes `x`);
//! - a symlink entry becomes a regular file holding the link text, with the mode the
//!   archive gave it (no zip symlink is ever recreated);
//! - modes come from the raw attribute field, `(attr >> 16) & MODE_MASK`, whatever system
//!   created the archive.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::path::{Containment, clamped_join, relative, resolves_below};
use super::{EntryKind, MODE_MASK, Written, apply_mode, write_file};

fn bad(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// The raw external attributes of a central-directory record, read straight from the file:
/// the `zip` crate synthesises Unix modes for DOS-made archives, which would apply modes
/// where git-updater applies none.
fn external_attrs(raw: &mut File, central_header_start: u64) -> Option<u32> {
    let mut rec = [0u8; 46];
    raw.seek(SeekFrom::Start(central_header_start)).ok()?;
    raw.read_exact(&mut rec).ok()?;
    if rec[0..4] != [0x50, 0x4b, 0x01, 0x02] {
        return None;
    }
    Some(u32::from_le_bytes([rec[38], rec[39], rec[40], rec[41]]))
}

pub fn extract_zip(archive: &Path, dest: &Path) -> io::Result<Vec<Written>> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(bad)?;
    let mut raw = File::open(archive)?;
    let mut contained = Containment::new(dest);
    let mut written = Vec::new();
    let mut modes: Vec<(PathBuf, u32)> = Vec::new();

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        let name = entry.name().to_owned();
        let Some(full) = clamped_join(dest, &name) else {
            continue;
        };
        if !contained.allows(&full) {
            // adm-zip refuses to write through a symlinked path component (an error, not a skip).
            return Err(bad(format!(
                "{name}: the path goes through a symbolic link"
            )));
        }
        if name.ends_with('/') || name.ends_with('\\') {
            fs::create_dir_all(&full)?;
            continue;
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        write_file(&full, &mut entry)?;

        let attr = external_attrs(&mut raw, entry.central_header_start()).unwrap_or(0);
        let mode = (attr >> 16) & MODE_MASK;
        if mode != 0 && resolves_below(dest, &name) {
            modes.push((full.clone(), mode));
        }
        written.push(Written {
            path: relative(dest, &full),
            mode,
            kind: EntryKind::File,
        });
    }
    // After every file is written, so a read-only file cannot block a later duplicate.
    for (path, mode) in modes {
        apply_mode(&path, mode);
    }
    Ok(written)
}
