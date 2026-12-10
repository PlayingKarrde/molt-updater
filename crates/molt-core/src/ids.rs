//! App identity: `owner/repo` plus a package type, keyed as `owner/repo#type`.
//!
//! git-updater: `appKey()` / `displayId()` in `src/runner.js`. The same repo can be
//! tracked both as portable and as installer; each is a separate app with its own state.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// How an app is installed. JSON: `"portable"` | `"installer"` (unchanged from git-updater).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppType {
    /// Unpacked into a folder Molt manages (`<category or portableRoot>/<repo>`, or `dir`).
    Portable,
    /// A system installer (MSI/EXE, pkg, deb/rpm), installed where the OS puts it.
    Installer,
}

impl AppType {
    pub const fn as_str(self) -> &'static str {
        match self {
            AppType::Portable => "portable",
            AppType::Installer => "installer",
        }
    }

    /// The other type: what a retype switches to.
    pub const fn other(self) -> AppType {
        match self {
            AppType::Portable => AppType::Installer,
            AppType::Installer => AppType::Portable,
        }
    }
}

impl fmt::Display for AppType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppType {
    type Err = KeyParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "portable" => Ok(AppType::Portable),
            "installer" => Ok(AppType::Installer),
            _ => Err(KeyParseError::BadType(s.to_owned())),
        }
    }
}

/// A GitHub repository, `owner/repo`. Display case is preserved; equality, ordering and
/// hashing ignore ASCII case, as GitHub does (see ARCHITECTURE.md, open question 1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub repo: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, repo: impl Into<String>) -> Self {
        RepoRef {
            owner: owner.into(),
            repo: repo.into(),
        }
    }

    fn folded(&self) -> (String, String) {
        (
            self.owner.to_ascii_lowercase(),
            self.repo.to_ascii_lowercase(),
        )
    }
}

impl PartialEq for RepoRef {
    fn eq(&self, other: &Self) -> bool {
        self.owner.eq_ignore_ascii_case(&other.owner) && self.repo.eq_ignore_ascii_case(&other.repo)
    }
}
impl Eq for RepoRef {}
impl Hash for RepoRef {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.folded().hash(state);
    }
}
impl PartialOrd for RepoRef {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for RepoRef {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.folded().cmp(&other.folded())
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.repo)
    }
}

impl FromStr for RepoRef {
    type Err = KeyParseError;
    /// Parses exactly `owner/repo` (no URL forms; the Add sheet's URL parsing is S16's).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (owner, repo) = s
            .split_once('/')
            .ok_or_else(|| KeyParseError::BadRepo(s.to_owned()))?;
        if owner.is_empty() || repo.is_empty() || repo.contains('/') || s.contains('#') {
            return Err(KeyParseError::BadRepo(s.to_owned()));
        }
        Ok(RepoRef::new(owner, repo))
    }
}

/// The identity of one tracked app: `owner/repo#type`. Serialized as that string, so it
/// can key JSON maps (state, check cache) and appear in events.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppKey {
    pub repo: RepoRef,
    pub app_type: AppType,
}

impl AppKey {
    pub fn new(repo: RepoRef, app_type: AppType) -> Self {
        AppKey { repo, app_type }
    }

    /// The same repo tracked as the other type: what a retype moves an app to.
    pub fn retyped(&self) -> AppKey {
        AppKey::new(self.repo.clone(), self.app_type.other())
    }
}

impl fmt::Display for AppKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo, self.app_type)
    }
}

impl FromStr for AppKey {
    type Err = KeyParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (repo, ty) = s
            .rsplit_once('#')
            .ok_or_else(|| KeyParseError::BadKey(s.to_owned()))?;
        Ok(AppKey::new(repo.parse()?, ty.parse()?))
    }
}

impl Serialize for AppKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for AppKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyParseError {
    #[error("\"{0}\" is not owner/repo")]
    BadRepo(String),
    #[error("\"{0}\" is not owner/repo#type")]
    BadKey(String),
    #[error("type must be \"portable\" or \"installer\", not \"{0}\"")]
    BadType(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_round_trips_and_ignores_case() {
        let k: AppKey = "ShareX/ShareX#portable".parse().unwrap();
        assert_eq!(k.to_string(), "ShareX/ShareX#portable");
        let lower: AppKey = "sharex/sharex#portable".parse().unwrap();
        assert_eq!(k, lower);
        assert_ne!(k, k.retyped());
        assert!("ShareX/ShareX".parse::<AppKey>().is_err());
        assert!("ShareX/ShareX#zip".parse::<AppKey>().is_err());
        assert!("a/b/c#portable".parse::<AppKey>().is_err());
    }
}
