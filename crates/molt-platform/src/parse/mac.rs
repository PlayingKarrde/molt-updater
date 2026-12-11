//! macOS: `system_profiler` JSON, `Info.plist`, `ps`, the "is this an installed app" path
//! rule, and the user-facing reasons for a failed disk-image mount.
//!
//! git-updater `src/platform/mac.js` and `src/platform/appfilter.js` at `e91c02d`.

use molt_core::host::Flavor;
use molt_core::inventory::{InventoryRecord, ProcessRecord};

use super::{is_js_line_terminator, is_js_ws, js_trim, posix_basename, split_lines};

/// Provenances updated by a store, not from a GitHub release: Apple's own apps (Software
/// Update) and App Store apps (the App Store). Offering either can only produce a false
/// match, and replacing an App Store bundle destroys its receipt.
pub const STORE_MANAGED: [&str; 3] = ["apple", "apple_sw", "mac_app_store"];

/// Said when a disk image's licence agreement is the known cause of a failed mount.
///
/// The wording is git-updater's, verbatim, because the fixtures pin it.
pub const LICENCE_AGREEMENT: &str = "this disk image requires agreeing to a licence agreement before it can be opened, and git-updater will not agree to one for you \u{2014} open the image yourself, accept the licence, and install the app by hand";

/// Said when a disk image holds an installer package and no application.
///
/// The wording is git-updater's, verbatim, because the fixtures pin it.
pub const PKG_IN_DMG: &str = "this disk image contains an installer package (.pkg) rather than an application, which git-updater cannot install on macOS \u{2014} install it by hand from the disk image";

/// `system_profiler SPApplicationsDataType -json`, limited to `dirs` (macOS Scan).
///
/// Dropped: store-managed provenances, rows with no name or version, and bundles that are
/// not installed applications (Spotlight reports every bundle on disk: build outputs,
/// caches, template stubs; see [`macos_is_installed_app_path`]). Malformed JSON gives no
/// records. git-updater throws on a `SPApplicationsDataType` that is neither a list nor
/// falsy; the signature has no error to carry, so that gives no records too.
pub fn macos_system_profiler(stdout: &str, dirs: &[&str]) -> Vec<InventoryRecord> {
    let Ok(data) = serde_json::from_str::<serde_json::Value>(stdout) else {
        return Vec::new();
    };
    let Some(rows) = data
        .get("SPApplicationsDataType")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let text = |row: &serde_json::Value, key: &str| -> Option<String> {
        row.get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    rows.iter()
        .filter_map(|row| {
            let name = text(row, "_name")?;
            if text(row, "obtained_from").is_some_and(|from| STORE_MANAGED.contains(&from.as_str()))
            {
                return None;
            }
            let version = text(row, "version")?;
            let path = text(row, "path")?;
            macos_is_installed_app_path(&path, dirs).then_some(InventoryRecord {
                name,
                version,
                flavor: Some(Flavor::App),
                path: Some(path),
                location: None,
            })
        })
        .collect()
}

/// An `Info.plist` (XML form) to its short version string.
///
/// `CFBundleShortVersionString`, else `CFBundleVersion`. Found with a pattern, not a plist
/// parser, exactly as git-updater does: key and tag names are case-insensitive, the first
/// occurrence of a key decides (an empty value falls through to the next key, it does not
/// try a later occurrence), and a value that is not a `<string>` does not count. Binary
/// plists never reach this function.
pub fn macos_info_plist_version(xml: &str) -> Option<String> {
    plist_string(xml, "CFBundleShortVersionString").or_else(|| plist_string(xml, "CFBundleVersion"))
}

/// JS `/<key>KEY</key>\s*<string>([^<]*)</string>/i`, first match, trimmed, non-empty.
fn plist_string(xml: &str, key: &str) -> Option<String> {
    // ASCII lower-casing keeps every byte offset, so indices into `lower` index `xml`.
    let lower = xml.to_ascii_lowercase();
    let needle = format!("<key>{}</key>", key.to_ascii_lowercase());
    let mut from = 0;
    while let Some(found) = lower[from..].find(&needle) {
        let after_key = from + found + needle.len();
        let after_ws = lower[after_key..].trim_start_matches(is_js_ws);
        let value_start = lower.len() - after_ws.len();
        if after_ws.starts_with("<string>") {
            let value_start = value_start + "<string>".len();
            if let Some(len) = xml[value_start..].find('<')
                && lower[value_start + len..].starts_with("</string>")
            {
                let value = js_trim(&xml[value_start..value_start + len]);
                return (!value.is_empty()).then(|| value.to_owned());
            }
        }
        from += found + 1;
    }
    None
}

/// JS `/^\s*(\d+)\s+(.+?)\s*$/` on one line: the pid digits and the command.
///
/// Reproduces the pattern's backtracking: a command may be a single whitespace character
/// (`"  13   "` is process `" "`), and `.` never crosses a line terminator.
fn ps_line(line: &str) -> Option<(&str, String)> {
    let s = line.trim_start_matches(is_js_ws);
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let chars: Vec<char> = s[digits..].chars().collect();
    let leading_ws = chars.iter().take_while(|c| is_js_ws(**c)).count();
    let trailing_ws = chars.iter().rev().take_while(|c| is_js_ws(**c)).count();
    let trailing_start = chars.len() - trailing_ws;
    // `\s+` takes as much as it can and gives back one character at a time; the lazy
    // command then ends at the first point where only whitespace is left.
    (1..=leading_ws).rev().find_map(|sep| {
        let end = trailing_start.max(sep + 1);
        let name = chars.get(sep..end)?;
        (!name.iter().any(|c| is_js_line_terminator(*c)))
            .then(|| (&s[..digits], name.iter().collect()))
    })
}

/// `ps -axo pid=,comm=` (macOS and Linux).
///
/// `comm` is the executable path on macOS (`/Applications/Foo.app/Contents/MacOS/Foo`) and
/// the bare name, cut to 15 characters by the kernel, on Linux; the name is its basename
/// either way. git-updater keeps the pid as text; here a pid that does not fit a `u32` drops
/// the row.
pub fn unix_ps(stdout: &str) -> Vec<ProcessRecord> {
    split_lines(stdout)
        .filter_map(ps_line)
        .filter_map(|(pid, command)| {
            Some(ProcessRecord {
                name: posix_basename(&command).to_owned(),
                pid: pid.parse().ok()?,
            })
        })
        .collect()
}

/// Node's `path.posix.dirname`.
fn posix_dirname(p: &str) -> &str {
    if p.is_empty() {
        return ".";
    }
    let bytes = p.as_bytes();
    let has_root = bytes[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None if has_root => "/",
        None => ".",
        Some(1) if has_root => "//",
        Some(end) => &p[..end],
    }
}

/// The components of an absolute POSIX path after `.`, `..` and repeated `/` are resolved.
fn normalized_components(p: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts
}

/// Node's `path.posix.relative(from, to)` for two absolute paths.
fn posix_relative(from: &str, to: &str) -> String {
    let from = normalized_components(from);
    let to = normalized_components(to);
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let ups = std::iter::repeat_n("..", from.len() - common);
    ups.chain(to[common..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// Which `.app` paths count as an installed application (git-updater `isInstalledAppPath`).
///
/// Three structural clauses, no name patterns: the path ends in `.app` (case-insensitive),
/// no component before the last is itself a `.app`, and its directory is one of `dirs` or
/// one folder below one (`/Applications/Utilities`, Setapp's vendor folders). The fourth
/// clause (not Apple's own, has a version) is the caller's.
///
/// `dirs` are absolute POSIX directories, always passed in: git-updater read the home
/// directory of the host. A path or directory that is not absolute is never an installed
/// path (git-updater resolved it against the working directory, which is host state).
pub fn macos_is_installed_app_path(path: &str, dirs: &[&str]) -> bool {
    if path.is_empty() {
        return false;
    }
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let is_app = |s: &str| {
        s.len() >= 4
            && s.is_char_boundary(s.len() - 4)
            && s[s.len() - 4..].eq_ignore_ascii_case(".app")
    };
    let Some((leaf, ancestors)) = parts.split_last() else {
        return false;
    };
    if !is_app(leaf) || ancestors.iter().any(|seg| is_app(seg)) {
        return false;
    }
    let dir = posix_dirname(path);
    dirs.iter().any(|root| {
        if dir == *root {
            return true;
        }
        if !dir.starts_with('/') || !root.starts_with('/') {
            return false;
        }
        let rel = posix_relative(root, dir);
        !rel.is_empty()
            && !rel.starts_with("..")
            && !rel.starts_with('/')
            && !rel.contains(['\\', '/'])
    })
}

/// A finished subprocess, as far as a failure message needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolResult {
    /// `None` when the tool was killed by a signal or timed out.
    pub code: Option<i32>,
    pub timed_out: bool,
    /// What the tool wrote to stderr.
    pub err: String,
}

/// The last meaningful line a tool wrote to stderr, with its own `<tool>:` prefix removed
/// (case-insensitively). Apple's tools put the actual reason there ("Resource temporarily
/// unavailable"); reporting an exit code instead throws it away.
///
/// git-updater built a regular expression from the tool name unescaped; `tool` is matched
/// literally here, and callers only ever pass `ditto` or `hdiutil`.
pub fn macos_stderr_reason(err: &str, tool: &str) -> Option<String> {
    let prefix = format!("{tool}:");
    split_lines(err)
        .map(|line| {
            let n = prefix.len();
            let rest = if line.len() >= n
                && line.is_char_boundary(n)
                && line[..n].eq_ignore_ascii_case(&prefix)
            {
                &line[n..]
            } else {
                line
            };
            js_trim(rest)
        })
        .filter(|line| !line.is_empty())
        .last()
        .map(str::to_owned)
}

/// Why a `hdiutil attach` failed, in words a user can act on.
///
/// Precedence: a timeout, then a known licence agreement, then hdiutil's own words, then
/// its exit code (`n/a` when it has none).
pub fn macos_mount_failure(attach: &ToolResult, has_licence: bool) -> String {
    if attach.timed_out {
        return "mounting the disk image timed out \u{2014} the file may be on slow or failing media".to_owned();
    }
    if has_licence {
        return LICENCE_AGREEMENT.to_owned();
    }
    match macos_stderr_reason(&attach.err, "hdiutil") {
        Some(reason) => format!("could not mount the disk image: {reason}"),
        None => format!(
            "could not mount the disk image (hdiutil exit {})",
            attach
                .code
                .map_or_else(|| "n/a".to_owned(), |c| c.to_string())
        ),
    }
}
