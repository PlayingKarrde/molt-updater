//! Reading a source: plain `fs::read`, no locks, no temp files, nothing written.

use std::fs;
use std::path::Path;

use molt_core::MoltError;
use serde_json::Value;

use crate::{ImportSource, RawSource};

/// Why a source couldn't be read. [`MoltError::Import`] has one `detail` string, so the
/// copy's two messages (`import.unreadable`, `import.badFile`) need this to be told apart:
///
/// - the settings git-updater was *found* with: `Unreadable` and `NotJson` read
///   "git-updater's settings couldn't be read: {error}", `NotAConfig` reads
///   "That file isn't a git-updater config: {error}";
/// - a file the user *picked*: all three read "That file isn't a git-updater config".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The file can't be opened or read (missing, permissions, not UTF-8).
    #[error("{detail}")]
    Unreadable { detail: String },
    /// It was read, and isn't JSON. `detail` carries the line and column.
    #[error("{detail}")]
    NotJson { detail: String },
    /// It is JSON, and isn't a git-updater config: D8-F11, "no `repos`" is `import.badFile`.
    #[error("{detail}")]
    NotAConfig { detail: String },
}

impl ReadError {
    pub fn detail(&self) -> &str {
        match self {
            ReadError::Unreadable { detail }
            | ReadError::NotJson { detail }
            | ReadError::NotAConfig { detail } => detail,
        }
    }
}

impl From<ReadError> for MoltError {
    fn from(e: ReadError) -> Self {
        MoltError::Import {
            detail: e.detail().to_owned(),
        }
    }
}

/// A whole-file check, the part of git-updater's `validateConfig` that refuses the file
/// rather than one entry: `repos` must be an array, `categories` an array or absent.
/// (Entry-level checks are the mapping's, and skip the entry instead.)
pub fn check_config(config: &Value) -> Result<(), ReadError> {
    let bad = |detail: &str| {
        Err(ReadError::NotAConfig {
            detail: detail.to_owned(),
        })
    };
    let Some(obj) = config.as_object() else {
        return bad("it isn't a JSON object");
    };
    match obj.get("repos") {
        Some(Value::Array(_)) => {}
        None | Some(Value::Null) => return bad("it has no \"repos\" list"),
        Some(_) => return bad("\"repos\" isn't a list"),
    }
    match obj.get("categories") {
        None | Some(Value::Null) | Some(Value::Array(_)) => Ok(()),
        Some(_) => bad("\"categories\" isn't a list"),
    }
}

fn read_text(path: &Path) -> Result<String, ReadError> {
    let bytes = fs::read(path).map_err(|e| ReadError::Unreadable {
        detail: e.to_string(),
    })?;
    let text = String::from_utf8(bytes).map_err(|_| ReadError::Unreadable {
        detail: "it isn't UTF-8 text".to_owned(),
    })?;
    // Editors on Windows add a byte-order mark; git-updater's own JSON.parse would choke
    // on it, but there is no reason for the importer to.
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text))
}

/// [`crate::read_source`] with the typed error.
pub fn read_source_typed(source: &ImportSource) -> Result<RawSource, ReadError> {
    let text = read_text(&source.config_file)?;
    let state_text = source.state_file.as_deref().and_then(|p| read_text(p).ok());
    // The token lives in git-updater's config folder, which is where state.json is too.
    let token_dirs = [
        Some(source.config_file.as_path()),
        source.state_file.as_deref(),
    ];
    let token_file_present = token_dirs
        .into_iter()
        .flatten()
        .filter_map(Path::parent)
        .any(|dir| dir.join("github-token.bin").is_file());
    parse_raw(
        source.clone(),
        &text,
        state_text.as_deref(),
        token_file_present,
    )
}

/// Builds a [`RawSource`] from text already in hand. `state_text` that is absent, isn't
/// JSON or isn't an object is `{}`: git-updater starts fresh on a corrupt `state.json`
/// (`state.load`), and a missing install record only costs the version display.
pub fn parse_raw(
    source: ImportSource,
    config_text: &str,
    state_text: Option<&str>,
    token_file_present: bool,
) -> Result<RawSource, ReadError> {
    let config: Value = serde_json::from_str(config_text).map_err(|e| ReadError::NotJson {
        detail: e.to_string(),
    })?;
    check_config(&config)?;
    let state = state_text
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    Ok(RawSource {
        source,
        config,
        state,
        token_file_present,
    })
}
