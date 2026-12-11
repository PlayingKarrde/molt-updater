//! The uninstall hives, read with `winreg` and handed to the Phase 1 parser.
//!
//! git-updater queried three subtrees with `reg query <hive> /s` and parsed the text. The
//! subtrees, the recursion and what a value looks like are the same here, so the records are
//! the ones `reg query` plus `windows_reg_query` produce; the test in `platform.rs` checks
//! that on a real machine.

use std::fmt::Write as _;

/// `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`.
pub(crate) const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
/// The 32-bit programs' view of the same, `HKLM\SOFTWARE\WOW6432Node\…`.
pub(crate) const UNINSTALL_WOW6432: &str =
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_DWORD: u32 = 4;
const REG_MULTI_SZ: u32 = 7;
const REG_QWORD: u32 = 11;

/// A registry value as `reg query` prints it after the type name, which is what the
/// git-updater parser read: strings as text (up to the first NUL), numbers as `0x` and
/// lower-case hex, `REG_MULTI_SZ` with `\0` between the strings, anything else as upper-case
/// hex bytes.
pub(crate) fn display_value(reg_type: u32, bytes: &[u8]) -> String {
    let utf16 = |b: &[u8]| -> Vec<u16> {
        b.as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    };
    match reg_type {
        REG_SZ | REG_EXPAND_SZ => {
            let units = utf16(bytes);
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            String::from_utf16_lossy(&units[..end])
        }
        REG_MULTI_SZ => {
            let units = utf16(bytes);
            let mut parts: Vec<String> = units
                .split(|&u| u == 0)
                .map(String::from_utf16_lossy)
                .collect();
            // The list ends with an empty string, and a terminator after it.
            while parts.last().is_some_and(String::is_empty) {
                parts.pop();
            }
            parts.join("\\0")
        }
        REG_DWORD if bytes.len() == 4 => {
            format!(
                "0x{:x}",
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            )
        }
        REG_QWORD if bytes.len() == 8 => {
            let mut b = [0u8; 8];
            b.copy_from_slice(bytes);
            format!("0x{:x}", u64::from_le_bytes(b))
        }
        _ => bytes.iter().fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02X}");
            out
        }),
    }
}

/// The five values the parser reads.
pub(crate) const WANTED: [&str; 5] = [
    "DisplayName",
    "DisplayVersion",
    "UninstallString",
    "DisplayIcon",
    "InstallLocation",
];

/// How deep `reg query /s` is followed. Real uninstall keys nest one or two levels; this only
/// stops a key that links back to itself.
pub(crate) const MAX_DEPTH: usize = 16;

#[cfg(windows)]
pub(crate) use imp::read_inventory;

#[cfg(windows)]
mod imp {
    use molt_core::inventory::InventoryRecord;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};

    use super::{MAX_DEPTH, UNINSTALL, UNINSTALL_WOW6432, WANTED, display_value};
    use crate::parse::{RegistryValues, windows_uninstall_entry};

    /// Every installed program, from `HKLM`, `HKLM\…\WOW6432Node` and `HKCU`, in that order.
    ///
    /// The three paths are opened in the 64-bit view whatever the build's own bitness, which
    /// is what `reg query` of those literal paths gives from a 64-bit shell; a 32-bit build
    /// would otherwise see the 32-bit view under the first path and nothing sensible under
    /// the second. A hive that is missing or unreadable adds nothing.
    pub(crate) fn read_inventory() -> Vec<InventoryRecord> {
        let mut out = Vec::new();
        for (root, path) in [
            (HKEY_LOCAL_MACHINE, UNINSTALL),
            (HKEY_LOCAL_MACHINE, UNINSTALL_WOW6432),
            (HKEY_CURRENT_USER, UNINSTALL),
        ] {
            if let Ok(key) =
                RegKey::predef(root).open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
            {
                visit(&key, 0, &mut out);
            }
        }
        out
    }

    /// One key's own values, then each subkey in turn: the order `reg query /s` prints.
    fn visit(key: &RegKey, depth: usize, out: &mut Vec<InventoryRecord>) {
        let mut values = RegistryValues::new();
        for (name, value) in key.enum_values().flatten() {
            // `reg query` prints the stored name and the parser matches it exactly.
            if WANTED.contains(&name.as_str()) {
                values.insert(name, display_value(value.vtype as u32, &value.bytes));
            }
        }
        out.extend(windows_uninstall_entry(&values));
        if depth >= MAX_DEPTH {
            return;
        }
        for name in key.enum_keys().flatten() {
            if let Ok(sub) = key.open_subkey_with_flags(&name, KEY_READ | KEY_WOW64_64KEY) {
                visit(&sub, depth + 1, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn strings_stop_at_the_first_nul() {
        let mut bytes = wide("Example App");
        bytes.extend([0, 0]);
        assert_eq!(display_value(REG_SZ, &bytes), "Example App");
        assert_eq!(
            display_value(REG_EXPAND_SZ, &wide("%ProgramFiles%\\X")),
            "%ProgramFiles%\\X"
        );
        let mut two = wide("a");
        two.extend([0, 0]);
        two.extend(wide("b"));
        assert_eq!(display_value(REG_SZ, &two), "a");
        assert_eq!(display_value(REG_SZ, &[]), "");
    }

    #[test]
    fn non_ascii_text_survives() {
        assert_eq!(display_value(REG_SZ, &wide("Café ®")), "Café ®");
    }

    #[test]
    fn numbers_read_as_reg_exe_prints_them() {
        assert_eq!(display_value(REG_DWORD, &1u32.to_le_bytes()), "0x1");
        assert_eq!(
            display_value(REG_DWORD, &0x0001_CCDFu32.to_le_bytes()),
            "0x1ccdf"
        );
        assert_eq!(display_value(REG_DWORD, &0u32.to_le_bytes()), "0x0");
        assert_eq!(
            display_value(REG_QWORD, &0x1_0000_0000u64.to_le_bytes()),
            "0x100000000"
        );
    }

    #[test]
    fn multi_strings_use_backslash_zero() {
        let mut bytes = wide("one");
        bytes.extend([0, 0]);
        bytes.extend(wide("two"));
        bytes.extend([0, 0, 0, 0]);
        assert_eq!(display_value(REG_MULTI_SZ, &bytes), "one\\0two");
    }

    #[test]
    fn everything_else_is_upper_case_hex() {
        assert_eq!(display_value(3, &[0x01, 0xAB, 0x0F]), "01AB0F");
        assert_eq!(display_value(3, &[]), "");
        // A number of the wrong width is not a number.
        assert_eq!(display_value(REG_DWORD, &[1, 2]), "0102");
    }
}
