//! 7z extraction. git-updater runs 7-Zip itself (compiled to WASM); this is the pure-Rust
//! equivalent, with the parts of 7-Zip's behaviour that matter observed against it:
//!
//! - Unix modes stored by p7zip/7-Zip (the attribute word's high half, flagged by `0x8000`)
//!   are applied to files, so an executable stays executable; directory modes are not.
//! - A Unix symlink entry is recreated as a symlink. 7-Zip refuses one that points out of
//!   the extraction root and exits non-zero, which git-updater turns into a failed install:
//!   so does this.
//! - An entry whose name would leave the destination is dropped, like the tar reader does.
//!   (Not measured against 7-Zip: it has no equivalent fixture.)

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use sevenz_rust2::{ArchiveReader, Password};

use super::path::{Containment, relative, safe_join, safe_link_target};
use super::{EntryKind, MODE_MASK, Written, apply_mode, make_symlink, remove_link, write_file};

/// 7-Zip's marker that the high 16 bits of the attribute word hold a Unix `st_mode`.
const UNIX_EXTENSION: u32 = 0x8000;
const S_IFMT: u32 = 0o170_000;
const S_IFLNK: u32 = 0o120_000;

fn failure(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

pub fn extract_7z(archive: &Path, dest: &Path) -> io::Result<Vec<Written>> {
    let mut reader =
        ArchiveReader::new(File::open(archive)?, Password::empty()).map_err(failure)?;
    let mut contained = Containment::new(dest);
    let mut written = Vec::new();
    let mut modes: Vec<(PathBuf, u32)> = Vec::new();
    let mut error: Option<io::Error> = None;

    let result = reader.for_each_entries(|entry, data| {
        if error.is_some() {
            return Ok(false);
        }
        let mut one = || -> io::Result<()> {
            if entry.is_anti_item {
                return Ok(());
            }
            let Some(full) = safe_join(dest, &entry.name) else {
                return Ok(()); // would leave the destination: dropped
            };
            if entry.is_directory {
                if contained.allows(&full) {
                    fs::create_dir_all(&full)?;
                }
                return Ok(());
            }
            if !contained.allows(&full) {
                return Err(failure(format!(
                    "{}: the path goes through a symbolic link",
                    entry.name
                )));
            }
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent)?;
            }
            let attr = entry
                .has_windows_attributes
                .then_some(entry.windows_attributes);
            let mode = attr
                .filter(|a| a & UNIX_EXTENSION != 0)
                .map_or(0, |a| a >> 16);
            if mode & S_IFMT == S_IFLNK {
                let mut text = String::new();
                data.read_to_string(&mut text)?;
                let base = full.parent().unwrap_or(dest);
                if safe_link_target(dest, base, &text).is_none() {
                    return Err(failure(format!(
                        "{}: the link points outside the destination",
                        entry.name
                    )));
                }
                if fs::symlink_metadata(&full).is_ok() {
                    remove_link(&full)?;
                }
                make_symlink(&text, &full)?;
                contained.forget();
                written.push(Written {
                    path: relative(dest, &full),
                    mode: mode & MODE_MASK,
                    kind: EntryKind::Symlink,
                });
                return Ok(());
            }
            write_file(&full, data)?;
            if mode & MODE_MASK != 0 {
                modes.push((full.clone(), mode & MODE_MASK));
            }
            written.push(Written {
                path: relative(dest, &full),
                mode: mode & MODE_MASK,
                kind: EntryKind::File,
            });
            Ok(())
        };
        if let Err(e) = one() {
            error = Some(e);
            return Ok(false);
        }
        Ok(true)
    });
    if let Some(e) = error {
        return Err(e);
    }
    result.map_err(failure)?;
    for (path, mode) in modes {
        apply_mode(&path, mode);
    }
    Ok(written)
}
