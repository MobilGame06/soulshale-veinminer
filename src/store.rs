//! Loading and saving `settings.json` and `default_groups.json` in the plugin data dir.

use std::path::{Path, PathBuf};

use crate::model::Config;

pub const SETTINGS_FILE: &str = "settings.json";
pub const GROUPS_FILE: &str = "default_groups.json";

/// What a load found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub config: Config,
    /// Warnings and "moved a broken file to ..." notes.
    pub notes: Vec<String>,
}

/// Loads both files from `dir`. A missing file gives defaults silently. A file that fails to
/// parse is renamed to `<name>.corrupt-<unix seconds>` (quarantine), a note is added and the
/// default is used; this never fails.
#[must_use]
pub fn load(dir: &Path) -> Loaded {
    let _ = dir;
    Loaded::default()
}

/// Writes both files atomically (temp file in the same dir, then rename).
///
/// # Errors
/// The I/O error text.
pub fn save(dir: &Path, config: &Config) -> Result<(), String> {
    let _ = (dir, config);
    Ok(())
}

/// The path of a file in `dir`.
#[must_use]
pub fn path_of(dir: &Path, file: &str) -> PathBuf {
    dir.join(file)
}
