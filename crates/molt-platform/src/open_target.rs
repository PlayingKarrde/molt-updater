//! What `Platform::open` is willing to hand to the desktop, on every OS (D8-F22, R2 F7).
//!
//! git-updater passed any string to `shell.openExternal` or `xdg-open`, so a crafted release
//! URL or a stored path could start `file:`, `ms-settings:` or `javascript:` handlers. Molt
//! opens release pages, folders and files only: an `http` or `https` address, or a path that
//! exists. The rule is pure so that Windows, Linux and (O4) macOS apply the same one.

use std::path::Path;

/// What `Platform::open` will hand to the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// An `http` or `https` address.
    Url,
    /// A folder or file on disk (the caller checks it exists).
    Path,
    /// Anything else: another URL scheme, or nothing.
    Refused,
}

/// Sort an `open` target. `open` is for release pages, folders and log files, never for
/// `file:`, `ms-settings:`, `javascript:` or whatever else a string could name.
pub fn classify_open_target(target: &str) -> OpenKind {
    if target.trim().is_empty() || target.chars().any(char::is_control) {
        return OpenKind::Refused;
    }
    // A scheme is two or more letters/digits/`+.-` then `:`; one letter is a drive.
    if let Some((scheme, _)) = target.split_once(':')
        && scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            OpenKind::Url
        } else {
            OpenKind::Refused
        };
    }
    OpenKind::Path
}

/// Whether `open` may take `target`: `Err` carries the reason, in words for the error's
/// detail. A path must exist, and one that starts with `-` is refused outright: handed to a
/// program as an argument it would be an option.
pub fn check_open_target(target: &str) -> Result<(), &'static str> {
    match classify_open_target(target) {
        OpenKind::Url => Ok(()),
        OpenKind::Path if target.starts_with('-') => {
            Err("only web addresses, folders and files can be opened")
        }
        OpenKind::Path if Path::new(target).exists() => Ok(()),
        OpenKind::Path => Err("no such file or folder"),
        OpenKind::Refused => Err("only web addresses, folders and files can be opened"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_takes_http_urls_and_paths_only() {
        use OpenKind::*;
        for (target, want) in [
            ("https://github.com/o/r/releases/tag/v1", Url),
            ("HTTP://example.invalid/x", Url),
            ("C:\\Users\\Someone\\AppData\\Roaming\\Molt", Path),
            ("c:/apps/Foo", Path),
            ("\\\\server\\share\\logs", Path),
            ("/home/someone/My Apps", Path),
            ("relative\\dir", Path),
            ("file:///C:/Windows/System32/calc.exe", Refused),
            ("file:///usr/bin/xterm", Refused),
            ("ms-settings:privacy", Refused),
            ("javascript:alert(1)", Refused),
            ("ftp://example.invalid/x", Refused),
            ("", Refused),
            ("   ", Refused),
            ("https://example.invalid/\nx", Refused),
        ] {
            assert_eq!(classify_open_target(target), want, "{target:?}");
        }
    }

    #[test]
    fn a_path_must_exist_and_never_looks_like_an_option() {
        let here = std::env::temp_dir();
        assert_eq!(check_open_target(&here.to_string_lossy()), Ok(()));
        assert_eq!(check_open_target("https://example.invalid/"), Ok(()));
        assert_eq!(
            check_open_target("/definitely/not/a/real/folder"),
            Err("no such file or folder")
        );
        for refused in ["file:///etc/passwd", "--help", "-x", "", "ms-settings:x"] {
            assert_eq!(
                check_open_target(refused),
                Err("only web addresses, folders and files can be opened"),
                "{refused:?}"
            );
        }
    }
}
