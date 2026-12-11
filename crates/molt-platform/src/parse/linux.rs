//! Linux: dpkg, rpm, flatpak and snap inventories, `.desktop` launch entries, and
//! `/etc/os-release`.
//!
//! git-updater `src/platform/linux.js` and `src/detect.js` (`osRelease`) at `e91c02d`.
//! There is no single registry on Linux: an app arrives as a deb, an rpm, a Flatpak or a
//! Snap, each with its own inventory. AppImages register nowhere by design and are tracked
//! as portable apps instead.

use molt_core::host::{Flavor, OsRelease};
use molt_core::inventory::{InventoryRecord, LaunchTarget};

use super::{is_js_line_terminator, is_js_ws, js_len, js_trim, split_lines};

fn record(name: &str, version: &str, flavor: Flavor) -> Option<InventoryRecord> {
    let (name, version) = (js_trim(name), js_trim(version));
    if name.is_empty() || version.is_empty() {
        return None;
    }
    Some(InventoryRecord {
        name: name.to_owned(),
        version: version.to_owned(),
        flavor: Some(flavor),
        path: None,
        location: None,
    })
}

/// A Debian version to the upstream version a GitHub tag would carry.
///
/// Per the Debian policy format `[epoch:]upstream_version[-debian_revision]`:
/// `2:1.2.3-1ubuntu2` is `1.2.3` (epoch and revision are packaging, not upstream),
/// `1.2.3~rc1-1` is `1.2.3-rc1` (`~` is Debian's prerelease marker, `-` is ours), and a
/// native package with no revision is unchanged.
pub fn linux_clean_deb_version(version: &str) -> String {
    // JS `.replace(/^\d+:/, '')`
    let digits = version.bytes().take_while(u8::is_ascii_digit).count();
    let without_epoch = if digits > 0 && version[digits..].starts_with(':') {
        &version[digits + 1..]
    } else {
        version
    };
    // JS `.replace(/-[^-]*$/, '')`: everything after the LAST hyphen, hyphen included.
    let without_revision = match without_epoch.rfind('-') {
        Some(i) => &without_epoch[..i],
        None => without_epoch,
    };
    js_trim(&without_revision.replace('~', "-")).to_owned()
}

/// `dpkg-query -W -f='${db:Status-Abbrev}\t${Package}\t${Version}\n'` (git-updater's input).
///
/// Only fully installed packages count (status `ii`): dpkg also lists packages removed with
/// their configuration retained, and offering to "update" something the user uninstalled is
/// worse than not listing it.
pub fn linux_dpkg_query(stdout: &str) -> Vec<InventoryRecord> {
    split_lines(stdout)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let (status, name, version) = (cols.next()?, cols.next()?, cols.next()?);
            if status.is_empty() || name.is_empty() || version.is_empty() {
                return None;
            }
            if js_trim(status) != "ii" {
                return None;
            }
            record(name, &linux_clean_deb_version(version), Flavor::Deb)
        })
        .collect()
}

/// `/var/lib/dpkg/status` contents (installed packages only).
///
/// The same packages and versions [`linux_dpkg_query`] gives: only `Status: install ok
/// installed` counts (dpkg's `ii`), with the version cleaned the same way. git-updater ran
/// `dpkg-query`; Molt reads the status file (PLAN §5.3), which has no fixtures of its own.
pub fn linux_dpkg_status(text: &str) -> Vec<InventoryRecord> {
    let mut out = Vec::new();
    let (mut package, mut status, mut version) = (None, None, None);
    let mut flush = |package: &mut Option<String>,
                     status: &mut Option<String>,
                     version: &mut Option<String>| {
        let installed = status
            .take()
            .is_some_and(|s| s.split_whitespace().eq(["install", "ok", "installed"]));
        let (package, version) = (package.take(), version.take());
        if let (true, Some(package), Some(version)) = (installed, package, version)
            && let Some(rec) = record(&package, &linux_clean_deb_version(&version), Flavor::Deb)
        {
            out.push(rec);
        }
    };
    for line in split_lines(text) {
        if js_trim(line).is_empty() {
            flush(&mut package, &mut status, &mut version);
        } else if line.starts_with([' ', '\t']) {
            // A continuation of the previous field (a long Description, say).
        } else if let Some((key, value)) = line.split_once(':') {
            let value = Some(js_trim(value).to_owned());
            match key {
                "Package" => package = value,
                "Status" => status = value,
                "Version" => version = value,
                _ => {}
            }
        }
    }
    flush(&mut package, &mut status, &mut version);
    out
}

/// `rpm -qa --qf '%{NAME}\t%{VERSION}\n'`. RPM keeps the release in its own field, so
/// `%{VERSION}` is already the upstream version; `(none)` (gpg-pubkey) is skipped.
pub fn linux_rpm(stdout: &str) -> Vec<InventoryRecord> {
    split_lines(stdout)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let (name, version) = (cols.next()?, cols.next()?);
            if name.is_empty() || version.is_empty() || version == "(none)" {
                return None;
            }
            record(name, version, Flavor::Rpm)
        })
        .collect()
}

/// `flatpak list --app --columns=name,version` (tab separated). Flatpaks with no declared
/// version are skipped: there is nothing to compare a release tag against.
pub fn linux_flatpak(stdout: &str) -> Vec<InventoryRecord> {
    split_lines(stdout)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let (name, version) = (cols.next()?, cols.next()?);
            if name.is_empty() || version.is_empty() {
                return None;
            }
            record(name, version, Flavor::Flatpak)
        })
        .collect()
}

/// `snap list`: a header row, then whitespace-aligned columns
/// (`Name Version Rev Tracking Publisher Notes`).
pub fn linux_snap(stdout: &str) -> Vec<InventoryRecord> {
    split_lines(stdout)
        .filter_map(|line| {
            let cols: Vec<&str> = js_trim(line)
                .split(is_js_ws)
                .filter(|c| !c.is_empty())
                .collect();
            if cols.len() < 2 || cols[0] == "Name" {
                return None;
            }
            // Any prose line splits into columns too: "No snaps are installed yet." would
            // yield a snap named "No" at version "snaps". A version has to contain a digit.
            if !cols[1].bytes().any(|b| b.is_ascii_digit()) {
                return None;
            }
            record(cols[0], cols[1], Flavor::Snap)
        })
        .collect()
}

/// `/etc/os-release` to `ID` + `VERSION_ID`; `None` if either is missing or empty.
///
/// Reads each key the way git-updater's per-key pattern `^KEY=(.*)$` does: a line that
/// starts with `KEY=` (an indented one does not count), the first such line wins, the value
/// is trimmed and loses one leading and one trailing quote of either kind. Only Linux has
/// the file; the caller decides whether to read it.
pub fn os_release(text: &str) -> Option<OsRelease> {
    let get = |key: &str| -> Option<String> {
        let prefix = format!("{key}=");
        let value = text
            .split(is_js_line_terminator)
            .find_map(|line| line.strip_prefix(prefix.as_str()))?;
        let value = js_trim(value);
        let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
        let value = value.strip_suffix(['"', '\'']).unwrap_or(value);
        Some(value.to_owned())
    };
    let id = get("ID").filter(|v| !v.is_empty())?;
    let version_id = get("VERSION_ID").filter(|v| !v.is_empty())?;
    Some(OsRelease { id, version_id })
}

/// The `Exec=` value of a desktop entry to `[program, args...]`, or `None` when nothing is
/// left (git-updater `parseExec`).
///
/// Field codes (`%f %F %u %U %d %D %n %N %i %c %k %v %m`) are the entry's placeholders for
/// files and URLs; launching plain leaves nothing to substitute, so they are removed. A
/// double-quoted argument keeps its spaces and loses one level of backslash escapes.
/// Anything fancier, single quotes included, is not parsed: a launcher should not be
/// running it.
///
/// An unterminated quote is not an error: `"unterminated /opt/x` becomes `unterminate`
/// and `/opt/x`, because the unmatched word is treated as a quoted one and its last
/// character is cut. Reproduced as git-updater does it.
pub fn linux_parse_exec(line: &str) -> Option<Vec<String>> {
    let mut raw = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' && chars.peek().is_some_and(|n| "fFuUdDnNickvm".contains(*n)) {
            chars.next();
            raw.push(' ');
        } else {
            raw.push(c);
        }
    }
    let chars: Vec<char> = js_trim(&raw).chars().collect();
    let mut args = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if is_js_ws(chars[i]) {
            i += 1;
            continue;
        }
        let end = if chars[i] == '"' {
            quoted_end(&chars, i)
        } else {
            None
        }
        .unwrap_or_else(|| {
            chars[i..]
                .iter()
                .position(|c| is_js_ws(*c))
                .map_or(chars.len(), |n| i + n)
        });
        let token = &chars[i..end];
        i = end;
        args.push(if token[0] == '"' {
            unescape(&token[1..token.len().saturating_sub(1).max(1)])
        } else {
            token.iter().collect()
        });
    }
    (!args.is_empty()).then_some(args)
}

/// JS `"(?:\\.|[^"\\])*"` at `start`: the end of a quoted word, or `None`.
fn quoted_end(chars: &[char], start: usize) -> Option<usize> {
    let mut j = start + 1;
    loop {
        match *chars.get(j)? {
            '"' => return Some(j + 1),
            '\\' => {
                // `.` does not cross a line terminator.
                if chars.get(j + 1).is_some_and(|c| !is_js_line_terminator(*c)) {
                    j += 2;
                } else {
                    return None;
                }
            }
            _ => j += 1,
        }
    }
}

/// JS `.replace(/\\(.)/g, '$1')`.
fn unescape(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1).is_some_and(|c| !is_js_line_terminator(*c)) {
            out.push(chars[i + 1]);
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// The program a `.desktop` file starts: the `Exec=` of its `[Desktop Entry]` group (git-updater
/// `readDesktopExec`, minus the file read).
///
/// Only that group counts: an entry can carry action groups further down, each with its own
/// `Exec=`, and those are alternate actions ("New Window"), not the app. Text with no such
/// group is searched whole.
pub fn linux_desktop_exec(text: &str) -> Option<Vec<String>> {
    // JS `txt.split(/^\[/m)`: cut at every `[` that starts a line, dropping the bracket.
    let mut starts = vec![0];
    let mut prev_was_terminator = true;
    let mut cuts = Vec::new();
    for (i, c) in text.char_indices() {
        if c == '[' && prev_was_terminator {
            cuts.push(i);
        }
        prev_was_terminator = is_js_line_terminator(c);
    }
    starts.extend(cuts.iter().map(|i| i + 1));
    let body = starts
        .iter()
        .zip(cuts.iter().copied().chain([text.len()]))
        .map(|(&from, to)| &text[from..to])
        .find(|section| section.starts_with("Desktop Entry]"))
        .unwrap_or(text);
    let value = body
        .split(is_js_line_terminator)
        .find_map(|line| line.strip_prefix("Exec="))?;
    linux_parse_exec(value)
}

/// Which of a package's files to launch: a `.desktop` entry beats a binary; within a kind the
/// name match wins, then the shortest name (git-updater `pickLaunchPath`).
///
/// The entry is preferred over the binary because it is the only thing that carries how the
/// app is meant to start (flags, working directory, wrapper). A package can own several of
/// each (OBS ships `obs`, `obs-ffmpeg-mux` and `obs-nvenc-test`, and only the first is the
/// app), hence the scoring. `files` are absolute paths owned by the package.
pub fn linux_pick_launch_path(files: &[String], name: &str) -> Option<String> {
    let list: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|f| !f.is_empty())
        .collect();
    let base = |f: &str| -> String {
        let leaf = &f[f.rfind('/').map_or(0, |i| i + 1)..];
        leaf.strip_suffix(".desktop").unwrap_or(leaf).to_owned()
    };
    let wanted = name.to_lowercase();
    // A reverse-DNS desktop id ("com.obsproject.Studio") never equals the package name, so
    // match on containment in either direction before falling back to length.
    let score = |f: &str| -> u8 {
        let b = base(f).to_lowercase();
        if b == wanted {
            0
        } else if b.contains(&wanted) || wanted.contains(&b) {
            1
        } else {
            2
        }
    };
    let best = |candidates: Vec<&str>| -> Option<String> {
        // The first of the minimum, which is what a stable sort puts in front.
        candidates
            .into_iter()
            .min_by_key(|f| (score(f), js_len(&base(f))))
            .map(str::to_owned)
    };
    let desktops = list
        .iter()
        .copied()
        .filter(|f| is_desktop_entry(f))
        .collect();
    let bins = list.iter().copied().filter(|f| is_bin(f)).collect();
    best(desktops).or_else(|| best(bins))
}

/// JS `/(^|\/)share\/applications\/[^/]+\.desktop$/`.
fn is_desktop_entry(path: &str) -> bool {
    let Some((dir, file)) = path.rsplit_once('/') else {
        return false;
    };
    file.len() > ".desktop".len()
        && file.ends_with(".desktop")
        && (dir == "share/applications" || dir.ends_with("/share/applications"))
}

/// JS `/(^|\/)s?bin\/[^/]+$/`.
fn is_bin(path: &str) -> bool {
    let Some((dir, file)) = path.rsplit_once('/') else {
        return false;
    };
    !file.is_empty()
        && (dir == "bin" || dir == "sbin" || dir.ends_with("/bin") || dir.ends_with("/sbin"))
}

/// Where a package's program lives, in the shape the Windows registry reader gives: the file
/// to launch and its directory. `None` when the package owns nothing launchable (a library,
/// a font, a `-data` package).
pub fn linux_launch_target(files: &[String], name: &str) -> Option<LaunchTarget> {
    let hit = linux_pick_launch_path(files, name)?;
    let location = hit[..hit.rfind('/')?].to_owned();
    Some(LaunchTarget {
        path: Some(hit),
        location: Some(location),
    })
}
