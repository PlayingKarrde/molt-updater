//! Windows: uninstall-hive records and `tasklist` output.
//!
//! git-updater `src/platform/win.js` at `e91c02d`.

use std::collections::BTreeMap;

use molt_core::host::Flavor;
use molt_core::inventory::{InventoryRecord, ProcessRecord};

use super::{is_js_line_terminator, is_js_ws, js_trim, split_lines};

/// One uninstall-registry key's values (`DisplayName`, `DisplayVersion`,
/// `UninstallString`, `DisplayIcon`, `InstallLocation`, …), as read by `winreg`.
pub type RegistryValues = BTreeMap<String, String>;

/// A registry `DisplayIcon` value to a plain path, or `None` (git-updater `cleanIconPath`).
///
/// Strips ONE trailing `,<index>` (`"…app.exe",0`, `.exe,-15`), then ONE pair of wrapping
/// quotes. The value is usually the app's own exe, but can be an `.ico` or the uninstaller,
/// so callers take it only when it is a real, non-uninstaller `.exe`.
pub fn windows_clean_icon_path(value: &str) -> Option<String> {
    let mut v = js_trim(value).to_owned();
    // JS `v.replace(/,\s*-?\d+\s*$/, '')`: the first comma whose remainder is an index.
    if let Some(at) = v
        .match_indices(',')
        .map(|(i, _)| i)
        .find(|&i| is_icon_index(&v[i + 1..]))
    {
        v.truncate(at);
    }
    let v = js_trim(&v);
    // JS `v.replace(/^"(.*)"$/, '$1')`: `.` does not cross a line terminator.
    let v = match v.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
        Some(inner) if !inner.chars().any(is_js_line_terminator) => inner,
        _ => v,
    };
    let v = js_trim(v);
    (!v.is_empty()).then(|| v.to_owned())
}

/// JS `/^\s*-?\d+\s*$/`.
fn is_icon_index(s: &str) -> bool {
    let s = s.trim_start_matches(is_js_ws).trim_end_matches(is_js_ws);
    let digits = s.strip_prefix('-').unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// One uninstall key to a record, or `None` when it has no name/version.
///
/// Flavour is `msi` when MsiExec owns `UninstallString`, else `exe`. `path` is the launchable
/// exe from `DisplayIcon` and `location` the `InstallLocation` directory (trailing
/// separators removed); both only when the registry gave them. Values are trimmed first, so
/// a `winreg` read and `reg query` text give the same record.
pub fn windows_uninstall_entry(values: &RegistryValues) -> Option<InventoryRecord> {
    let get = |key: &str| values.get(key).map_or("", |v| js_trim(v));
    let name = get("DisplayName");
    let version = get("DisplayVersion");
    if name.is_empty() || version.is_empty() {
        return None;
    }
    let flavor = if get("UninstallString")
        .to_ascii_lowercase()
        .contains("msiexec")
    {
        Flavor::Msi
    } else {
        Flavor::Exe
    };
    let path = windows_clean_icon_path(get("DisplayIcon")).filter(|icon| {
        let lower = icon.to_ascii_lowercase();
        lower.ends_with(".exe") && !lower.contains("unins")
    });
    let location = Some(get("InstallLocation"))
        .filter(|l| !l.is_empty())
        .map(|l| l.trim_end_matches(['\\', '/']).to_owned());
    Some(InventoryRecord {
        name: name.to_owned(),
        version: version.to_owned(),
        flavor: Some(flavor),
        path,
        location,
    })
}

const VALUE_NAMES: [&str; 5] = [
    "DisplayName",
    "DisplayVersion",
    "UninstallString",
    "DisplayIcon",
    "InstallLocation",
];

/// JS `/^\s+(DisplayName|…)\s+REG_\w+\s+(.*)$/` on one line: the value name and its
/// trimmed data.
fn reg_value_line(line: &str) -> Option<(&'static str, &str)> {
    let rest = line.strip_prefix(is_js_ws)?.trim_start_matches(is_js_ws);
    let key = VALUE_NAMES.iter().find(|k| rest.starts_with(**k))?;
    let rest = &rest[key.len()..];
    let after_key = rest.trim_start_matches(is_js_ws);
    if after_key.len() == rest.len() {
        return None;
    }
    let after_reg = after_key.strip_prefix("REG_")?;
    let type_len = after_reg
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if type_len == 0 {
        return None;
    }
    let after_type = &after_reg[type_len..];
    let value = after_type.trim_start_matches(is_js_ws);
    if value.len() == after_type.len() || value.chars().any(is_js_line_terminator) {
        return None;
    }
    Some((key, js_trim(value)))
}

/// `reg query <hive> /s` text (git-updater's input; kept for fixture parity).
///
/// The three hives are queried separately and their results concatenated, so each hive's
/// text is a separate input. Keys with no name or no version are dropped.
pub fn windows_reg_query(stdout: &str) -> Vec<InventoryRecord> {
    let mut out = Vec::new();
    let mut cur: Option<RegistryValues> = None;
    for line in split_lines(stdout) {
        if line.starts_with("HK") {
            out.extend(cur.take().as_ref().and_then(windows_uninstall_entry));
            cur = Some(RegistryValues::new());
        } else if let Some(cur) = cur.as_mut()
            && let Some((key, value)) = reg_value_line(line)
        {
            cur.insert(key.to_owned(), value.to_owned());
        }
    }
    out.extend(cur.as_ref().and_then(windows_uninstall_entry));
    out
}

/// JS `/^"([^"]+)","([^"]+)"/`: the first two quoted columns.
fn tasklist_columns(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('"')?;
    let name_end = rest.find('"')?;
    let name = &rest[..name_end];
    let rest = rest[name_end + 1..].strip_prefix(",\"")?;
    let pid = &rest[..rest.find('"')?];
    (!name.is_empty() && !pid.is_empty()).then_some((name, pid))
}

/// `tasklist /fo csv /nh`. Only the first two quoted columns are read.
///
/// git-updater keeps the pid as the raw text; `ProcessRecord.pid` is a `u32`, so the text is
/// trimmed and parsed as a decimal number, and a row whose pid is not one is dropped. This
/// is narrower than JS `Number(pid)`, which also accepts hex such as `0x1A`; Molt drops
/// such a row. `tasklist` only ever prints decimal pids, and no fixture has anything else.
pub fn windows_tasklist(stdout: &str) -> Vec<ProcessRecord> {
    split_lines(stdout)
        .filter_map(tasklist_columns)
        .filter_map(|(name, pid)| {
            Some(ProcessRecord {
                name: name.to_owned(),
                pid: js_trim(pid).parse().ok()?,
                started_at: None,
            })
        })
        .collect()
}
