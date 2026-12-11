//! `config.json`: load, save with backup rotation, restore.

use std::fs;
use std::path::PathBuf;

use molt_core::config::{CONFIG_SCHEMA_VERSION, Config, ConfigError, ConfigProblem, validate};
use molt_core::{MoltError, Timestamp};

use crate::fsutil::{
    atomic_write, io_err, is_stamp, now_millis, parse_stamp, read_optional, stamp,
};
use crate::{BACKUPS_KEPT, Store};

/// `Syntax` from a serde error: the position, and the message without serde's own
/// " at line X column Y" suffix.
pub(crate) fn syntax_error(e: &serde_json::Error) -> ConfigError {
    let text = e.to_string();
    let detail = match text.rfind(" at line ") {
        Some(i) => text[..i].to_string(),
        None => text,
    };
    ConfigError {
        at: None,
        problem: ConfigProblem::Syntax {
            line: e.line(),
            column: e.column(),
            detail,
        },
    }
}

/// A `version` newer than this build reads, before anything else about the file is
/// looked at: a newer Molt's file may well not parse as v1, and the user must hear
/// "newer version", not a confusing syntax error.
pub(crate) fn newer_version(text: &str) -> Option<u32> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let found = value.get("version")?.as_u64()?;
    (found > u64::from(CONFIG_SCHEMA_VERSION)).then(|| u32::try_from(found).unwrap_or(u32::MAX))
}

fn newer_version_error(found: u32) -> MoltError {
    MoltError::Config(ConfigError {
        at: None,
        problem: ConfigProblem::NewerVersion {
            found,
            supported: CONFIG_SCHEMA_VERSION,
        },
    })
}

/// Parse and validate a config file's text. Used for the live file and for backups.
pub(crate) fn parse_config(text: &str) -> Result<Config, MoltError> {
    // Syntax first, so a broken file is reported with its line and column (D8).
    let _: serde_json::Value =
        serde_json::from_str(text).map_err(|e| MoltError::Config(syntax_error(&e)))?;
    if let Some(found) = newer_version(text) {
        return Err(newer_version_error(found));
    }
    let config: Config =
        serde_json::from_str(text).map_err(|e| MoltError::Config(syntax_error(&e)))?;
    validate(&config).map_err(MoltError::Config)?;
    Ok(config)
}

fn read_text(path: &std::path::Path) -> Result<Option<String>, MoltError> {
    match read_optional(path)? {
        None => Ok(None),
        Some(bytes) => String::from_utf8(bytes).map(Some).map_err(|e| {
            io_err("read", path)(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }),
    }
}

impl Store {
    /// The config, or `Config::default()` if there is none yet. A newer `version` is
    /// `MoltError::Config { NewerVersion }`: refused, never overwritten. Invalid JSON is
    /// `MoltError::Config { Syntax }` with line and column (D8). A file that parses is
    /// then checked with `molt_core::config::validate`, so a config that comes back from
    /// here is one the engine can use.
    pub fn load_config(&self) -> Result<Config, MoltError> {
        match read_text(&self.paths.config_file)? {
            None => Ok(Config::default()),
            Some(text) => parse_config(&text),
        }
    }

    /// Back up the current file (keeping [`BACKUPS_KEPT`]), then write atomically.
    ///
    /// The config is validated first, and a file on disk with a newer `version` is never
    /// overwritten: a save must not produce a file `load_config` would refuse. Saving
    /// exactly what is already on disk changes nothing and makes no backup.
    pub fn save_config(&self, config: &Config) -> Result<(), MoltError> {
        validate(config).map_err(MoltError::Config)?;
        let mut bytes = serde_json::to_vec_pretty(config).map_err(|e| MoltError::Internal {
            detail: format!("serializing the config: {e}"),
        })?;
        bytes.push(b'\n');

        let file = &self.paths.config_file;
        if let Some(old) = read_optional(file)? {
            if old == bytes {
                return Ok(());
            }
            if let Some(found) = std::str::from_utf8(&old).ok().and_then(newer_version) {
                return Err(newer_version_error(found));
            }
            atomic_write(&self.new_backup_path(), &old)?;
            self.rotate_backups();
        }
        atomic_write(file, &bytes)
    }

    /// Restore last backup (Q14, D8): replace config.json with the newest backup that
    /// parses and validates, keeping the broken file beside it as
    /// `config.broken-{timestamp}.json`. Returns the restored config, or `NoConfigBackup`.
    /// The backup used stays where it is.
    pub fn restore_config_backup(&self, now: Timestamp) -> Result<Config, MoltError> {
        let file = &self.paths.config_file;
        for backup in self.backups().into_iter().rev() {
            let Ok(Some(text)) = read_text(&backup) else {
                continue;
            };
            let Ok(config) = parse_config(&text) else {
                continue;
            };
            if file.exists() {
                // Copy, not rename: until the atomic write below lands, config.json is
                // still there.
                let aside = self.broken_path(now);
                fs::copy(file, &aside).map_err(io_err("keep the broken config", &aside))?;
            }
            atomic_write(file, text.as_bytes())?;
            return Ok(config);
        }
        Err(MoltError::NoConfigBackup)
    }

    /// Backups beside the config file, oldest first. Only names of the exact form
    /// `<config file name>.<stamp>.bak` count; anything else the user keeps there is left
    /// alone.
    pub(crate) fn backups(&self) -> Vec<PathBuf> {
        let dir = self.paths.config_file_dir();
        let Some(name) = self.paths.config_file.file_name() else {
            return Vec::new();
        };
        let prefix = format!("{}.", name.to_string_lossy());
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file_name = entry.file_name().to_string_lossy().into_owned();
                let middle = file_name.strip_prefix(&prefix)?.strip_suffix(".bak")?;
                is_stamp(middle).then(|| (middle.to_string(), entry.path()))
            })
            .collect();
        found.sort();
        found.into_iter().map(|(_, path)| path).collect()
    }

    /// `config.json.<stamp>.bak` for now. The stamp is always later than the newest backup
    /// there is (two saves in one millisecond, or a clock set back), so the names sort in
    /// the order the backups were made and rotation drops the right ones.
    fn new_backup_path(&self) -> PathBuf {
        let name = self.paths.config_file.file_name().unwrap_or_default();
        let newest = self
            .backups()
            .last()
            .and_then(|p| p.file_name())
            .and_then(|n| {
                let n = n.to_string_lossy();
                let stamp = n.strip_suffix(".bak")?.rsplit('.').next()?.to_string();
                parse_stamp(&stamp)
            });
        let millis = newest.map_or(now_millis(), |t| now_millis().max(t + 1));
        let mut file_name = name.to_os_string();
        file_name.push(format!(".{}.bak", stamp(millis)));
        self.paths.config_file.with_file_name(file_name)
    }

    fn rotate_backups(&self) {
        let backups = self.backups();
        let excess = backups.len().saturating_sub(BACKUPS_KEPT);
        for old in &backups[..excess] {
            if let Err(e) = fs::remove_file(old) {
                tracing::warn!("couldn't remove old config backup {}: {e}", old.display());
            }
        }
    }

    /// `config.broken-<stamp>.json` (for `MOLT_CONFIG=my.json`, `my.broken-<stamp>.json`).
    fn broken_path(&self, now: Timestamp) -> PathBuf {
        let name = self
            .paths
            .config_file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
            _ => (name, String::new()),
        };
        let mut millis = now.unix_millis();
        loop {
            let path = self
                .paths
                .config_file
                .with_file_name(format!("{stem}.broken-{}{ext}", stamp(millis)));
            if !path.exists() {
                return path;
            }
            millis += 1;
        }
    }
}
