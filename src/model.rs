//! Data model: settings, overrides, groups and the persisted configuration.
//!
//! Pure data, no server needed. The JSON shapes are those of the original mod's files
//! (`settings.json`, `default_groups.json`), camelCase keys.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::registry::Registry;

/// Largest accepted size of one persisted file (JSON or TOML), in bytes.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

/// Largest accepted value of `miningSpeedModifier` / `hungerPerBlock`.
pub const MAX_FLOAT_SETTING: f64 = 1_000_000.0;

/// Largest `searchRadius`.
pub const MAX_SEARCH_RADIUS: u32 = 5;
/// Largest `delay` between two automated passes (ticks). A huge value would keep a job alive
/// until the player logs out.
pub const MAX_DELAY: u32 = 200;

/// Largest `enchantMaxLevel`.
pub const MAX_ENCHANT_LEVEL: u32 = 255;

/// Most warnings one parse or validation reports (the rest is summarised).
const MAX_WARNINGS: usize = 25;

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
            min_enchant_level: 0,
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

/// Makes user or file text safe for a message: control characters become `?`, long text is cut.
#[must_use]
pub fn clip(text: &str) -> String {
    const MAX: usize = 48;
    let mut out: String = text
        .chars()
        .take(MAX)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(MAX).is_some() {
        out.push_str("...");
    }
    out
}

/// Normalises a key (accepts aliases and any letter case) to its canonical spelling.
#[must_use]
pub fn canonical_key(key: &str) -> Option<&'static str> {
    if key.eq_ignore_ascii_case("decreaseDurability") {
        return Some("durabilityDecrease");
    }
    SETTING_KEYS
        .iter()
        .copied()
        .find(|k| k.eq_ignore_ascii_case(key))
}

/// A typed setting value, the common currency of parsing and printing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Val {
    Sneak(MustSneak),
    Bool(bool),
    Num(u32),
    Float(f64),
}

fn fmt_val(v: Val) -> String {
    match v {
        Val::Sneak(MustSneak::Off) => "off".to_owned(),
        Val::Sneak(MustSneak::On) => "on".to_owned(),
        Val::Sneak(MustSneak::Inverted) => "inverted".to_owned(),
        Val::Bool(true) => "on".to_owned(),
        Val::Bool(false) => "off".to_owned(),
        Val::Num(n) => n.to_string(),
        Val::Float(f) => f.to_string(),
    }
}

fn bad(key: &str, reason: &str) -> SettingError {
    SettingError::BadValue {
        key: key.to_owned(),
        reason: reason.to_owned(),
    }
}

fn parse_val(key: &'static str, text: &str) -> Result<Val, SettingError> {
    let t = text.trim();
    match key {
        "mustSneak" => {
            if t.eq_ignore_ascii_case("on") || t.eq_ignore_ascii_case("true") {
                Ok(Val::Sneak(MustSneak::On))
            } else if t.eq_ignore_ascii_case("off") || t.eq_ignore_ascii_case("false") {
                Ok(Val::Sneak(MustSneak::Off))
            } else if t.eq_ignore_ascii_case("inverted") {
                Ok(Val::Sneak(MustSneak::Inverted))
            } else {
                Err(bad(key, "expected on, off or inverted"))
            }
        }
        "cooldown" | "delay" | "maxChain" | "searchRadius" | "minEnchantLevel" => {
            let digits = t.strip_prefix('-').unwrap_or(t);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad(key, "expected a whole number"));
            }
            if t.starts_with('-') {
                return Err(bad(key, "must not be negative"));
            }
            let n: u32 = t.parse().map_err(|_| bad(key, "number too large"))?;
            match key {
                "delay" | "maxChain" if n < 1 => Err(bad(key, "must be at least 1")),
                "delay" if n > MAX_DELAY => Err(bad(key, "must be at most 200")),
                "searchRadius" if !(1..=MAX_SEARCH_RADIUS).contains(&n) => {
                    Err(bad(key, "must be between 1 and 5"))
                }
                _ => Ok(Val::Num(n)),
            }
        }
        "miningSpeedModifier" | "hungerPerBlock" => {
            if t.is_empty() || !t.is_ascii() {
                return Err(bad(key, "expected a number"));
            }
            let f: f64 = t.parse().map_err(|_| bad(key, "expected a number"))?;
            if !f.is_finite() {
                Err(bad(key, "must be a finite number"))
            } else if f < 0.0 {
                Err(bad(key, "must not be negative"))
            } else if f > MAX_FLOAT_SETTING {
                Err(bad(key, "too large (at most 1000000)"))
            } else {
                // Folds -0 into 0.
                Ok(Val::Float(if f == 0.0 { 0.0 } else { f }))
            }
        }
        _ => {
            if t.eq_ignore_ascii_case("on") || t.eq_ignore_ascii_case("true") {
                Ok(Val::Bool(true))
            } else if t.eq_ignore_ascii_case("off") || t.eq_ignore_ascii_case("false") {
                Ok(Val::Bool(false))
            } else {
                Err(bad(key, "expected on or off"))
            }
        }
    }
}

/// Brings a value into its legal range (used for values that come from files).
fn clamp_val(key: &str, v: Val) -> Val {
    match v {
        Val::Num(n) => match key {
            "delay" => Val::Num(n.clamp(1, MAX_DELAY)),
            "maxChain" => Val::Num(n.max(1)),
            "searchRadius" => Val::Num(n.clamp(1, MAX_SEARCH_RADIUS)),
            _ => v,
        },
        Val::Float(f) => {
            let c = if f.is_finite() && f > 0.0 {
                f.min(MAX_FLOAT_SETTING)
            } else {
                0.0
            };
            Val::Float(c)
        }
        _ => v,
    }
}

/// Whether two values are the same (NaN counts as different from everything).
fn same_val(a: Val, b: Val) -> bool {
    a == b
}

impl Settings {
    fn get(&self, key: &str) -> Option<Val> {
        Some(match key {
            "mustSneak" => Val::Sneak(self.must_sneak),
            "cooldown" => Val::Num(self.cooldown),
            "delay" => Val::Num(self.delay),
            "maxChain" => Val::Num(self.max_chain),
            "needCorrectTool" => Val::Bool(self.need_correct_tool),
            "searchRadius" => Val::Num(self.search_radius),
            "permissionRestricted" => Val::Bool(self.permission_restricted),
            "mergeItemDrops" => Val::Bool(self.merge_item_drops),
            "autoUpdate" => Val::Bool(self.auto_update),
            "durabilityDecrease" => Val::Bool(self.durability_decrease),
            "miningSpeedModifier" => Val::Float(self.mining_speed_modifier),
            "hungerPerBlock" => Val::Float(self.hunger_per_block),
            "separateGroupMining" => Val::Bool(self.separate_group_mining),
            "minEnchantLevel" => Val::Num(self.min_enchant_level),
            "metrics" => Val::Bool(self.metrics),
            _ => return None,
        })
    }

    fn put(&mut self, key: &str, v: Val) {
        match (key, v) {
            ("mustSneak", Val::Sneak(x)) => self.must_sneak = x,
            ("cooldown", Val::Num(n)) => self.cooldown = n,
            ("delay", Val::Num(n)) => self.delay = n,
            ("maxChain", Val::Num(n)) => self.max_chain = n,
            ("needCorrectTool", Val::Bool(b)) => self.need_correct_tool = b,
            ("searchRadius", Val::Num(n)) => self.search_radius = n,
            ("permissionRestricted", Val::Bool(b)) => self.permission_restricted = b,
            ("mergeItemDrops", Val::Bool(b)) => self.merge_item_drops = b,
            ("autoUpdate", Val::Bool(b)) => self.auto_update = b,
            ("durabilityDecrease", Val::Bool(b)) => self.durability_decrease = b,
            ("miningSpeedModifier", Val::Float(f)) => self.mining_speed_modifier = f,
            ("hungerPerBlock", Val::Float(f)) => self.hunger_per_block = f,
            ("separateGroupMining", Val::Bool(b)) => self.separate_group_mining = b,
            ("minEnchantLevel", Val::Num(n)) => self.min_enchant_level = n,
            ("metrics", Val::Bool(b)) => self.metrics = b,
            _ => {}
        }
    }

    /// Clamps every out-of-range value (a hand-edited file may hold any number) and returns one
    /// warning per change.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        for key in SETTING_KEYS {
            let Some(old) = self.get(key) else { continue };
            let new = clamp_val(key, old);
            if !same_val(old, new) {
                warnings.push(format!(
                    "setting `{key}` is out of range ({}), using {}",
                    fmt_val(old),
                    fmt_val(new)
                ));
                self.put(key, new);
            }
        }
        warnings
    }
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
    let canon = canonical_key(key).ok_or_else(|| SettingError::UnknownKey(clip(key)))?;
    let val = parse_val(canon, value)?;
    settings.put(canon, val);
    Ok(fmt_val(val))
}

/// The current value of `key` as text (`on`/`off` style for booleans, `inverted` for mustSneak).
#[must_use]
pub fn get_setting_text(settings: &Settings, key: &str) -> Option<String> {
    settings.get(canonical_key(key)?).map(fmt_val)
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

    fn get(&self, key: &str) -> Option<Val> {
        match key {
            "mustSneak" => self.must_sneak.map(Val::Sneak),
            "cooldown" => self.cooldown.map(Val::Num),
            "delay" => self.delay.map(Val::Num),
            "maxChain" => self.max_chain.map(Val::Num),
            "needCorrectTool" => self.need_correct_tool.map(Val::Bool),
            "searchRadius" => self.search_radius.map(Val::Num),
            "permissionRestricted" => self.permission_restricted.map(Val::Bool),
            "mergeItemDrops" => self.merge_item_drops.map(Val::Bool),
            "durabilityDecrease" => self.durability_decrease.map(Val::Bool),
            "miningSpeedModifier" => self.mining_speed_modifier.map(Val::Float),
            "hungerPerBlock" => self.hunger_per_block.map(Val::Float),
            "separateGroupMining" => self.separate_group_mining.map(Val::Bool),
            "minEnchantLevel" => self.min_enchant_level.map(Val::Num),
            _ => None,
        }
    }

    fn put(&mut self, key: &str, v: Option<Val>) {
        match (key, v) {
            ("mustSneak", None) => self.must_sneak = None,
            ("mustSneak", Some(Val::Sneak(x))) => self.must_sneak = Some(x),
            ("cooldown", None) => self.cooldown = None,
            ("cooldown", Some(Val::Num(n))) => self.cooldown = Some(n),
            ("delay", None) => self.delay = None,
            ("delay", Some(Val::Num(n))) => self.delay = Some(n),
            ("maxChain", None) => self.max_chain = None,
            ("maxChain", Some(Val::Num(n))) => self.max_chain = Some(n),
            ("needCorrectTool", None) => self.need_correct_tool = None,
            ("needCorrectTool", Some(Val::Bool(b))) => self.need_correct_tool = Some(b),
            ("searchRadius", None) => self.search_radius = None,
            ("searchRadius", Some(Val::Num(n))) => self.search_radius = Some(n),
            ("permissionRestricted", None) => self.permission_restricted = None,
            ("permissionRestricted", Some(Val::Bool(b))) => self.permission_restricted = Some(b),
            ("mergeItemDrops", None) => self.merge_item_drops = None,
            ("mergeItemDrops", Some(Val::Bool(b))) => self.merge_item_drops = Some(b),
            ("durabilityDecrease", None) => self.durability_decrease = None,
            ("durabilityDecrease", Some(Val::Bool(b))) => self.durability_decrease = Some(b),
            ("miningSpeedModifier", None) => self.mining_speed_modifier = None,
            ("miningSpeedModifier", Some(Val::Float(f))) => self.mining_speed_modifier = Some(f),
            ("hungerPerBlock", None) => self.hunger_per_block = None,
            ("hungerPerBlock", Some(Val::Float(f))) => self.hunger_per_block = Some(f),
            ("separateGroupMining", None) => self.separate_group_mining = None,
            ("separateGroupMining", Some(Val::Bool(b))) => self.separate_group_mining = Some(b),
            ("minEnchantLevel", None) => self.min_enchant_level = None,
            ("minEnchantLevel", Some(Val::Num(n))) => self.min_enchant_level = Some(n),
            _ => {}
        }
    }

    /// The canonical, overridable key for user text.
    fn overridable(key: &str) -> Result<&'static str, SettingError> {
        let canon = canonical_key(key).ok_or_else(|| SettingError::UnknownKey(clip(key)))?;
        if OVERRIDABLE_KEYS.contains(&canon) {
            Ok(canon)
        } else {
            Err(SettingError::NotOverridable(canon.to_owned()))
        }
    }

    /// Sets one override from text (same parsing and ranges as [`parse_settings_value`]).
    ///
    /// # Errors
    /// [`SettingError`].
    pub fn set(&mut self, key: &str, value: &str) -> Result<String, SettingError> {
        let canon = Self::overridable(key)?;
        let val = parse_val(canon, value)?;
        self.put(canon, Some(val));
        Ok(fmt_val(val))
    }

    /// Removes one override (`unset`). Returns whether it was set.
    ///
    /// # Errors
    /// [`SettingError::UnknownKey`] / [`SettingError::NotOverridable`].
    pub fn unset(&mut self, key: &str) -> Result<bool, SettingError> {
        let canon = Self::overridable(key)?;
        let was = self.get(canon).is_some();
        self.put(canon, None);
        Ok(was)
    }

    /// Writes every `Some` field over `settings`.
    pub fn apply_to(&self, settings: &mut Settings) {
        for key in OVERRIDABLE_KEYS {
            if let Some(v) = self.get(key) {
                settings.put(key, v);
            }
        }
    }

    /// The overridden keys with their values as text, in [`OVERRIDABLE_KEYS`] order.
    #[must_use]
    pub fn entries(&self) -> Vec<(&'static str, String)> {
        OVERRIDABLE_KEYS
            .iter()
            .filter_map(|k| self.get(k).map(|v| (*k, fmt_val(v))))
            .collect()
    }

    /// Clamps out-of-range overrides (file data) and returns one warning per change; `scope`
    /// names the owner in the message.
    pub fn sanitize(&mut self, scope: &str) -> Vec<String> {
        let mut warnings = Vec::new();
        for key in OVERRIDABLE_KEYS {
            let Some(old) = self.get(key) else { continue };
            let new = clamp_val(key, old);
            if !same_val(old, new) {
                warnings.push(format!(
                    "{scope}: override `{key}` is out of range ({}), using {}",
                    fmt_val(old),
                    fmt_val(new)
                ));
                self.put(key, Some(new));
            }
        }
        warnings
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

const GROUP_KEYS: &[&str] = &["name", "blocks", "tools", "overrides", "created"];
const OVERRIDE_KEYS_WITH_ALIAS: &[&str] = &[
    "mustSneak",
    "cooldown",
    "delay",
    "maxChain",
    "needCorrectTool",
    "searchRadius",
    "permissionRestricted",
    "mergeItemDrops",
    "durabilityDecrease",
    "decreaseDurability",
    "miningSpeedModifier",
    "hungerPerBlock",
    "separateGroupMining",
    "minEnchantLevel",
];
const SETTING_KEYS_WITH_ALIAS: &[&str] = &[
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
    "decreaseDurability",
    "miningSpeedModifier",
    "hungerPerBlock",
    "separateGroupMining",
    "minEnchantLevel",
    "metrics",
];
const CONFIG_KEYS: &[&str] = &[
    "settings",
    "blocks",
    "enabled",
    "enchantMaxLevel",
    "clientOverrides",
    "allowClientGroups",
];

/// Warns about every JSON object key not in `known` (the field is ignored by the parser).
fn unknown_json_keys(
    value: Option<&serde_json::Value>,
    known: &[&str],
    scope: &str,
    out: &mut Vec<String>,
) {
    if let Some(serde_json::Value::Object(map)) = value {
        for key in map.keys() {
            if !known.contains(&key.as_str()) {
                out.push(format!("unknown field `{}{}` ignored", scope, clip(key)));
            }
        }
    }
}

/// Keeps the first [`MAX_WARNINGS`] and summarises the rest.
fn cap_warnings(warnings: &mut Vec<String>) {
    if warnings.len() > MAX_WARNINGS {
        let more = warnings.len() - MAX_WARNINGS;
        warnings.truncate(MAX_WARNINGS);
        warnings.push(format!("... and {more} more warnings"));
    }
}

/// Strips a UTF-8 byte order mark and rejects oversized text.
fn prepare_text(text: &str) -> Result<&str, String> {
    if text.len() > MAX_FILE_BYTES {
        return Err(format!("file too large (more than {MAX_FILE_BYTES} bytes)"));
    }
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn parse_json_value(text: &str) -> Result<serde_json::Value, String> {
    let text = prepare_text(text)?;
    serde_json::from_str(text).map_err(|e| e.to_string())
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

    /// Reads `settings.json` text (groups untouched). Tolerant: missing fields take their
    /// defaults, unknown fields and a leading BOM are ignored, out-of-range values are clamped.
    ///
    /// # Errors
    /// The parse error text.
    pub fn from_settings_json(text: &str) -> Result<Self, String> {
        Self::parse_settings_json(text).map(|(config, _)| config)
    }

    /// Like [`Config::from_settings_json`], also returning warnings (unknown fields, clamped
    /// values).
    ///
    /// # Errors
    /// The parse error text, or a note that the file is too large or not an object.
    pub fn parse_settings_json(text: &str) -> Result<(Self, Vec<String>), String> {
        let value = parse_json_value(text)?;
        if !value.is_object() {
            return Err("expected a JSON object".to_owned());
        }
        let mut warnings = Vec::new();
        unknown_json_keys(Some(&value), CONFIG_KEYS, "", &mut warnings);
        unknown_json_keys(
            value.get("settings"),
            SETTING_KEYS_WITH_ALIAS,
            "settings.",
            &mut warnings,
        );
        unknown_json_keys(
            value.get("clientOverrides"),
            OVERRIDE_KEYS_WITH_ALIAS,
            "clientOverrides.",
            &mut warnings,
        );
        let mut config: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        warnings.extend(config.sanitize());
        cap_warnings(&mut warnings);
        Ok((config, warnings))
    }

    /// Reads `default_groups.json` text (an object with `groups`, or a bare array).
    ///
    /// # Errors
    /// The parse error text.
    pub fn groups_from_json(text: &str) -> Result<Vec<Group>, String> {
        Self::parse_groups_json(text).map(|(groups, _)| groups)
    }

    /// Like [`Config::groups_from_json`], also returning warnings.
    ///
    /// # Errors
    /// The parse error text, or a note that the file is too large.
    pub fn parse_groups_json(text: &str) -> Result<(Vec<Group>, Vec<String>), String> {
        let mut value = parse_json_value(text)?;
        let mut warnings = Vec::new();
        if value.is_array() {
            value = serde_json::json!({ "groups": value });
        }
        if !value.is_object() {
            return Err("expected a JSON object".to_owned());
        }
        unknown_json_keys(Some(&value), &["groups"], "", &mut warnings);
        if let Some(serde_json::Value::Array(items)) = value.get("groups") {
            for (i, item) in items.iter().enumerate() {
                let scope = format!("groups[{i}].");
                unknown_json_keys(Some(item), GROUP_KEYS, &scope, &mut warnings);
                unknown_json_keys(
                    item.get("overrides"),
                    OVERRIDE_KEYS_WITH_ALIAS,
                    &format!("{scope}overrides."),
                    &mut warnings,
                );
            }
        }
        let file: GroupsFile = serde_json::from_value(value).map_err(|e| e.to_string())?;
        let mut groups = file.groups;
        for g in &mut groups {
            let scope = format!("group '{}'", clip(&g.name));
            warnings.extend(g.overrides.sanitize(&scope));
        }
        cap_warnings(&mut warnings);
        Ok((groups, warnings))
    }

    /// The group named `name` (case-insensitive).
    #[must_use]
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
    }

    /// Clamps every out-of-range number in place and returns one warning per change.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = self.settings.sanitize();
        warnings.extend(self.client_overrides.sanitize("client"));
        if !(1..=MAX_ENCHANT_LEVEL).contains(&self.enchant_max_level) {
            let new = self.enchant_max_level.clamp(1, MAX_ENCHANT_LEVEL);
            warnings.push(format!(
                "enchantMaxLevel {} is out of range, using {new}",
                self.enchant_max_level
            ));
            self.enchant_max_level = new;
        }
        for g in &mut self.groups {
            let scope = format!("group '{}'", clip(&g.name));
            warnings.extend(g.overrides.sanitize(&scope));
        }
        warnings
    }

    /// Checks ids against `registry`, ranges, duplicate group names and empty groups. Returns
    /// human readable warnings, never fails.
    #[must_use]
    pub fn validate(&self, registry: &dyn Registry) -> Vec<String> {
        let mut warnings = self.clone().sanitize();
        let block_tags: BTreeSet<String> = registry.block_tags().into_iter().collect();
        let item_tags: BTreeSet<String> = registry.item_tags().into_iter().collect();
        check_entries(
            "blocks",
            &self.blocks,
            |id| registry.is_block(id),
            &block_tags,
            "block",
            &mut warnings,
        );
        let mut names: BTreeSet<String> = BTreeSet::new();
        for (i, g) in self.groups.iter().enumerate() {
            let shown = clip(&g.name);
            let scope = format!("group '{shown}'");
            if g.name.trim().is_empty() {
                warnings.push(format!("group #{} has an empty name", i + 1));
            } else if g.name.chars().any(char::is_whitespace) {
                warnings.push(format!(
                    "{scope}: the name contains whitespace and cannot be typed in a command"
                ));
            }
            if !names.insert(g.name.to_ascii_lowercase()) {
                warnings.push(format!("{scope}: duplicate group name"));
            }
            if g.blocks.is_empty() {
                warnings.push(format!("{scope} has no blocks"));
            }
            check_entries(
                &format!("{scope} blocks"),
                &g.blocks,
                |id| registry.is_block(id),
                &block_tags,
                "block",
                &mut warnings,
            );
            check_entries(
                &format!("{scope} tools"),
                &g.tools,
                |id| registry.is_item(id),
                &item_tags,
                "item",
                &mut warnings,
            );
        }
        cap_warnings(&mut warnings);
        warnings
    }
}

fn check_entries(
    scope: &str,
    entries: &[String],
    known: impl Fn(&str) -> bool,
    tags: &BTreeSet<String>,
    kind: &str,
    warnings: &mut Vec<String>,
) {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for entry in entries {
        if entry.trim().is_empty() || entry == "#" {
            warnings.push(format!("{scope}: empty entry"));
        } else if !seen.insert(entry) {
            warnings.push(format!("{scope}: duplicate entry `{}`", clip(entry)));
        } else if let Some(tag) = entry.strip_prefix('#') {
            if !tags.contains(tag) {
                warnings.push(format!("{scope}: unknown {kind} tag `{}`", clip(entry)));
            }
        } else if !known(entry) {
            warnings.push(format!("{scope}: unknown {kind} `{}`", clip(entry)));
        }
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    /// `en`, `de` or `auto`.
    pub language: String,
    pub preview: PreviewConfig,
    pub engine: EngineConfig,
    pub enchant: EnchantConfig,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            language: "auto".to_owned(),
            preview: PreviewConfig::default(),
            engine: EngineConfig::default(),
            enchant: EnchantConfig::default(),
        }
    }
}

/// The default `config.toml` written on first start.
pub const DEFAULT_CONFIG: &str = r#"# soulshale-veinminer plugin config.
# Groups live in default_groups.json, runtime settings (changed by /veinminer commands) in
# settings.json. This file only holds plugin-level options; invalid values are clamped and
# reported in the log at startup.
#
# This plugin sends no telemetry; the `metrics` setting is accepted and does nothing.

# Message language: "en", "de" or "auto" (follow each player's client language).
language = "auto"

# Work budget of the veinmining engine. Large veins are broken over several ticks.
[engine]
# Blocks one player breaks per tick (1 to 64).
blocks_per_tick = 8
# Blocks broken per tick over all players together (1 to 4096).
global_blocks_per_tick = 256
# A tick pass is skipped while the server's average tick time (ms) is above this (1 to 1000).
mspt_brake = 40.0

# The mining preview shows which blocks a veinmine would break.
[preview]
# Master switch of the preview (players can still toggle it for themselves).
enabled = true
# Update period in ticks (1 to 200).
interval_ticks = 5
# Most blocks highlighted per player (1 to 1024).
max_blocks = 64
# Block shown in place of the real block, or "" to use particles instead.
highlight_block = "minecraft:glass"

# The enchantment-like marker on tools (/veinminer enchant ...).
[enchant]
# Persistent data key that stores the marker level on the item (namespace:path).
data_key = "soulshale_veinminer:level"
# Add a lore line such as "Veinminer II" to marked items.
lore = true
"#;

const PLUGIN_KEYS: &[&str] = &["language", "engine", "preview", "enchant", "metrics"];
const ENGINE_KEYS: &[&str] = &["blocks_per_tick", "global_blocks_per_tick", "mspt_brake"];
const PREVIEW_KEYS: &[&str] = &["enabled", "interval_ticks", "max_blocks", "highlight_block"];
const ENCHANT_KEYS: &[&str] = &["data_key", "lore"];

fn unknown_toml_keys(
    value: Option<&toml::Value>,
    known: &[&str],
    scope: &str,
    out: &mut Vec<String>,
) {
    if let Some(toml::Value::Table(map)) = value {
        for key in map.keys() {
            if !known.contains(&key.as_str()) {
                out.push(format!("unknown key `{scope}{}` ignored", clip(key)));
            }
        }
    }
}

fn clamp_field(name: &str, v: &mut u32, lo: u32, hi: u32, warnings: &mut Vec<String>) {
    let new = (*v).clamp(lo, hi);
    if new != *v {
        warnings.push(format!(
            "{name} = {v} is out of range ({lo}..={hi}), using {new}"
        ));
        *v = new;
    }
}

/// Whether `s` looks like `namespace:path` of lowercase id characters.
fn is_id_shape(s: &str) -> bool {
    let Some((ns, path)) = s.split_once(':') else {
        return false;
    };
    let ok = |part: &str, extra: &str| {
        !part.is_empty()
            && part.chars().all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || "_-.".contains(c)
                    || extra.contains(c)
            })
    };
    ok(ns, "") && ok(path, "/")
}

impl PluginConfig {
    /// Parses `config.toml` text (a leading BOM is ignored; values are not clamped, see
    /// [`PluginConfig::normalize`]).
    ///
    /// # Errors
    /// The parse error text.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = prepare_text(text)?;
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Like [`PluginConfig::parse`], but also warns about unknown keys and returns the config
    /// already normalized (see [`PluginConfig::normalize`]).
    ///
    /// # Errors
    /// The parse error text.
    pub fn parse_checked(text: &str) -> Result<(Self, Vec<String>), String> {
        let text = prepare_text(text)?;
        let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut warnings = Vec::new();
        let root = toml::Value::Table(table.clone());
        unknown_toml_keys(Some(&root), PLUGIN_KEYS, "", &mut warnings);
        unknown_toml_keys(table.get("engine"), ENGINE_KEYS, "engine.", &mut warnings);
        unknown_toml_keys(
            table.get("preview"),
            PREVIEW_KEYS,
            "preview.",
            &mut warnings,
        );
        unknown_toml_keys(
            table.get("enchant"),
            ENCHANT_KEYS,
            "enchant.",
            &mut warnings,
        );
        let mut config: Self = table.try_into().map_err(|e| e.to_string())?;
        warnings.extend(config.normalize());
        cap_warnings(&mut warnings);
        Ok((config, warnings))
    }

    /// Clamps every out-of-range value in place and returns one warning per change.
    pub fn normalize(&mut self) -> Vec<String> {
        let mut w = Vec::new();
        let lang = self.language.trim().to_ascii_lowercase();
        if matches!(lang.as_str(), "en" | "de" | "auto") {
            self.language = lang;
        } else {
            w.push(format!(
                "language `{}` is not en, de or auto, using auto",
                clip(&self.language)
            ));
            self.language = "auto".to_owned();
        }
        clamp_field(
            "engine.blocks_per_tick",
            &mut self.engine.blocks_per_tick,
            1,
            EngineConfig::HARD_CAP,
            &mut w,
        );
        clamp_field(
            "engine.global_blocks_per_tick",
            &mut self.engine.global_blocks_per_tick,
            1,
            4096,
            &mut w,
        );
        let brake = self.engine.mspt_brake;
        if !brake.is_finite() || brake <= 0.0 {
            w.push("engine.mspt_brake must be a positive number, using 40".to_owned());
            self.engine.mspt_brake = EngineConfig::default().mspt_brake;
        } else if !(1.0..=1000.0).contains(&brake) {
            let new = brake.clamp(1.0, 1000.0);
            w.push(format!(
                "engine.mspt_brake = {brake} is out of range (1..=1000), using {new}"
            ));
            self.engine.mspt_brake = new;
        }
        clamp_field(
            "preview.interval_ticks",
            &mut self.preview.interval_ticks,
            1,
            200,
            &mut w,
        );
        clamp_field(
            "preview.max_blocks",
            &mut self.preview.max_blocks,
            1,
            1024,
            &mut w,
        );
        let hb = &self.preview.highlight_block;
        if !hb.is_empty() && !is_id_shape(hb) {
            w.push(format!(
                "preview.highlight_block `{}` is not a block id, using minecraft:glass",
                clip(hb)
            ));
            self.preview.highlight_block = PreviewConfig::default().highlight_block;
        }
        if !is_id_shape(&self.enchant.data_key) {
            w.push(format!(
                "enchant.data_key `{}` is not a namespaced key, using the default",
                clip(&self.enchant.data_key)
            ));
            self.enchant.data_key = EnchantConfig::default().data_key;
        }
        w
    }

    /// Warnings for out-of-range values (the values are clamped by the users of the config).
    #[must_use]
    pub fn validate(&self) -> Vec<String> {
        self.clone().normalize()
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
        assert_eq!(s.min_enchant_level, 0);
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

#[cfg(test)]
#[path = "model_tests.rs"]
mod more_tests;
