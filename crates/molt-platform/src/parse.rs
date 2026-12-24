//! Pure parsers: OS tool output (or file contents) in, records out.
//!
//! No IO, so every platform's parsing is tested on every host against F1's fixtures. The
//! `impl Platform` for each OS only produces the input string.
//!
//! Windows reads the uninstall hives with `winreg` (PLAN §5.2), so its parser takes the
//! key's values; the `reg query` text parser is kept for git-updater's fixtures.
//!
//! The parsers are ports of git-updater `src/platform/{win,mac,linux}.js`, quirks
//! included: where a JavaScript regular expression decides the behaviour, the Rust
//! reproduces that regex's reading of the text rather than a tidier one, because the
//! fixtures record what git-updater does. Everything is compiled on every OS.

mod linux;
mod mac;
mod win;

pub use linux::{
    linux_clean_deb_version, linux_desktop_exec, linux_dpkg_query, linux_dpkg_status,
    linux_flatpak, linux_launch_target, linux_parse_exec, linux_pick_launch_path, linux_rpm,
    linux_snap, os_release,
};
pub use mac::{
    LICENCE_AGREEMENT, MountFailure, PKG_IN_DMG, STORE_MANAGED, ToolResult,
    macos_info_plist_identifier, macos_info_plist_version, macos_mount_failure,
    macos_stderr_reason, macos_system_profiler, unix_ps,
};
pub use win::{
    RegistryValues, windows_clean_icon_path, windows_reg_query, windows_tasklist,
    windows_uninstall_entry,
};

/// JavaScript's `\s` (and `String.prototype.trim`) whitespace, which is neither Rust's
/// `char::is_whitespace` (it has U+0085 and lacks U+FEFF) nor ASCII-only.
pub(crate) fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// JavaScript's line terminators, which `.`, `^` and `$` (multiline) care about.
pub(crate) fn is_js_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// JS `text.split(/\r?\n/)`: split on `\n`, dropping one `\r` before it. A lone `\r`
/// stays in the line.
pub(crate) fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// JS `path.posix.basename(p)`.
pub(crate) fn posix_basename(p: &str) -> &str {
    let trimmed = p.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(i) => &trimmed[i + 1..],
        None => trimmed,
    }
}

/// The UTF-16 length JavaScript's `.length` reports, which git-updater's sort
/// tie-breaks use.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}
