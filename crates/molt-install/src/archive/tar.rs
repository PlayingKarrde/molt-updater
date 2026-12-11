//! Minimal tar reader: port of git-updater `src/tar.js`.
//!
//! Hand-written rather than a tar crate because the behaviour is the spec: an entry that
//! would escape the destination is dropped and the rest still extracts, bad link targets
//! are skipped never rewritten, and the Unix mode bits are read off the header and applied.
//! A Linux or macOS build that extracts without its executable bit does not fail during the
//! update, it fails silently at first launch, so the modes are the whole point.
//!
//! Departures from git-updater are D8-F16 (archive hardening): see the comments marked so.
//!
//! Supports what real release tarballs use: regular files, directories, symlinks and
//! hardlinks, GNU long names (`L`) and pax `path`. Everything else (`K` GNU long link names,
//! pax `linkpath`, devices, FIFOs) is skipped, as git-updater does.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use super::path::{Containment, relative, safe_join, safe_link_target};
use super::{EntryKind, MODE_MASK, Written, apply_mode, make_symlink, remove_link, write_file};

const BLOCK: usize = 512;
/// Longest GNU long name or pax header read into memory (D8-F16: git-updater has no limit;
/// a longer one is truncated here).
const MAX_META: u64 = 16 * 1024 * 1024;

/// A NUL-terminated field, decoded as UTF-8 (lossily).
fn field(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// An octal field: every non-octal character is dropped first, so spaces and NULs are
/// harmless. Empty is 0. (Base-256 sizes for entries over 8 GiB are not supported; neither
/// are they in git-updater.)
fn octal(buf: &[u8]) -> u64 {
    field(buf)
        .chars()
        .filter(|c| ('0'..='7').contains(c))
        .fold(0u64, |acc, c| {
            acc.saturating_mul(8)
                .saturating_add(u64::from(c) - u64::from('0'))
        })
}

/// pax extended headers are `<len> <key>=<value>\n` records; only `path` matters. Same
/// leftmost-match rule as the JS regex `(?:^|\n)\d+ path=([^\n]*)\n`: the record must end
/// with a newline, and the length field is not honoured.
fn pax_path(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none() {
            break; // the last piece has no terminating newline
        }
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        if let Some(value) = line[digits..].strip_prefix(" path=") {
            return value.to_owned();
        }
    }
    String::new()
}

fn truncated() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "the archive is cut short (it ends inside an entry)",
    )
}

/// Read up to `buf.len()` bytes, stopping early only at end of input.
fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Discard `n` bytes; returns how many were actually there.
fn skip<R: Read>(r: &mut R, n: u64) -> io::Result<u64> {
    io::copy(&mut r.by_ref().take(n), &mut io::sink())
}

/// Extract an uncompressed tar stream into `dest`. Returns one record per entry written
/// (path relative to `dest`, mode, kind). The mode is reported on every OS, even where
/// `chmod` is a no-op, so the permission handling is testable from any host.
pub fn extract_tar<R: Read>(mut r: R, dest: &Path) -> io::Result<Vec<Written>> {
    let mut contained = Containment::new(dest);
    let mut written = Vec::new();
    let mut dir_modes: Vec<(PathBuf, u32)> = Vec::new();
    // From a GNU `L` or pax `x` header that precedes the real entry. Empty means none.
    let mut long_name = String::new();

    loop {
        let mut head = [0u8; BLOCK];
        // Nothing left is a clean end (some writers omit the zero blocks); a partial block is
        // a cut-off archive (D8-F16: git-updater accepts it silently).
        match read_full(&mut r, &mut head)? {
            0 => break,
            BLOCK => {}
            _ => return Err(truncated()),
        }
        // Two consecutive zero blocks terminate the archive; one is enough to stop on.
        if head.iter().all(|&b| b == 0) {
            break;
        }

        let prefix = field(&head[345..500]);
        let mut name = field(&head[0..100]);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let mode = octal(&head[100..108]) as u32;
        let size = octal(&head[124..136]);
        let kind = head[156];
        let linkname = field(&head[157..257]);
        let padding = size.div_ceil(BLOCK as u64) * BLOCK as u64 - size;

        // Header-only metadata entries.
        if matches!(kind, b'L' | b'x' | b'X') {
            let mut data = Vec::new();
            r.by_ref().take(size.min(MAX_META)).read_to_end(&mut data)?;
            let rest = size - data.len() as u64;
            if rest > 0 {
                // Over the cap (or truncated): skip what is left. A truncated stream ends here.
                skip(&mut r, rest)?;
            }
            if (data.len() as u64) < size.min(MAX_META) || skip(&mut r, padding)? < padding {
                return Err(truncated());
            }
            if kind == b'L' {
                // GNU long name: this entry's data IS the next entry's path.
                let text = String::from_utf8_lossy(&data);
                long_name = text.trim_end_matches('\0').to_owned();
            } else {
                let p = pax_path(&data);
                if !p.is_empty() {
                    long_name = p;
                }
            }
            continue;
        }
        if kind == b'g' {
            // Global pax header, not per-entry.
            if skip(&mut r, size + padding)? < size + padding {
                return Err(truncated());
            }
            continue;
        }

        if !long_name.is_empty() {
            name = std::mem::take(&mut long_name);
        }

        // Decide what to do with the entry before reading its data. The block's value says
        // whether the stream ended inside this entry.
        let full = if name.is_empty() {
            None
        } else {
            safe_join(dest, &name) // None: a traversal attempt, drop the entry and keep going
        };
        let ended = 'entry: {
            let Some(full) = full else {
                break 'entry skip(&mut r, size + padding)? < size + padding;
            };
            match kind {
                b'5' => {
                    let ended = skip(&mut r, size + padding)? < size + padding;
                    if contained.allows(&full) {
                        fs::create_dir_all(&full)?;
                        // Directory modes are applied last: a read-only dir would block
                        // writing into it.
                        if mode != 0 {
                            dir_modes.push((full, mode & MODE_MASK));
                        }
                    }
                    ended
                }
                b'2' | b'1' => {
                    // A .app bundle's Contents/Frameworks is full of these, and dropping them
                    // silently corrupts the bundle, so a bad target is skipped, never
                    // rewritten. The target must stay inside `dest` but is free to point
                    // upward within it. A symlink's target is relative to its own directory;
                    // a tar hardlink's is relative to the archive root.
                    let ended = skip(&mut r, size + padding)? < size + padding;
                    let symlink = kind == b'2';
                    let base = if symlink {
                        full.parent().unwrap_or(dest)
                    } else {
                        dest
                    };
                    let Some(target) = safe_link_target(dest, base, &linkname) else {
                        break 'entry ended;
                    };
                    if !contained.allows(&full) {
                        break 'entry ended;
                    }
                    if !symlink && !hardlink_source_ok(&mut contained, &target) {
                        break 'entry ended;
                    }
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    if link_entry(&full, &target, &linkname, symlink).is_ok() {
                        if symlink {
                            // D8-F16: a new link may make cached verdicts stale.
                            contained.forget();
                        }
                        written.push(Written {
                            path: relative(dest, &full),
                            mode: mode & MODE_MASK,
                            kind: if symlink {
                                EntryKind::Symlink
                            } else {
                                EntryKind::Hardlink
                            },
                        });
                    }
                    ended
                }
                b'0' | 0 | b'7' => {
                    if !contained.allows(&full) {
                        break 'entry skip(&mut r, size + padding)? < size + padding;
                    }
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let copied = write_file(&full, &mut r.by_ref().take(size))?;
                    let ended = copied < size || skip(&mut r, padding)? < padding;
                    if mode != 0 {
                        apply_mode(&full, mode & MODE_MASK);
                    }
                    written.push(Written {
                        path: relative(dest, &full),
                        mode: mode & MODE_MASK,
                        kind: EntryKind::File,
                    });
                    ended
                }
                // char/block/fifo and anything unknown (GNU `K`, ...): not ours.
                _ => skip(&mut r, size + padding)? < size + padding,
            }
        };
        if ended {
            return Err(truncated());
        }
    }

    // Read to the end so a decompressor verifies its own checksum (a corrupt gzip tail is
    // an error, as it is when git-updater gunzips the whole file first).
    io::copy(&mut r, &mut io::sink())?;

    for (dir, mode) in dir_modes {
        // Only a real directory: a symlink here would chmod whatever it points at (D8-F16).
        if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            apply_mode(&dir, mode);
        }
    }
    Ok(written)
}

/// D8-F16: a hardlink's source must be a real file inside the destination: not a symlink (whose
/// real target could be anywhere) and not reached through a symlinked directory.
fn hardlink_source_ok(contained: &mut Containment, target: &Path) -> bool {
    contained.allows(target)
        && fs::symlink_metadata(target).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
}

/// Create the link, replacing whatever is there. An error (including a directory in the
/// way) skips the entry silently, as git-updater's `try {} catch {}` does.
fn link_entry(full: &Path, target: &Path, linkname: &str, symlink: bool) -> io::Result<()> {
    match fs::symlink_metadata(full) {
        Ok(m) if m.is_dir() => return Err(io::Error::other("a directory is in the way")),
        Ok(_) => remove_link(full)?,
        Err(_) => {}
    }
    if symlink {
        make_symlink(linkname, full)
    } else {
        fs::hard_link(target, full)
    }
}

/// Extract a `.tar` or `.tar.gz`/`.tgz` file. Anything else must be decompressed first (the
/// caller streams `.tar.xz` and `.tar.bz2` through [`extract_tar`] directly). Gzip is
/// recognised by name or by its magic bytes.
pub fn extract_tar_file(archive: &Path, dest: &Path) -> io::Result<Vec<Written>> {
    let mut input = BufReader::new(File::open(archive)?);
    let lower = archive.to_string_lossy().to_ascii_lowercase();
    let gz_by_name = lower.ends_with(".tgz") || lower.ends_with(".tar.gz");
    let gz_by_magic = input.fill_buf()?.starts_with(&[0x1f, 0x8b]);
    if gz_by_name || gz_by_magic {
        extract_tar(flate2::read::MultiGzDecoder::new(input), dest)
    } else {
        extract_tar(input, dest)
    }
}
