//! Data model: settings, overrides, groups and the persisted configuration.
//!
//! Pure data, no server needed. The JSON shapes are those of the original mod's files
//! (`settings.json`, `default_groups.json`), camelCase keys.

use serde::{Deserialize, Serialize};

use crate::registry::Registry;

/// `mustSneak`: when sneaking is required.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MustSneak {
    /// Sneaking is not needed (default).
    #[default]
    Off,
    /// The player must sneak.
    On,
    /// The player must NOT sneak.
    Inverted,
}

/// All settings with their defaults (see `Default`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub must_sneak: MustSneak,
    /// Cooldown per player in ticks (20).
    pub cooldown: u32,
    /// Ticks between automated breaks (1).
    pub delay: u32,
    /// Most blocks from one source (100).
    pub max_chain: u32,
    pub need_correct_tool: bool,
    /// Chebyshev radius 1..=5 (1).
    pub search_radius: u32,
    /// Only players with `soulshale-veinminer.use` may vein (false).
    pub permission_restricted: bool,
    pub merge_item_drops: bool,
    /// Only checks and notifies the version, never downloads (true).
    pub auto_update: bool,
    #[serde(alias = "decreaseDurability")]
    pub durability_decrease: bool,
    /// Extra mining time by vein size (0.0).
    pub mining_speed_modifier: f64,
    /// Exhaustion added per veinmined block on top of vanilla; vanilla is 0.005 (0.0).
    pub hunger_per_block: f64,
    pub separate_group_mining: bool,
    /// 0 disables the enchantment check (1).
    pub min_enchant_level: u32,
    /// Accepted, a no-op: this plugin sends no telemetry (false).
    pub metrics: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            must_sneak: MustSneak::Off,
            cooldown: 20,
            delay: 1,
            max_chain: 100,
            need_correct_tool: true,
            search_radius: 1,
            permission_restricted: false,
            merge_item_drops: false,
            auto_update: true,
            durability_decrease: true,
            mining_speed_modifier: 0.0,
            hunger_per_block: 0.0,
            separate_group_mining: false,
            min_enchant_level: 1,
            metrics: false,
        }
    }
}

/// The canonical setting keys, in display order. `decreaseDurability` is an accepted alias of
/// `durabilityDecrease` but not listed.
pub const SETTING_KEYS: &[&str] = &[
    "mustSneak",
    "cooldown",
    "delay",
    "maxChain",
    "needCorrectTool",
    "searchRadius",
    "permissionRestricted",
    "mergeItemDrops",
    "autoUpdate",
    "durabilityDecrease",
    "miningSpeedModifier",
    "hungerPerBlock",
    "separateGroupMining",
    "minEnchantLevel",
    "metrics",
];

/// Keys that a group or a client may override (a subset of [`SETTING_KEYS`]; `autoUpdate` and
/// `metrics` are global only).
pub const OVERRIDABLE_KEYS: &[&str] = &[
    "mustSneak",
    "cooldown",
    "delay",
    "maxChain",
    "needCorrectTool",
    "searchRadius",
    "permissionRestricted",
    "mergeItemDrops",
    "durabilityDecrease",
    "miningSpeedModifier",
    "hungerPerBlock",
    "separateGroupMining",
    "minEnchantLevel",
];

/// Why a setting could not be read or set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingError {
    UnknownKey(String),
    /// The key is known but not overridable.
    NotOverridable(String),
    /// The text does not parse or is out of range; carries the key and a short reason.
    BadValue {
        key: String,
        reason: String,
    },
}

/// Normalises a key (accepts aliases and any letter case) to its canonical spelling.
#[must_use]
pub fn canonical_key(key: &str) -> Option<&'static str> {
    // TODO(model.rs): case-insensitive match against SETTING_KEYS plus the `decreaseDurability` alias.
    SETTING_KEYS.iter().copied().find(|k| *k == key)
}

/// Parses `value` for `key` into `settings` (range-checked: `searchRadius` 1..=5, `maxChain` >= 1,
/// `delay` >= 1 ...). Returns the stored value as text.
///
/// # Errors
/// [`SettingError`] on an unknown key or a bad value; `settings` is unchanged then.
pub fn parse_settings_value(
    settings: &mut Settings,
    key: &str,
    value: &str,
) -> Result<String, SettingError> {
    let _ = (settings, value);
    Err(SettingError::UnknownKey(key.to_owned()))
}

/// The current value of `key` as text (`on`/`off` style for booleans, `inverted` for mustSneak).
#[must_use]
pub fn get_setting_text(settings: &Settings, key: &str) -> Option<String> {
    let _ = (settings, key);
    None
}

/// Per-group or per-client overrides: `None` = not overridden.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Overrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub must_sneak: Option<MustSneak>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooldown: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_chain: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub need_correct_tool: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_radius: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_restricted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_item_drops: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", alias = "decreaseDurability")]
    pub durability_decrease: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mining_speed_modifier: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hunger_per_block: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separate_group_mining: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_enchant_level: Option<u32>,
}

impl Overrides {
    /// Whether nothing is overridden.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Sets one override from text (same parsing and ranges as [`parse_settings_value`]).
    ///
    /// # Errors
    /// [`SettingError`].
    pub fn set(&mut self, key: &str, value: &str) -> Result<String, SettingError> {
        let _ = value;
        Err(SettingError::UnknownKey(key.to_owned()))
    }

    /// Removes one override (`unset`). Returns whether it was set.
    ///
    /// # Errors
    /// [`SettingError::UnknownKey`] / [`SettingError::NotOverridable`].
    pub fn unset(&mut self, key: &str) -> Result<bool, SettingError> {
        Err(SettingError::UnknownKey(key.to_owned()))
    }

    /// Writes every `Some` field over `settings`.
    pub fn apply_to(&self, settings: &mut Settings) {
        let _ = settings;
    }

    /// The overridden keys with their values as text, in [`OVERRIDABLE_KEYS`] order.
    #[must_use]
    pub fn entries(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}

/// A group: blocks (ids or `#tags`), optional tools (ids or `#tags`; empty = every tool).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub name: String,
    pub blocks: Vec<String>,
    pub tools: Vec<String>,
    pub overrides: Overrides,
    /// Creation time, unix seconds; the oldest group wins override conflicts. Ties: file order.
    pub created: u64,
}

/// Placeholder text used until the real preview config exists; see [`PreviewConfig`].
pub const DEFAULT_PREVIEW_MAX_BLOCKS: u32 = 64;

/// The runtime configuration persisted in `settings.json` and `default_groups.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub settings: Settings,
    /// Blocks veinmineable with every tool (`/veinminer blocks`), ids or `#tags`.
    pub blocks: Vec<String>,
    /// Kept in `default_groups.json`, not in `settings.json`.
    #[serde(skip)]
    pub groups: Vec<Group>,
    /// Server-wide switch (`/veinminer toggle`); settings are kept while off.
    pub enabled: bool,
    /// Largest enchant-marker level (`/veinminer enchant maxLevel`, 3).
    pub enchant_max_level: u32,
    /// Overrides of the "client" layer (`/veinminer settings client override`).
    pub client_overrides: Overrides,
    /// `client allowClientGroups`.
    pub allow_client_groups: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            blocks: Vec::new(),
            groups: Vec::new(),
            enabled: true,
            enchant_max_level: 3,
            client_overrides: Overrides::default(),
            allow_client_groups: false,
        }
    }
}

impl Config {
    /// `settings.json` content.
    #[must_use]
    pub fn settings_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// `default_groups.json` content (`{"groups":[...]}`).
    #[must_use]
    pub fn groups_json(&self) -> String {
        serde_json::to_string_pretty(&GroupsFile {
            groups: self.groups.clone(),
        })
        .unwrap_or_default()
    }

    /// Reads `settings.json` text (groups untouched).
    ///
    /// # Errors
    /// The parse error text.
    pub fn from_settings_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads `default_groups.json` text.
    ///
    /// # Errors
    /// The parse error text.
    pub fn groups_from_json(text: &str) -> Result<Vec<Group>, String> {
        serde_json::from_str::<GroupsFile>(text)
            .map(|f| f.groups)
            .map_err(|e| e.to_string())
    }

    /// The group named `name` (case-insensitive).
    #[must_use]
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
    }

    /// Checks ids against `registry`, ranges, duplicate group names and empty groups. Returns
    /// human readable warnings, never fails.
    #[must_use]
    pub fn validate(&self, registry: &dyn Registry) -> Vec<String> {
        let _ = registry;
        Vec::new()
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct GroupsFile {
    groups: Vec<Group>,
}

/// Preview options (part of `config.toml`, section `[preview]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewConfig {
    pub enabled: bool,
    /// Update period in ticks.
    pub interval_ticks: u32,
    /// Most blocks highlighted per player.
    pub max_blocks: u32,
    /// Block shown instead of the real one (`send_block_changes`), or empty to use particles.
    pub highlight_block: String,
}

impl Default for PreviewConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_ticks: 5,
            max_blocks: DEFAULT_PREVIEW_MAX_BLOCKS,
            highlight_block: "minecraft:glass".to_owned(),
        }
    }
}

/// Engine budget (section `[engine]` of `config.toml`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    /// Breaks per player per tick (8, clamped to 1..=[`EngineConfig::HARD_CAP`]).
    pub blocks_per_tick: u32,
    /// Breaks per tick over all players (256).
    pub global_blocks_per_tick: u32,
    /// Skip a pass while mspt is above this (40.0).
    pub mspt_brake: f64,
}

impl EngineConfig {
    /// Hard cap of breaks per player per tick.
    pub const HARD_CAP: u32 = 64;
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            blocks_per_tick: 8,
            global_blocks_per_tick: 256,
            mspt_brake: 40.0,
        }
    }
}

/// Enchant marker options (section `[enchant]` of `config.toml`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnchantConfig {
    /// Persistent data key of the marker.
    pub data_key: String,
    /// Add a lore line to marked items.
    pub lore: bool,
}

impl Default for EnchantConfig {
    fn default() -> Self {
        Self {
            data_key: "soulshale_veinminer:level".to_owned(),
            lore: true,
        }
    }
}

/// `config.toml`: plugin-level options. Runtime-changed values live in [`Config`] instead.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    /// `en`, `de` or `auto`.
    pub language: String,
    pub preview: PreviewConfig,
    pub engine: EngineConfig,
    pub enchant: EnchantConfig,
}

/// The default `config.toml` written on first start.
pub const DEFAULT_CONFIG: &str = r#"# soulshale-veinminer plugin config. Groups: default_groups.json. Runtime settings: settings.json.
# This plugin sends no telemetry; the `metrics` setting is accepted and does nothing.
language = "auto"

[engine]
blocks_per_tick = 8
global_blocks_per_tick = 256
mspt_brake = 40.0

[preview]
enabled = true
interval_ticks = 5
max_blocks = 64
highlight_block = "minecraft:glass"

[enchant]
data_key = "soulshale_veinminer:level"
lore = true
"#;

impl PluginConfig {
    /// Parses `config.toml` text.
    ///
    /// # Errors
    /// The parse error text.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Warnings for out-of-range values (the values are clamped by the users of the config).
    #[must_use]
    pub fn validate(&self) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_original() {
        let s = Settings::default();
        assert_eq!(
            (s.cooldown, s.delay, s.max_chain, s.search_radius),
            (20, 1, 100, 1)
        );
        assert!(s.need_correct_tool && s.durability_decrease && s.auto_update);
        assert_eq!(s.min_enchant_level, 1);
    }

    #[test]
    fn settings_json_round_trips() {
        let c = Config::default();
        assert_eq!(Config::from_settings_json(&c.settings_json()).unwrap(), c);
    }

    #[test]
    fn default_config_toml_parses() {
        assert_eq!(
            PluginConfig::parse(DEFAULT_CONFIG).unwrap().engine,
            EngineConfig::default()
        );
    }

    #[test]
    fn every_overridable_key_is_a_setting_key() {
        for k in OVERRIDABLE_KEYS {
            assert!(SETTING_KEYS.contains(k));
        }
    }
}
