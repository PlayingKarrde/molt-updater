//! Where an archive entry may be written, and where a link may point.
//!
//! Port of git-updater `tar.js` `safeJoin`, `safeLinkTarget`, `realContained` and
//! `containmentChecker`. The lexical rules are pure (no filesystem access, and no host
//! `path` flavour: they work on path components), so the golden fixtures run the same on
//! every OS. The real-path check is the second half: a lexically innocent name can still
//! write through a symlinked directory that already exists at the destination
//! (CVE-2026-76845 in adm-zip had that shape).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// A path reduced to its anchor (`/`, `C:\`) and normal segments, with `.` and `..` already
/// applied. This is `path.resolve` for the purposes of containment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lexical {
    anchor: PathBuf,
    segs: Vec<OsString>,
}

impl Lexical {
    /// `path.resolve(p)`: a path with no root is taken relative to the current directory.
    /// Callers pass absolute paths; this only keeps a relative one from escaping silently.
    fn of(path: &Path) -> Option<Lexical> {
        let absolute;
        let path = if path.has_root() || path.components().next().is_some_and(is_prefix) {
            path
        } else {
            absolute = std::env::current_dir().ok()?.join(path);
            &absolute
        };
        let mut lex = Lexical {
            anchor: PathBuf::new(),
            segs: Vec::new(),
        };
        for c in path.components() {
            match c {
                Component::Prefix(_) | Component::RootDir => lex.anchor.push(c.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    lex.segs.pop();
                }
                Component::Normal(s) => lex.segs.push(s.to_owned()),
            }
        }
        Some(lex)
    }

    /// Apply a `/`-separated relative name. `..` stops at the root, as in `path.resolve`.
    fn apply(&mut self, rel: &str) {
        for part in rel.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    self.segs.pop();
                }
                other => self.segs.push(OsString::from(other)),
            }
        }
    }

    fn to_path(&self) -> PathBuf {
        let mut p = self.anchor.clone();
        p.extend(&self.segs);
        p
    }

    /// `full === root || full.startsWith(root + path.sep)`. When the root is a filesystem
    /// root, `root + sep` is `//`, which nothing matches: only the root itself is "inside"
    /// it (git-updater behaviour, kept: fixtures `safeJoin` with destDir `/`).
    fn is_within(&self, root: &Lexical) -> bool {
        self.anchor == root.anchor
            && (self.segs == root.segs
                || (!root.segs.is_empty() && self.segs.starts_with(&root.segs)))
    }
}

fn is_prefix(c: Component<'_>) -> bool {
    matches!(c, Component::Prefix(_))
}

/// The names git-updater refuses before resolving anything: empty, absolute, or starting
/// with a drive letter (`C:`). Backslashes count as separators first.
fn cleaned(name: &str) -> Option<String> {
    let cleaned = name.replace('\\', "/");
    let bytes = cleaned.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    // D8-F16: on Windows a `C:` inside a later segment would make `PathBuf::push` replace
    // the whole path (and a `:` names an alternate data stream), so it is refused there too.
    if cleaned.is_empty()
        || cleaned.starts_with('/')
        || drive
        || (cfg!(windows) && cleaned.contains(':'))
    {
        None
    } else {
        Some(cleaned)
    }
}

/// Reject anything that would land outside `dest`: absolute paths, drive letters and `..`
/// traversal alike. Returns the resolved absolute path, or `None` to skip the entry.
///
/// Lexical only; see [`Containment`] for the symlink-aware half.
pub fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let name = cleaned(name)?;
    let root = Lexical::of(dest)?;
    let mut full = root.clone();
    full.apply(&name);
    full.is_within(&root).then(|| full.to_path())
}

/// Where a link's target is allowed to point: resolved against `base_dir` and then
/// validated against `dest`, not against `base_dir`. So `../Frameworks/x` inside the
/// extraction root is fine (every `.app` bundle is built from such links) and anything
/// leaving the root is not. A symlink's `base_dir` is its own directory; a tar hardlink's is
/// the archive root.
pub fn safe_link_target(dest: &Path, base_dir: &Path, linkname: &str) -> Option<PathBuf> {
    let linkname = cleaned(linkname)?;
    let root = Lexical::of(dest)?;
    let mut resolved = Lexical::of(base_dir)?;
    resolved.apply(&linkname);
    resolved.is_within(&root).then(|| resolved.to_path())
}

/// Where a zip entry lands. Not a refusal: git-updater's zip extractor (adm-zip) clamps
/// the name at the destination root instead (`../x` becomes `x`, `/etc/p` becomes `etc/p`,
/// backslashes are separators), so an entry can never leave `dest` but is never dropped for
/// trying. `None` only for an empty name or an unresolvable `dest`.
///
/// On Windows a segment containing `:` is dropped (D8-F16, R2 F8, as [`cleaned`] refuses the whole
/// name there): `PathBuf::push` of `C:evil` replaces the path built so far, and `a.txt:s`
/// names an alternate data stream. If that leaves nothing of the name, the entry is skipped.
pub(crate) fn clamped_join(dest: &Path, name: &str) -> Option<PathBuf> {
    clamped_join_for(dest, name, cfg!(windows))
}

/// [`clamped_join`] with the Windows rule chosen by the caller, so it is testable anywhere.
fn clamped_join_for(dest: &Path, name: &str, windows: bool) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let mut full = Lexical::of(dest)?;
    let mut rel = Lexical {
        anchor: PathBuf::new(),
        segs: Vec::new(),
    };
    rel.apply(&name.replace('\\', "/"));
    if windows {
        let before = rel.segs.len();
        rel.segs.retain(|s| !s.to_string_lossy().contains(':'));
        if rel.segs.is_empty() && before > 0 {
            return None;
        }
    }
    full.segs.extend(rel.segs);
    Some(full.to_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_with_a_colon_is_dropped_on_windows_only() {
        let dest = Path::new("/dest");
        // R2 F8: a drive-relative or stream-named segment can't replace or extend the path.
        assert_eq!(
            clamped_join_for(dest, "a/C:evil/b.txt", true),
            Some(PathBuf::from("/dest/a/b.txt"))
        );
        assert_eq!(
            clamped_join_for(dest, "C:\\Windows\\x.dll", true),
            Some(PathBuf::from("/dest/Windows/x.dll"))
        );
        assert_eq!(clamped_join_for(dest, "file.txt:stream", true), None);
        assert_eq!(clamped_join_for(dest, "D:", true), None);
        // Elsewhere a colon is an ordinary character. (Not asserted on a Windows host, where
        // `PathBuf` itself treats `C:evil` as a drive: that is the reason for the rule.)
        #[cfg(not(windows))]
        assert_eq!(
            clamped_join_for(dest, "a/C:evil/b.txt", false),
            Some(PathBuf::from("/dest/a/C:evil/b.txt"))
        );
        // Nothing else changes: `..` still clamps, an empty name is still no entry.
        assert_eq!(
            clamped_join_for(dest, "../x", true),
            Some(PathBuf::from("/dest/x"))
        );
        assert_eq!(clamped_join_for(dest, "", true), None);
    }
}

/// Whether `name`, used as written (no backslash handling, no clamping), resolves strictly
/// below `dest`. git-updater re-applies zip modes only to entries that pass this, so an
/// entry that was clamped into place keeps the mode it was created with.
pub(crate) fn resolves_below(dest: &Path, name: &str) -> bool {
    let bytes = name.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    // An absolute name makes `path.resolve` discard `dest`. A backslash is a separator only
    // on Windows, where applying a mode is a no-op anyway; elsewhere it names a file that
    // does not exist, so nothing gets the mode.
    if name.starts_with('/') || drive || name.contains('\\') {
        return false;
    }
    let Some(root) = Lexical::of(dest) else {
        return false;
    };
    let mut full = root.clone();
    full.apply(name);
    full.is_within(&root) && full.segs != root.segs
}

/// `full` relative to `dest`, `/`-separated (the manifest form). `full` must come from
/// [`safe_join`] on the same `dest`.
pub(crate) fn relative(dest: &Path, full: &Path) -> String {
    let (Some(root), Some(full)) = (Lexical::of(dest), Lexical::of(full)) else {
        return String::new();
    };
    full.segs
        .iter()
        .skip(root.segs.len())
        .map(|s| s.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether a write to a path is contained in the destination once symlinks are resolved:
/// the real path of the deepest existing ancestor must be the destination or inside it.
/// Directories this extractor creates itself are real directories, so once that ancestor is
/// inside, the rest is safe.
///
/// Verdicts are memoised per directory (one `canonicalize` per directory instead of per
/// entry). Call [`Containment::forget`] after creating a link (D8-F16): git-updater's argument that
/// "a directory known to be inside cannot later come to point outside" does not hold for a
/// link whose target is lexically inside but whose real resolution leaves.
#[derive(Debug)]
pub struct Containment {
    dest: PathBuf,
    root: Option<Option<PathBuf>>,
    seen: HashMap<PathBuf, bool>,
}

impl Containment {
    pub fn new(dest: &Path) -> Self {
        Containment {
            dest: dest.to_owned(),
            root: None,
            seen: HashMap::new(),
        }
    }

    /// `true` when writing `full` stays inside the destination. `false` skips the entry.
    pub fn allows(&mut self, full: &Path) -> bool {
        if self.root.is_none() {
            // The destination itself is gone: write nothing.
            self.root = Some(std::fs::canonicalize(&self.dest).ok());
        }
        let Some(Some(root)) = self.root.as_ref() else {
            return false;
        };
        let Some(key) = full.parent() else {
            return false;
        };
        if let Some(&hit) = self.seen.get(key) {
            return hit;
        }
        let mut dir = key;
        let verdict = loop {
            match std::fs::canonicalize(dir) {
                Ok(real) => break real.starts_with(root),
                // Not created yet (or unreadable): its parent decides.
                Err(_) => match dir.parent() {
                    Some(parent) if parent != dir => dir = parent,
                    _ => break false,
                },
            }
        };
        self.seen.insert(key.to_owned(), verdict);
        verdict
    }

    /// Drop memoised verdicts. Call after creating a symlink.
    pub fn forget(&mut self) {
        self.seen.clear();
    }
}
