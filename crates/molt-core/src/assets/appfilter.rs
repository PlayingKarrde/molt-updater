//! Which `.app` paths count as an installed macOS application (git-updater
//! `src/platform/appfilter.js`).
//!
//! `system_profiler` reports every bundle anywhere on disk: `node_modules/electron/dist`,
//! build output, cached copies, template stubs. Four structural clauses, no name patterns:
//!
//! 1. the path ends in exactly `.app` (a `TestGUI.app.in` template is not an app);
//! 2. no `.app` component before the last (a helper nested inside another bundle);
//! 3. its directory is an app dir, or one subfolder beneath one;
//! 4. it is not Apple's own, and it has a version (applied by the caller).
//!
//! The path arithmetic is POSIX `path.dirname` / `path.relative`, which is what macOS
//! needs. A relative path (no leading `/`) cannot be placed against an app dir without the
//! process's working directory, which git-updater read implicitly; here it never matches.

/// Where an installed application lives: `/Applications` and the user's `Applications`
/// folder under `home` (git-updater `APP_DIRS`, with the home directory explicit).
pub fn app_dirs(home: &str) -> Vec<String> {
    vec![
        "/Applications".to_owned(),
        format!("{}/Applications", home.trim_end_matches('/')),
    ]
}

fn ends_with_app(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".app")
}

/// Node's `path.posix.dirname`.
fn dirname(p: &str) -> &str {
    let b = p.as_bytes();
    if b.is_empty() {
        return ".";
    }
    let has_root = b[0] == b'/';
    let mut end: Option<usize> = None;
    let mut matched_slash = true;
    for i in (1..b.len()).rev() {
        if b[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => {
            if has_root {
                "/"
            } else {
                "."
            }
        }
        Some(1) if has_root => "//",
        Some(e) => &p[..e],
    }
}

/// An absolute path as its normalized segments (`.` and empty dropped, `..` applied).
fn segments(p: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for s in p.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out
}

/// Node's `path.posix.relative(from, to)` for two absolute paths.
fn relative(from: &str, to: &str) -> String {
    let (f, t) = (segments(from), segments(to));
    let common = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; f.len() - common];
    parts.extend(&t[common..]);
    parts.join("/")
}

/// Whether `app_path` is an installed application under one of `dirs` (git-updater
/// `isInstalledAppPath`). Only POSIX separators count as a path boundary in the directory
/// test, as in git-updater on macOS; the `.app` ancestry test splits on `/` and `\`.
pub fn is_installed_app_path(app_path: &str, dirs: &[&str]) -> bool {
    let p = app_path;
    if p.is_empty() {
        return false;
    }
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let Some((leaf, ancestors)) = parts.split_last() else {
        return false;
    };
    if !ends_with_app(leaf) {
        return false; // clause 1
    }
    if ancestors.iter().any(|seg| ends_with_app(seg)) {
        return false; // clause 2
    }
    // clause 3
    let dir = dirname(p);
    dirs.iter().any(|root| {
        if dir == *root {
            return true;
        }
        if !dir.starts_with('/') || !root.starts_with('/') {
            return false;
        }
        let rel = relative(root, dir);
        !rel.is_empty() && !rel.starts_with("..") && !rel.contains(['/', '\\'])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIRS: [&str; 2] = ["/Applications", "/Users/example/Applications"];

    #[test]
    fn dirname_matches_node() {
        assert_eq!(dirname("/Applications/Docker.app/"), "/Applications");
        assert_eq!(dirname("/Applications//Docker.app"), "/Applications/");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(dirname(""), ".");
    }

    #[test]
    fn clauses() {
        assert!(is_installed_app_path("/Applications/Docker.APP", &DIRS));
        assert!(is_installed_app_path(
            "/Applications/Utilities/Terminal.app",
            &DIRS
        ));
        assert!(!is_installed_app_path(
            "/Applications/Foo.app/Contents/H.app",
            &DIRS
        ));
        assert!(!is_installed_app_path("/Applications/A/B/T.app", &DIRS));
        // Clause 2 on its own: the directory is one level under an app dir, but it is a bundle.
        assert!(!is_installed_app_path(
            "/Applications/Foo.app/Helper.app",
            &DIRS
        ));
        assert!(!is_installed_app_path("/Applications/T.app.in", &DIRS));
        // A folder that merely sits beside a bundle is fine; only a bundle ancestor is not.
        assert!(is_installed_app_path(
            "/Applications/Foo/Helper.app",
            &["/Applications"]
        ));
        // A directory called `..x` is refused by the same prefix test git-updater applies.
        assert!(!is_installed_app_path(
            "/Applications/..x/App.app",
            &["/Applications"]
        ));
        assert!(is_installed_app_path(
            "/Applications/.x/App.app",
            &["/Applications"]
        ));
        assert_eq!(
            app_dirs("/Users/example"),
            ["/Applications", "/Users/example/Applications"]
        );
    }
}
