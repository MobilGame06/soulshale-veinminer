//! Preset groups and the `/veinminer presets` command logic.

use crate::model::{Config, Group};

/// A named preset: a set of groups plus optional setting changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    pub description: &'static str,
    /// Groups to add (existing groups of the same name are kept).
    pub groups: Vec<Group>,
}

/// The shipped presets: `ores` (ores, pickaxes), `logs` (`#minecraft:logs`, axes), `earth` (sand,
/// gravel, dirt and similar, shovels), `crops` (optional, off by default), `all` (the first three).
#[must_use]
pub fn presets() -> Vec<Preset> {
    Vec::new()
}

/// Applies the preset `name` to `config`. Returns the names of the groups added, or an error
/// text for an unknown preset.
///
/// # Errors
/// The unknown preset name.
pub fn apply(config: &mut Config, name: &str) -> Result<Vec<String>, String> {
    let _ = config;
    Err(name.to_owned())
}
