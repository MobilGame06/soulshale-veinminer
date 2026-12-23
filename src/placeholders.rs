//! Placeholders for the `veinminer` namespace (`%veinminer_<params>%`), SDK-free.
//!
//! This module holds the pure part: the mapping from a parameter text to a value over a
//! [`Source`], the parsing and case rules, the formatting of seconds, and the bounded in-memory
//! counters. The glue that registers the namespace with the host and reads the live state lives
//! in `wiring.rs`.
//!
//! Rules: parameters are case-insensitive, an unknown or empty parameter text answers `None`
//! ("not mine": the placeholder stays as written), every value is a short plain text, and
//! nothing here blocks, locks for long or panics. The counters are session counters (in memory,
//! one small record per player, bounded, dropped when the player quits).

use std::collections::HashMap;
use std::sync::Mutex;

use crate::decide::lock;
use crate::model::SETTING_KEYS;

/// The namespace registered with the host.
pub const NAMESPACE: &str = "veinminer";
/// Longest parameter text that is looked at (longer: `None`, no work is done for it).
pub const MAX_PARAMS: usize = 128;
/// Most players the counters keep at once.
pub const MAX_TRACKED: usize = 2048;
/// The prefix of the setting placeholders.
pub const SETTING_PREFIX: &str = "setting_";

/// Every fixed placeholder name (the `setting_<key>` family is counted by [`count`]).
pub const NAMES: &[&str] = &[
    "enabled",
    "status",
    "player_enabled",
    "player_preview",
    "can_use",
    "cooldown_left",
    "cooldown_left_seconds",
    "cooldown_ready",
    "running",
    "tool_level",
    "veined_total",
    "veins_total",
    "last_vein_size",
    "groups",
    "blocks",
    "version",
];

/// How many placeholders exist: the fixed names plus one `setting_<key>` per setting.
#[must_use]
pub fn count() -> usize {
    NAMES.len() + SETTING_KEYS.len()
}

/// What the placeholders read. The live implementation answers from snapshots and atomics; the
/// player methods are only asked when [`Source::has_player`] is true.
pub trait Source {
    /// Server-wide veinmining switch.
    fn enabled(&self) -> bool;
    /// Number of groups.
    fn groups(&self) -> usize;
    /// Number of entries in the global block list.
    fn blocks(&self) -> usize;
    /// Plugin version.
    fn version(&self) -> String;
    /// The effective global value of a setting as `/veinminer settings` shows it. `key` is
    /// already lower case without `_` and `-`; `None` for an unknown key.
    fn setting(&self, key: &str) -> Option<String>;
    /// A player was given.
    fn has_player(&self) -> bool;
    /// The player's own veinmining switch.
    fn player_enabled(&self) -> bool;
    /// The player's own preview switch.
    fn player_preview(&self) -> bool;
    /// Veinmining is open to the player (permission or open mode).
    fn can_use(&self) -> bool;
    /// Ticks until the player's cooldown ends (0 = ready).
    fn cooldown_ticks(&self) -> u64;
    /// A vein job of the player is queued or running.
    fn running(&self) -> bool;
    /// Marker level of the tool veinminer saw last (0 = none).
    fn tool_level(&self) -> u32;
    /// Session counters of the player.
    fn stats(&self) -> PlayerStats;
}

/// `true` / `false` as text.
fn flag(b: bool) -> String {
    if b { "true" } else { "false" }.to_owned()
}

/// Ticks as seconds with one decimal, rounded up (a cooldown shows `0.0` only when it is over).
/// 20 ticks are one second.
#[must_use]
pub fn seconds(ticks: u64) -> String {
    let tenths = ticks.saturating_add(1) / 2;
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// The setting key of `setting_<key>`: ASCII letters and digits only, with `_` and `-` removed so
/// `max_chain` finds `maxChain`. `None` when nothing usable is left.
fn setting_key(rest: &str) -> Option<String> {
    let mut key = String::new();
    for c in rest.chars() {
        match c {
            '_' | '-' => {}
            c if c.is_ascii_alphanumeric() => key.push(c.to_ascii_lowercase()),
            _ => return None,
        }
        if key.len() > 40 {
            return None;
        }
    }
    (!key.is_empty()).then_some(key)
}

/// The value of `%veinminer_<params>%`, or `None` when the parameters are not ours (empty, too
/// long, unknown, or a player placeholder without a player).
#[must_use]
pub fn resolve(params: &str, source: &dyn Source) -> Option<String> {
    if params.is_empty() || params.len() > MAX_PARAMS {
        return None;
    }
    // ASCII only: a look-alike such as the Kelvin sign must not fold into a plain letter.
    let name = params.to_ascii_lowercase();
    if let Some(rest) = name.strip_prefix(SETTING_PREFIX) {
        return source.setting(&setting_key(rest)?);
    }
    match name.as_str() {
        "enabled" => Some(flag(source.enabled())),
        "status" => Some(if source.enabled() { "on" } else { "off" }.to_owned()),
        "groups" => Some(source.groups().to_string()),
        "blocks" => Some(source.blocks().to_string()),
        "version" => Some(source.version()),
        _ if !source.has_player() => None,
        "player_enabled" => Some(flag(source.player_enabled())),
        "player_preview" => Some(flag(source.player_preview())),
        "can_use" => Some(flag(source.can_use())),
        "cooldown_left" => Some(source.cooldown_ticks().to_string()),
        "cooldown_left_seconds" => Some(seconds(source.cooldown_ticks())),
        "cooldown_ready" => Some(flag(source.cooldown_ticks() == 0)),
        "running" => Some(flag(source.running())),
        "tool_level" => Some(source.tool_level().to_string()),
        "veined_total" => Some(source.stats().veined_total.to_string()),
        "veins_total" => Some(source.stats().veins_total.to_string()),
        "last_vein_size" => Some(source.stats().last_vein_size.to_string()),
        _ => None,
    }
}

/// Session counters of one player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerStats {
    /// Blocks the engine broke for the player's veins.
    pub veined_total: u64,
    /// Veins that broke at least one block.
    pub veins_total: u64,
    /// Blocks the engine broke in the last such vein (the first, vanilla block not counted).
    pub last_vein_size: u64,
    /// Marker level of the tool seen last.
    pub tool_level: u32,
}

/// The counters of every online player: in memory, bounded by [`MAX_TRACKED`].
#[derive(Debug, Default)]
pub struct Stats {
    map: Mutex<HashMap<u128, PlayerStats>>,
}

impl Stats {
    fn with<R>(
        &self,
        player: u128,
        create: bool,
        f: impl FnOnce(&mut PlayerStats) -> R,
    ) -> Option<R> {
        let mut map = lock(&self.map);
        if !map.contains_key(&player) {
            if !create {
                return None;
            }
            if map.len() >= MAX_TRACKED {
                // Full: forget an arbitrary other player rather than grow.
                if let Some(victim) = map.keys().next().copied() {
                    map.remove(&victim);
                }
            }
            map.insert(player, PlayerStats::default());
        }
        map.get_mut(&player).map(f)
    }

    /// Adds blocks the engine broke in one pass.
    pub fn add_blocks(&self, player: u128, n: u32) {
        if n > 0 {
            self.with(player, true, |s| {
                s.veined_total = s.veined_total.saturating_add(u64::from(n));
            });
        }
    }

    /// A vein job ended after breaking `broken` blocks: counts it when it broke any.
    pub fn finish_vein(&self, player: u128, broken: u32) {
        if broken > 0 {
            self.with(player, true, |s| {
                s.veins_total = s.veins_total.saturating_add(1);
                s.last_vein_size = u64::from(broken);
            });
        }
    }

    /// Remembers the marker level of the player's tool (a level of 0 creates no record).
    pub fn set_tool_level(&self, player: u128, level: u32) {
        self.with(player, level > 0, |s| s.tool_level = level);
    }

    /// The counters of a player (zeros when unknown).
    #[must_use]
    pub fn get(&self, player: u128) -> PlayerStats {
        lock(&self.map).get(&player).copied().unwrap_or_default()
    }

    /// Drops a player (quit).
    pub fn forget(&self, player: u128) {
        lock(&self.map).remove(&player);
    }

    /// Players tracked.
    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.map).len()
    }

    /// Nobody is tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::Cooldowns;
    use crate::model::{Settings, get_setting_text};

    struct Fake {
        player: bool,
        enabled: bool,
        cooldown: u64,
        stats: PlayerStats,
        settings: Settings,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                player: true,
                enabled: true,
                cooldown: 0,
                stats: PlayerStats::default(),
                settings: Settings::default(),
            }
        }
    }

    impl Source for Fake {
        fn enabled(&self) -> bool {
            self.enabled
        }
        fn groups(&self) -> usize {
            3
        }
        fn blocks(&self) -> usize {
            7
        }
        fn version(&self) -> String {
            "9.9.9".into()
        }
        fn setting(&self, key: &str) -> Option<String> {
            get_setting_text(&self.settings, key)
        }
        fn has_player(&self) -> bool {
            self.player
        }
        fn player_enabled(&self) -> bool {
            true
        }
        fn player_preview(&self) -> bool {
            false
        }
        fn can_use(&self) -> bool {
            true
        }
        fn cooldown_ticks(&self) -> u64 {
            self.cooldown
        }
        fn running(&self) -> bool {
            true
        }
        fn tool_level(&self) -> u32 {
            2
        }
        fn stats(&self) -> PlayerStats {
            self.stats
        }
    }

    fn get(params: &str) -> Option<String> {
        resolve(params, &Fake::default())
    }

    fn get_with(params: &str, f: &Fake) -> Option<String> {
        resolve(params, f)
    }

    #[test]
    fn enabled_and_status() {
        assert_eq!(get("enabled").as_deref(), Some("true"));
        assert_eq!(get("status").as_deref(), Some("on"));
        let off = Fake {
            enabled: false,
            ..Fake::default()
        };
        assert_eq!(get_with("enabled", &off).as_deref(), Some("false"));
        assert_eq!(get_with("status", &off).as_deref(), Some("off"));
    }

    #[test]
    fn server_values_need_no_player() {
        let nobody = Fake {
            player: false,
            ..Fake::default()
        };
        assert_eq!(get_with("enabled", &nobody).as_deref(), Some("true"));
        assert_eq!(get_with("status", &nobody).as_deref(), Some("on"));
        assert_eq!(get_with("groups", &nobody).as_deref(), Some("3"));
        assert_eq!(get_with("blocks", &nobody).as_deref(), Some("7"));
        assert_eq!(get_with("version", &nobody).as_deref(), Some("9.9.9"));
        assert!(get_with("setting_maxChain", &nobody).is_some());
    }

    #[test]
    fn player_values_without_a_player_are_none() {
        let nobody = Fake {
            player: false,
            ..Fake::default()
        };
        for name in [
            "player_enabled",
            "player_preview",
            "can_use",
            "cooldown_left",
            "cooldown_left_seconds",
            "cooldown_ready",
            "running",
            "tool_level",
            "veined_total",
            "veins_total",
            "last_vein_size",
        ] {
            assert_eq!(get_with(name, &nobody), None, "{name}");
        }
    }

    #[test]
    fn player_flags() {
        assert_eq!(get("player_enabled").as_deref(), Some("true"));
        assert_eq!(get("player_preview").as_deref(), Some("false"));
        assert_eq!(get("can_use").as_deref(), Some("true"));
        assert_eq!(get("running").as_deref(), Some("true"));
        assert_eq!(get("tool_level").as_deref(), Some("2"));
    }

    #[test]
    fn cooldown_values() {
        let ready = Fake::default();
        assert_eq!(get_with("cooldown_left", &ready).as_deref(), Some("0"));
        assert_eq!(
            get_with("cooldown_left_seconds", &ready).as_deref(),
            Some("0.0")
        );
        assert_eq!(get_with("cooldown_ready", &ready).as_deref(), Some("true"));
        let busy = Fake {
            cooldown: 45,
            ..Fake::default()
        };
        assert_eq!(get_with("cooldown_left", &busy).as_deref(), Some("45"));
        assert_eq!(
            get_with("cooldown_left_seconds", &busy).as_deref(),
            Some("2.3")
        );
        assert_eq!(get_with("cooldown_ready", &busy).as_deref(), Some("false"));
    }

    #[test]
    fn counters_are_passed_through() {
        let f = Fake {
            stats: PlayerStats {
                veined_total: 120,
                veins_total: 6,
                last_vein_size: 17,
                tool_level: 0,
            },
            ..Fake::default()
        };
        assert_eq!(get_with("veined_total", &f).as_deref(), Some("120"));
        assert_eq!(get_with("veins_total", &f).as_deref(), Some("6"));
        assert_eq!(get_with("last_vein_size", &f).as_deref(), Some("17"));
    }

    #[test]
    fn counters_at_the_top_of_the_range() {
        let f = Fake {
            stats: PlayerStats {
                veined_total: u64::MAX,
                ..PlayerStats::default()
            },
            ..Fake::default()
        };
        assert_eq!(
            get_with("veined_total", &f).as_deref(),
            Some("18446744073709551615")
        );
    }

    #[test]
    fn params_are_case_insensitive() {
        assert_eq!(get("ENABLED").as_deref(), Some("true"));
        assert_eq!(get("Status").as_deref(), Some("on"));
        assert_eq!(get("Player_Enabled").as_deref(), Some("true"));
        assert_eq!(get("COOLDOWN_LEFT_SECONDS").as_deref(), Some("0.0"));
        assert_eq!(get("SETTING_MAXCHAIN"), get("setting_maxchain"));
    }

    #[test]
    fn empty_and_unknown_params_are_none() {
        assert_eq!(get(""), None);
        assert_eq!(get("nope"), None);
        assert_eq!(get("enabled_"), None);
        assert_eq!(get("_enabled"), None);
        assert_eq!(get("enabled "), None);
        assert_eq!(get(" enabled"), None);
        assert_eq!(get("enabled_extra"), None);
        assert_eq!(get("player"), None);
        assert_eq!(get("cooldown"), None);
        assert_eq!(get("setting"), None);
        assert_eq!(get("setting_"), None);
        assert_eq!(get("setting_nonsense"), None);
    }

    #[test]
    fn unicode_params_are_none_and_do_not_panic() {
        for p in [
            "größe",
            "enäbled",
            "日本語",
            "💎",
            "ſtatus",
            "İ",
            "setting_ä",
            "setting_💎",
        ] {
            assert_eq!(get(p), None, "{p}");
        }
    }

    #[test]
    fn a_long_param_is_none() {
        assert_eq!(get(&"a".repeat(300)), None);
        assert_eq!(get(&"enabled".repeat(60)), None);
        assert_eq!(get(&format!("setting_{}", "x".repeat(300))), None);
        assert_eq!(get(&"日".repeat(300)), None);
    }

    #[test]
    fn the_length_limit_is_exact() {
        assert_eq!(get(&"a".repeat(MAX_PARAMS)), None);
        assert_eq!(get(&"a".repeat(MAX_PARAMS + 1)), None);
        let key = format!("setting_{}", "x".repeat(MAX_PARAMS - SETTING_PREFIX.len()));
        assert_eq!(key.len(), MAX_PARAMS);
        assert_eq!(get(&key), None);
    }

    #[test]
    fn every_fixed_name_resolves_with_a_player() {
        for name in NAMES {
            assert!(get(name).is_some(), "{name}");
        }
    }

    #[test]
    fn names_are_unique_lower_case_and_counted() {
        let mut seen = std::collections::HashSet::new();
        for n in NAMES {
            assert!(seen.insert(*n), "{n}");
            assert_eq!(*n, n.to_lowercase());
        }
        assert_eq!(count(), NAMES.len() + 15);
        assert_eq!(SETTING_KEYS.len(), 15);
    }

    #[test]
    fn every_setting_key_resolves_in_any_spelling() {
        let f = Fake::default();
        for key in SETTING_KEYS {
            let expect = get_setting_text(&f.settings, key);
            assert!(expect.is_some(), "{key}");
            for spelled in [key.to_string(), key.to_lowercase(), key.to_uppercase()] {
                let params = format!("setting_{spelled}");
                assert_eq!(get_with(&params, &f), expect, "{params}");
            }
        }
    }

    #[test]
    fn setting_keys_with_separators_and_alias() {
        let f = Fake::default();
        assert_eq!(
            get_with("setting_max_chain", &f),
            get_with("setting_maxChain", &f)
        );
        assert_eq!(
            get_with("setting_max-chain", &f),
            get_with("setting_maxchain", &f)
        );
        assert_eq!(
            get_with("setting_decreaseDurability", &f),
            get_with("setting_durabilityDecrease", &f)
        );
        assert!(get_with("setting_must_sneak", &f).is_some());
        assert!(get_with("setting_merge_item_drops", &f).is_some());
    }

    #[test]
    fn setting_values_are_the_settings_text() {
        let mut f = Fake::default();
        f.settings.max_chain = 123;
        assert_eq!(get_with("setting_maxChain", &f).as_deref(), Some("123"));
        f.settings.cooldown = 40;
        assert_eq!(get_with("setting_cooldown", &f).as_deref(), Some("40"));
    }

    #[test]
    fn setting_key_parsing() {
        assert_eq!(setting_key("max_chain").as_deref(), Some("maxchain"));
        assert_eq!(setting_key("MaxChain").as_deref(), Some("maxchain"));
        assert_eq!(setting_key("a-b_c").as_deref(), Some("abc"));
        assert_eq!(setting_key(""), None);
        assert_eq!(setting_key("___"), None);
        assert_eq!(setting_key("a b"), None);
        assert_eq!(setting_key("ä"), None);
        assert_eq!(setting_key(&"a".repeat(41)), None);
        assert_eq!(setting_key(&"a".repeat(40)).map(|k| k.len()), Some(40));
    }

    #[test]
    fn seconds_formatting() {
        assert_eq!(seconds(0), "0.0");
        assert_eq!(seconds(1), "0.1");
        assert_eq!(seconds(2), "0.1");
        assert_eq!(seconds(3), "0.2");
        assert_eq!(seconds(10), "0.5");
        assert_eq!(seconds(19), "1.0");
        assert_eq!(seconds(20), "1.0");
        assert_eq!(seconds(21), "1.1");
        assert_eq!(seconds(200), "10.0");
        assert_eq!(seconds(72_000), "3600.0");
    }

    #[test]
    fn seconds_never_overflow() {
        let s = seconds(u64::MAX);
        assert!(s.contains('.'));
        assert_eq!(seconds(u64::MAX - 1), s);
    }

    #[test]
    fn seconds_are_zero_only_when_ready() {
        for t in 1..2000 {
            assert_ne!(seconds(t), "0.0", "{t}");
        }
    }

    #[test]
    fn stats_start_at_zero() {
        let s = Stats::default();
        assert!(s.is_empty());
        assert_eq!(s.get(1), PlayerStats::default());
    }

    #[test]
    fn stats_count_blocks_and_veins() {
        let s = Stats::default();
        s.add_blocks(1, 5);
        s.add_blocks(1, 3);
        s.finish_vein(1, 8);
        s.add_blocks(1, 2);
        s.finish_vein(1, 2);
        let g = s.get(1);
        assert_eq!(g.veined_total, 10);
        assert_eq!(g.veins_total, 2);
        assert_eq!(g.last_vein_size, 2);
        assert_eq!(s.get(2), PlayerStats::default());
    }

    #[test]
    fn an_empty_vein_is_not_counted() {
        let s = Stats::default();
        s.add_blocks(1, 0);
        s.finish_vein(1, 0);
        assert!(s.is_empty());
        s.finish_vein(1, 4);
        s.finish_vein(1, 0);
        let g = s.get(1);
        assert_eq!((g.veins_total, g.last_vein_size), (1, 4));
    }

    #[test]
    fn stats_saturate() {
        let s = Stats::default();
        s.add_blocks(1, u32::MAX);
        s.add_blocks(1, u32::MAX);
        assert_eq!(s.get(1).veined_total, u64::from(u32::MAX) * 2);
        s.with(1, true, |p| p.veined_total = u64::MAX - 1);
        s.add_blocks(1, 100);
        assert_eq!(s.get(1).veined_total, u64::MAX);
        s.with(1, true, |p| p.veins_total = u64::MAX);
        s.finish_vein(1, 1);
        assert_eq!(s.get(1).veins_total, u64::MAX);
    }

    #[test]
    fn stats_forget_a_player() {
        let s = Stats::default();
        s.add_blocks(1, 1);
        s.add_blocks(2, 1);
        s.forget(1);
        assert_eq!(s.len(), 1);
        assert_eq!(s.get(1), PlayerStats::default());
        s.forget(1);
        s.forget(99);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn stats_are_bounded() {
        let s = Stats::default();
        for p in 0..(MAX_TRACKED as u128 + 500) {
            s.add_blocks(p, 1);
            assert!(s.len() <= MAX_TRACKED);
        }
        assert_eq!(s.len(), MAX_TRACKED);
        // The newest player is always kept.
        let last = MAX_TRACKED as u128 + 499;
        assert_eq!(s.get(last).veined_total, 1);
    }

    #[test]
    fn tool_level_zero_creates_no_record() {
        let s = Stats::default();
        s.set_tool_level(1, 0);
        assert!(s.is_empty());
        s.set_tool_level(1, 3);
        assert_eq!(s.get(1).tool_level, 3);
        s.set_tool_level(1, 0);
        assert_eq!(s.get(1).tool_level, 0);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn stats_work_across_threads() {
        let s = std::sync::Arc::new(Stats::default());
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for _ in 0..250 {
                        s.add_blocks(7, 1);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("thread");
        }
        assert_eq!(s.get(7).veined_total, 1000);
    }

    #[test]
    fn cooldown_left_reads_the_mirror() {
        let c = Cooldowns::default();
        assert_eq!(c.left(1, 100), 0);
        c.set(1, 100, 40);
        assert_eq!(c.left(1, 100), 40);
        assert_eq!(c.left(1, 130), 10);
        assert_eq!(c.left(1, 140), 0);
        assert_eq!(c.left(1, 10_000), 0);
        assert_eq!(c.left(2, 100), 0);
    }

    #[test]
    fn resolve_is_stable_for_repeated_calls() {
        let f = Fake::default();
        for _ in 0..100 {
            assert_eq!(resolve("status", &f).as_deref(), Some("on"));
        }
    }

    #[test]
    fn the_namespace_is_valid_for_the_host() {
        assert!(
            NAMESPACE
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        );
        assert_eq!(NAMESPACE, NAMESPACE.to_lowercase());
    }

    #[test]
    fn control_characters_and_percent_signs_are_none() {
        for p in [
            "%enabled%",
            "enabled\n",
            "\0",
            "a%b",
            "{enabled}",
            "enabled\u{200b}",
        ] {
            assert_eq!(get(p), None, "{p:?}");
        }
    }

    #[test]
    fn groups_and_blocks_are_plain_numbers() {
        assert_eq!(get("groups").as_deref(), Some("3"));
        assert_eq!(get("blocks").as_deref(), Some("7"));
        assert_eq!(get("GROUPS"), get("groups"));
    }

    #[test]
    fn version_is_the_plain_text() {
        assert_eq!(get("version").as_deref(), Some("9.9.9"));
        assert_eq!(get("Version"), get("version"));
    }

    #[test]
    fn setting_placeholders_ignore_the_player() {
        let nobody = Fake {
            player: false,
            ..Fake::default()
        };
        assert_eq!(
            get_with("setting_mustSneak", &nobody),
            get("setting_mustSneak")
        );
    }

    #[test]
    fn unknown_setting_keys_are_none() {
        for k in [
            "setting_x",
            "setting_maxchains",
            "setting_max chain",
            "setting_%",
        ] {
            assert_eq!(get(k), None, "{k}");
        }
    }

    #[test]
    fn a_setting_name_without_the_prefix_is_none() {
        assert_eq!(get("maxChain"), None);
        assert_eq!(get("cooldown_setting"), None);
        assert_eq!(get("settings_maxChain"), None);
    }

    #[test]
    fn cooldown_seconds_of_a_second_and_a_half() {
        let f = Fake {
            cooldown: 30,
            ..Fake::default()
        };
        assert_eq!(
            get_with("cooldown_left_seconds", &f).as_deref(),
            Some("1.5")
        );
    }

    #[test]
    fn cooldown_of_one_tick_is_not_ready() {
        let f = Fake {
            cooldown: 1,
            ..Fake::default()
        };
        assert_eq!(get_with("cooldown_ready", &f).as_deref(), Some("false"));
        assert_eq!(
            get_with("cooldown_left_seconds", &f).as_deref(),
            Some("0.1")
        );
    }

    #[test]
    fn flags_are_lower_case_words() {
        for name in [
            "enabled",
            "player_enabled",
            "player_preview",
            "can_use",
            "running",
            "cooldown_ready",
        ] {
            let v = get(name).expect(name);
            assert!(v == "true" || v == "false", "{name}: {v}");
        }
    }

    #[test]
    fn numbers_are_plain_digits() {
        for name in [
            "groups",
            "blocks",
            "cooldown_left",
            "tool_level",
            "veined_total",
            "veins_total",
            "last_vein_size",
        ] {
            let v = get(name).expect(name);
            assert!(
                !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_namespace_alone_has_no_params() {
        assert_eq!(resolve("", &Fake::default()), None);
    }
}
