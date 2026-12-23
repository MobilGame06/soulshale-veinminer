//! Extra tests of the data model: settings text, overrides, JSON files and `config.toml`.

#![allow(clippy::field_reassign_with_default)]

use super::*;
use crate::registry::FakeRegistry;

/// A tiny deterministic generator (xorshift64*), enough for property-style loops.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn text(&mut self, max: usize) -> String {
        const POOL: &[&str] = &[
            "on",
            "off",
            "true",
            "false",
            "inverted",
            "1",
            "5",
            "0",
            "-1",
            "9",
            "NaN",
            "inf",
            "-inf",
            "1e308",
            "1e400",
            ".5",
            "5.",
            "0.005",
            "",
            " ",
            "\t",
            "\u{feff}",
            "ö",
            "٣",
            "１",
            "+",
            "-",
            "e",
            "x",
            "#",
            "\u{0}",
            "99999999999",
            "4294967295",
            "4294967296",
        ];
        (0..self.below(max as u64 + 1))
            .map(|_| POOL[self.below(POOL.len() as u64) as usize])
            .collect()
    }
}

fn parse(key: &str, value: &str) -> Result<(Settings, String), SettingError> {
    let mut s = Settings::default();
    let text = parse_settings_value(&mut s, key, value)?;
    Ok((s, text))
}

fn bad_value(key: &str, value: &str) {
    let mut s = Settings::default();
    let before = s.clone();
    let r = parse_settings_value(&mut s, key, value);
    assert!(
        matches!(r, Err(SettingError::BadValue { .. })),
        "{key}={value:?} -> {r:?}"
    );
    assert_eq!(s, before, "{key}={value:?} changed the settings");
}

#[test]
fn canonical_key_is_case_insensitive_and_knows_the_alias() {
    for k in SETTING_KEYS {
        assert_eq!(canonical_key(k), Some(*k));
        assert_eq!(canonical_key(&k.to_ascii_lowercase()), Some(*k));
        assert_eq!(canonical_key(&k.to_ascii_uppercase()), Some(*k));
    }
    assert_eq!(
        canonical_key("decreaseDurability"),
        Some("durabilityDecrease")
    );
    assert_eq!(
        canonical_key("DECREASEDURABILITY"),
        Some("durabilityDecrease")
    );
    assert_eq!(
        canonical_key("decreasedurability"),
        Some("durabilityDecrease")
    );
}

#[test]
fn canonical_key_rejects_junk() {
    for k in [
        "",
        " ",
        "max_chain",
        "maxchain ",
        " maxChain",
        "maxChainX",
        "ö",
        "#",
        "\u{0}",
    ] {
        assert_eq!(canonical_key(k), None, "{k:?}");
    }
}

#[test]
fn there_are_fifteen_distinct_keys() {
    assert_eq!(SETTING_KEYS.len(), 15);
    let set: std::collections::BTreeSet<_> = SETTING_KEYS.iter().collect();
    assert_eq!(set.len(), 15);
    assert_eq!(OVERRIDABLE_KEYS.len(), 13);
    assert!(!OVERRIDABLE_KEYS.contains(&"autoUpdate"));
    assert!(!OVERRIDABLE_KEYS.contains(&"metrics"));
}

#[test]
fn every_key_prints_and_the_text_parses_back() {
    let s = Settings::default();
    for k in SETTING_KEYS {
        let text = get_setting_text(&s, k).unwrap_or_else(|| panic!("{k}"));
        let mut t = Settings::default();
        assert_eq!(parse_settings_value(&mut t, k, &text).unwrap(), text, "{k}");
        assert_eq!(t, s, "{k}");
    }
}

#[test]
fn default_texts() {
    let s = Settings::default();
    let get = |k| get_setting_text(&s, k).unwrap();
    assert_eq!(get("mustSneak"), "off");
    assert_eq!(get("cooldown"), "20");
    assert_eq!(get("delay"), "1");
    assert_eq!(get("maxChain"), "100");
    assert_eq!(get("needCorrectTool"), "on");
    assert_eq!(get("searchRadius"), "1");
    assert_eq!(get("permissionRestricted"), "off");
    assert_eq!(get("mergeItemDrops"), "off");
    assert_eq!(get("autoUpdate"), "on");
    assert_eq!(get("durabilityDecrease"), "on");
    assert_eq!(get("decreaseDurability"), "on");
    assert_eq!(get("miningSpeedModifier"), "0");
    assert_eq!(get("hungerPerBlock"), "0");
    assert_eq!(get("separateGroupMining"), "off");
    assert_eq!(get("minEnchantLevel"), "0");
    assert_eq!(get("metrics"), "off");
    assert_eq!(get_setting_text(&s, "nope"), None);
}

#[test]
fn booleans_accept_on_off_true_false_in_any_case() {
    for key in [
        "needCorrectTool",
        "permissionRestricted",
        "mergeItemDrops",
        "autoUpdate",
        "durabilityDecrease",
        "separateGroupMining",
        "metrics",
    ] {
        for (v, want) in [
            ("on", true),
            ("ON", true),
            ("True", true),
            (" true ", true),
            ("off", false),
            ("OFF", false),
            ("False", false),
            ("\tfalse\n", false),
        ] {
            let (s, text) = parse(key, v).unwrap();
            assert_eq!(
                get_setting_text(&s, key).unwrap(),
                if want { "on" } else { "off" }
            );
            assert_eq!(text, if want { "on" } else { "off" });
        }
        for v in [
            "", "yes", "no", "1", "0", "onn", "of", "inverted", "tru e", "ｏｎ", "null",
        ] {
            bad_value(key, v);
        }
    }
}

#[test]
fn alias_sets_durability() {
    let (s, text) = parse("decreaseDurability", "off").unwrap();
    assert!(!s.durability_decrease);
    assert_eq!(text, "off");
    let (s, _) = parse("DecreaseDurability", "true").unwrap();
    assert!(s.durability_decrease);
}

#[test]
fn must_sneak_values() {
    for (v, want, text) in [
        ("on", MustSneak::On, "on"),
        ("true", MustSneak::On, "on"),
        ("OFF", MustSneak::Off, "off"),
        ("false", MustSneak::Off, "off"),
        ("inverted", MustSneak::Inverted, "inverted"),
        (" Inverted ", MustSneak::Inverted, "inverted"),
    ] {
        let (s, t) = parse("mustSneak", v).unwrap();
        assert_eq!(s.must_sneak, want, "{v}");
        assert_eq!(t, text);
        assert_eq!(get_setting_text(&s, "mustsneak").unwrap(), text);
    }
    for v in ["", "invert", "sneak", "2", "invertedd", "not"] {
        bad_value("mustSneak", v);
    }
}

#[test]
fn search_radius_range() {
    for n in 1..=5u32 {
        let (s, text) = parse("searchRadius", &n.to_string()).unwrap();
        assert_eq!(s.search_radius, n);
        assert_eq!(text, n.to_string());
    }
    for v in [
        "0",
        "6",
        "100",
        "-1",
        "1.5",
        "",
        "five",
        "4294967296",
        "99999999999999999999",
    ] {
        bad_value("searchRadius", v);
    }
}

#[test]
fn delay_is_capped_at_200_ticks() {
    assert!(parse("delay", "200").is_ok());
    bad_value("delay", "201");
    bad_value("delay", "4294967295");
    let mut s = Settings::default();
    s.delay = u32::MAX;
    let warnings = s.sanitize();
    assert_eq!(s.delay, 200);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn max_chain_and_delay_need_at_least_one() {
    for key in ["maxChain", "delay"] {
        assert!(parse(key, "1").is_ok());
        let biggest = if key == "delay" { "200" } else { "4294967295" };
        assert!(parse(key, biggest).is_ok());
        assert!(parse(key, "007").is_ok());
        bad_value(key, "0");
        bad_value(key, "00");
        bad_value(key, "-1");
        bad_value(key, "4294967296");
    }
}

#[test]
fn cooldown_and_min_enchant_allow_zero() {
    for key in ["cooldown", "minEnchantLevel"] {
        let (s, _) = parse(key, "0").unwrap();
        assert_eq!(get_setting_text(&s, key).unwrap(), "0");
        assert!(parse(key, "4294967295").is_ok());
        bad_value(key, "-1");
        bad_value(key, "-0");
        bad_value(key, "1e3");
        bad_value(key, "0x10");
        bad_value(key, "٣");
        bad_value(key, "+5");
        bad_value(key, "5 5");
        bad_value(key, "NaN");
    }
}

#[test]
fn whole_numbers_tolerate_surrounding_whitespace() {
    let (s, _) = parse("maxChain", "  42\n").unwrap();
    assert_eq!(s.max_chain, 42);
}

#[test]
fn floats_parse_and_print() {
    for key in ["miningSpeedModifier", "hungerPerBlock"] {
        for (v, want) in [
            ("0", "0"),
            ("0.0", "0"),
            ("-0", "0"),
            ("-0.0", "0"),
            ("0.005", "0.005"),
            (".5", "0.5"),
            ("5.", "5"),
            ("1e2", "100"),
            ("2.50", "2.5"),
            ("1000000", "1000000"),
            (" 3 ", "3"),
        ] {
            let (s, text) = parse(key, v).unwrap();
            assert_eq!(text, want, "{key}={v}");
            assert_eq!(get_setting_text(&s, key).unwrap(), want);
        }
    }
}

#[test]
fn hostile_floats_are_rejected() {
    for key in ["miningSpeedModifier", "hungerPerBlock"] {
        for v in [
            "",
            " ",
            "NaN",
            "nan",
            "inf",
            "-inf",
            "infinity",
            "+inf",
            "-1",
            "-0.001",
            "1e308",
            "1e400",
            "1000000.5",
            "1e7",
            "abc",
            "1,5",
            "1_0",
            "٣",
            "１",
            "0x10",
            "--1",
            "1.2.3",
            "\u{0}",
            "∞",
            "5 5",
            "true",
        ] {
            bad_value(key, v);
        }
    }
}

#[test]
fn unknown_keys_are_reported_with_the_key() {
    let mut s = Settings::default();
    assert_eq!(
        parse_settings_value(&mut s, "bogus", "1"),
        Err(SettingError::UnknownKey("bogus".to_owned()))
    );
    let long = "k".repeat(500);
    match parse_settings_value(&mut s, &long, "1") {
        Err(SettingError::UnknownKey(k)) => assert!(k.chars().count() < 60),
        other => panic!("{other:?}"),
    }
    match parse_settings_value(&mut s, "a\u{7}b", "1") {
        Err(SettingError::UnknownKey(k)) => assert!(!k.contains('\u{7}')),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bad_value_carries_the_canonical_key() {
    let mut s = Settings::default();
    match parse_settings_value(&mut s, "SEARCHRADIUS", "9") {
        Err(SettingError::BadValue { key, reason }) => {
            assert_eq!(key, "searchRadius");
            assert!(!reason.is_empty());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_failed_parse_never_changes_settings_property() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..4000 {
        let key = SETTING_KEYS[rng.below(15) as usize];
        let value = rng.text(4);
        let mut s = Settings::default();
        // Put something non-default in first so a reset would be visible.
        s.cooldown = 77;
        s.max_chain = 55;
        let before = s.clone();
        match parse_settings_value(&mut s, key, &value) {
            Ok(text) => {
                // The stored text always reads back identically and satisfies the ranges.
                assert_eq!(get_setting_text(&s, key).unwrap(), text);
                let mut again = before.clone();
                assert_eq!(parse_settings_value(&mut again, key, &text).unwrap(), text);
                assert_eq!(again, s);
                assert!(s.delay >= 1 && s.max_chain >= 1);
                assert!((1..=5).contains(&s.search_radius));
                assert!(s.mining_speed_modifier.is_finite() && s.mining_speed_modifier >= 0.0);
                assert!(s.hunger_per_block.is_finite() && s.hunger_per_block >= 0.0);
            }
            Err(_) => assert_eq!(s, before, "{key}={value:?}"),
        }
    }
}

#[test]
fn only_the_given_key_changes() {
    let mut s = Settings::default();
    parse_settings_value(&mut s, "maxChain", "7").unwrap();
    let mut expect = Settings::default();
    expect.max_chain = 7;
    assert_eq!(s, expect);
}

#[test]
fn clip_removes_controls_and_cuts() {
    assert_eq!(clip("a\nb\u{7}"), "a?b?");
    assert_eq!(clip("abc"), "abc");
    let long = "x".repeat(100);
    assert!(clip(&long).ends_with("..."));
    assert_eq!(clip(&"x".repeat(48)), "x".repeat(48));
    assert_eq!(clip("ö".repeat(60).as_str()).chars().count(), 51);
}

// ---------------------------------------------------------------- overrides

#[test]
fn overrides_set_and_apply() {
    let mut o = Overrides::default();
    assert!(o.is_empty());
    assert_eq!(o.set("maxChain", "500").unwrap(), "500");
    assert_eq!(o.set("MUSTSNEAK", "inverted").unwrap(), "inverted");
    assert_eq!(o.set("decreaseDurability", "off").unwrap(), "off");
    assert_eq!(o.set("hungerPerBlock", "0.5").unwrap(), "0.5");
    assert!(!o.is_empty());
    let mut s = Settings::default();
    o.apply_to(&mut s);
    assert_eq!(s.max_chain, 500);
    assert_eq!(s.must_sneak, MustSneak::Inverted);
    assert!(!s.durability_decrease);
    assert!((s.hunger_per_block - 0.5).abs() < f64::EPSILON);
    // Everything else is untouched.
    assert_eq!(s.cooldown, 20);
    assert!(s.need_correct_tool);
}

#[test]
fn empty_overrides_change_nothing() {
    let mut s = Settings::default();
    s.max_chain = 3;
    let before = s.clone();
    Overrides::default().apply_to(&mut s);
    assert_eq!(s, before);
}

#[test]
fn global_only_keys_are_not_overridable() {
    let mut o = Overrides::default();
    for k in ["autoUpdate", "metrics", "AUTOUPDATE"] {
        assert!(
            matches!(o.set(k, "on"), Err(SettingError::NotOverridable(_))),
            "{k}"
        );
        assert!(
            matches!(o.unset(k), Err(SettingError::NotOverridable(_))),
            "{k}"
        );
    }
    assert_eq!(
        o.set("metrics", "on"),
        Err(SettingError::NotOverridable("metrics".to_owned()))
    );
    assert!(o.is_empty());
}

#[test]
fn override_errors() {
    let mut o = Overrides::default();
    assert_eq!(
        o.set("zzz", "1"),
        Err(SettingError::UnknownKey("zzz".to_owned()))
    );
    assert_eq!(
        o.unset("zzz"),
        Err(SettingError::UnknownKey("zzz".to_owned()))
    );
    assert!(matches!(
        o.set("searchRadius", "6"),
        Err(SettingError::BadValue { .. })
    ));
    assert!(matches!(
        o.set("delay", "0"),
        Err(SettingError::BadValue { .. })
    ));
    assert!(matches!(
        o.set("hungerPerBlock", "NaN"),
        Err(SettingError::BadValue { .. })
    ));
    assert!(o.is_empty());
}

#[test]
fn a_failed_override_set_keeps_the_old_value() {
    let mut o = Overrides::default();
    o.set("searchRadius", "3").unwrap();
    let before = o.clone();
    assert!(o.set("searchRadius", "9").is_err());
    assert_eq!(o, before);
    assert_eq!(o.search_radius, Some(3));
}

#[test]
fn unset_reports_whether_it_was_set() {
    let mut o = Overrides::default();
    assert_eq!(o.unset("cooldown"), Ok(false));
    o.set("cooldown", "0").unwrap();
    assert_eq!(o.cooldown, Some(0));
    assert_eq!(o.unset("COOLDOWN"), Ok(true));
    assert_eq!(o.unset("cooldown"), Ok(false));
    assert!(o.is_empty());
}

#[test]
fn every_overridable_key_round_trips_through_set_entries_unset() {
    let samples = [
        ("mustSneak", "on"),
        ("cooldown", "5"),
        ("delay", "2"),
        ("maxChain", "9"),
        ("needCorrectTool", "off"),
        ("searchRadius", "4"),
        ("permissionRestricted", "on"),
        ("mergeItemDrops", "on"),
        ("durabilityDecrease", "off"),
        ("miningSpeedModifier", "1.5"),
        ("hungerPerBlock", "0.25"),
        ("separateGroupMining", "on"),
        ("minEnchantLevel", "0"),
    ];
    assert_eq!(samples.len(), OVERRIDABLE_KEYS.len());
    let mut o = Overrides::default();
    for (i, (k, v)) in samples.iter().enumerate() {
        assert_eq!(o.set(k, v).unwrap(), *v);
        assert_eq!(o.entries().len(), i + 1);
    }
    let entries = o.entries();
    let keys: Vec<_> = entries.iter().map(|(k, _)| *k).collect();
    assert_eq!(keys, OVERRIDABLE_KEYS);
    for ((k, text), (k2, v)) in entries.iter().zip(samples) {
        assert_eq!((*k, text.as_str()), (k2, v));
    }
    for (k, _) in samples {
        assert_eq!(o.unset(k), Ok(true), "{k}");
    }
    assert!(o.is_empty());
    assert!(o.entries().is_empty());
}

#[test]
fn entries_follow_the_overridable_order_not_the_set_order() {
    let mut o = Overrides::default();
    o.set("minEnchantLevel", "2").unwrap();
    o.set("cooldown", "3").unwrap();
    let keys: Vec<_> = o.entries().into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["cooldown", "minEnchantLevel"]);
}

#[test]
fn overrides_json_skips_unset_and_accepts_the_alias() {
    let mut o = Overrides::default();
    o.set("maxChain", "5").unwrap();
    assert_eq!(serde_json::to_string(&o).unwrap(), r#"{"maxChain":5}"#);
    let back: Overrides = serde_json::from_str(r#"{"decreaseDurability":false}"#).unwrap();
    assert_eq!(back.durability_decrease, Some(false));
}

#[test]
fn override_property_apply_matches_parse() {
    // Setting an override and applying it equals parsing the same text into settings.
    let mut rng = Rng(42);
    for _ in 0..2000 {
        let key = OVERRIDABLE_KEYS[rng.below(13) as usize];
        let value = rng.text(3);
        let mut o = Overrides::default();
        let mut direct = Settings::default();
        let a = o.set(key, &value);
        let b = parse_settings_value(&mut direct, key, &value);
        assert_eq!(a, b, "{key}={value:?}");
        let mut via = Settings::default();
        o.apply_to(&mut via);
        assert_eq!(via, direct);
    }
}

// ----------------------------------------------------------------- sanitize

#[test]
fn settings_sanitize_clamps_and_warns() {
    let mut s = Settings {
        search_radius: 99,
        delay: 0,
        max_chain: 0,
        mining_speed_modifier: -3.0,
        hunger_per_block: f64::NAN,
        ..Settings::default()
    };
    let w = s.sanitize();
    assert_eq!(w.len(), 5, "{w:?}");
    assert_eq!((s.search_radius, s.delay, s.max_chain), (5, 1, 1));
    assert_eq!(s.mining_speed_modifier, 0.0);
    assert_eq!(s.hunger_per_block, 0.0);
    assert!(s.sanitize().is_empty());
}

#[test]
fn sanitize_caps_huge_and_infinite_floats() {
    let mut s = Settings {
        mining_speed_modifier: f64::INFINITY,
        hunger_per_block: 1e300,
        ..Settings::default()
    };
    let w = s.sanitize();
    assert_eq!(w.len(), 2, "{w:?}");
    assert_eq!(s.mining_speed_modifier, 0.0);
    assert_eq!(s.hunger_per_block, MAX_FLOAT_SETTING);
}

#[test]
fn sanitize_leaves_valid_settings_alone() {
    let mut s = Settings::default();
    assert!(s.sanitize().is_empty());
    assert_eq!(s, Settings::default());
}

#[test]
fn override_sanitize_mentions_the_scope() {
    let mut o = Overrides {
        search_radius: Some(0),
        max_chain: Some(0),
        hunger_per_block: Some(-1.0),
        ..Overrides::default()
    };
    let w = o.sanitize("group 'x'");
    assert_eq!(w.len(), 3);
    assert!(w.iter().all(|m| m.starts_with("group 'x': override")));
    assert_eq!(o.search_radius, Some(1));
    assert_eq!(o.max_chain, Some(1));
    assert_eq!(o.hunger_per_block, Some(0.0));
}

// ---------------------------------------------------------------- JSON files

fn sample_config() -> Config {
    let mut c = Config::default();
    c.settings.max_chain = 321;
    c.settings.must_sneak = MustSneak::On;
    c.settings.mining_speed_modifier = 1.25;
    c.settings.durability_decrease = false;
    c.blocks = vec!["minecraft:stone".to_owned(), "#minecraft:logs".to_owned()];
    c.enabled = false;
    c.enchant_max_level = 7;
    c.client_overrides.cooldown = Some(0);
    c.allow_client_groups = true;
    c.groups = vec![Group {
        name: "ores".to_owned(),
        blocks: vec!["minecraft:coal_ore".to_owned()],
        tools: vec!["minecraft:iron_pickaxe".to_owned()],
        overrides: Overrides {
            max_chain: Some(10),
            durability_decrease: Some(false),
            ..Overrides::default()
        },
        created: 1_700_000_000,
    }];
    c
}

#[test]
fn both_files_round_trip() {
    let c = sample_config();
    let mut back = Config::from_settings_json(&c.settings_json()).unwrap();
    assert!(back.groups.is_empty());
    back.groups = Config::groups_from_json(&c.groups_json()).unwrap();
    assert_eq!(back, c);
}

#[test]
fn files_use_camel_case_and_real_names() {
    let c = sample_config();
    let s = c.settings_json();
    for needle in [
        "\"maxChain\"",
        "\"durabilityDecrease\"",
        "\"enchantMaxLevel\"",
        "\"allowClientGroups\"",
        "\"clientOverrides\"",
    ] {
        assert!(s.contains(needle), "{needle}");
    }
    assert!(!s.contains("\"groups\""));
    assert!(c.groups_json().contains("\"groups\""));
}

#[test]
fn settings_json_accepts_the_alias_key() {
    let (c, w) =
        Config::parse_settings_json(r#"{"settings":{"decreaseDurability":false}}"#).unwrap();
    assert!(!c.settings.durability_decrease);
    assert!(w.is_empty(), "{w:?}");
    let (g, w) = Config::parse_groups_json(
        r#"{"groups":[{"name":"a","overrides":{"decreaseDurability":false}}]}"#,
    )
    .unwrap();
    assert_eq!(g[0].overrides.durability_decrease, Some(false));
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn missing_fields_take_defaults() {
    for text in ["{}", " {} ", r#"{"settings":{}}"#, r#"{"enabled":true}"#] {
        let c = Config::from_settings_json(text).unwrap();
        assert_eq!(c, Config::default(), "{text}");
    }
    let c = Config::from_settings_json(r#"{"settings":{"cooldown":3}}"#).unwrap();
    assert_eq!(c.settings.cooldown, 3);
    assert_eq!(c.settings.max_chain, 100);
    let g = Config::groups_from_json(r#"{"groups":[{"name":"x"}]}"#).unwrap();
    assert_eq!(g.len(), 1);
    assert!(g[0].blocks.is_empty() && g[0].tools.is_empty() && g[0].overrides.is_empty());
    assert_eq!(g[0].created, 0);
    assert!(Config::groups_from_json("{}").unwrap().is_empty());
    assert!(
        Config::groups_from_json(r#"{"groups":[]}"#)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn bare_group_array_is_accepted() {
    let g = Config::groups_from_json(r#"[{"name":"a"},{"name":"b"}]"#).unwrap();
    assert_eq!(g.len(), 2);
}

#[test]
fn unknown_fields_warn_and_are_dropped() {
    let (c, w) = Config::parse_settings_json(
        r#"{"settings":{"nope":1,"cooldown":5},"clientOverrides":{"zip":1},"top":2,"groups":[]}"#,
    )
    .unwrap();
    assert_eq!(c.settings.cooldown, 5);
    assert_eq!(w.len(), 4, "{w:?}");
    for needle in ["settings.nope", "clientOverrides.zip", "`top`", "`groups`"] {
        assert!(w.iter().any(|m| m.contains(needle)), "{needle}: {w:?}");
    }
    // Dropped for good: writing the config back leaves them out.
    assert!(!c.settings_json().contains("nope"));

    let (g, w) = Config::parse_groups_json(
        r#"{"groups":[{"name":"a","colour":"red","overrides":{"x":1}}],"version":2}"#,
    )
    .unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!(w.len(), 3, "{w:?}");
    assert!(w.iter().any(|m| m.contains("groups[0].colour")));
    assert!(w.iter().any(|m| m.contains("groups[0].overrides.x")));
    assert!(w.iter().any(|m| m.contains("`version`")));
}

#[test]
fn unknown_field_names_are_clipped() {
    let key = format!("{}\u{7}", "k".repeat(1000));
    let text = format!(r#"{{"{key}":1}}"#).replace('\u{7}', "\\u0007");
    let (_, w) = Config::parse_settings_json(&text).unwrap();
    assert_eq!(w.len(), 1);
    assert!(w[0].len() < 100 && !w[0].contains('\u{7}'));
}

#[test]
fn many_unknown_fields_cap_the_warning_list() {
    let fields: Vec<String> = (0..500).map(|i| format!("\"f{i}\":1")).collect();
    let text = format!("{{{}}}", fields.join(","));
    let (_, w) = Config::parse_settings_json(&text).unwrap();
    assert_eq!(w.len(), MAX_WARNINGS + 1);
    assert!(w.last().unwrap().contains("475 more"));
}

#[test]
fn out_of_range_file_values_are_clamped_with_warnings() {
    let (c, w) = Config::parse_settings_json(
        r#"{"settings":{"searchRadius":50,"delay":0,"maxChain":0,"hungerPerBlock":-2},
            "enchantMaxLevel":0,"clientOverrides":{"searchRadius":0}}"#,
    )
    .unwrap();
    assert_eq!(c.settings.search_radius, 5);
    assert_eq!((c.settings.delay, c.settings.max_chain), (1, 1));
    assert_eq!(c.settings.hunger_per_block, 0.0);
    assert_eq!(c.enchant_max_level, 1);
    assert_eq!(c.client_overrides.search_radius, Some(1));
    assert_eq!(w.len(), 6, "{w:?}");
    let (g, w) =
        Config::parse_groups_json(r#"{"groups":[{"name":"a","overrides":{"maxChain":0}}]}"#)
            .unwrap();
    assert_eq!(g[0].overrides.max_chain, Some(1));
    assert_eq!(w.len(), 1);
}

#[test]
fn huge_enchant_level_is_clamped() {
    let (c, _) = Config::parse_settings_json(r#"{"enchantMaxLevel":4000000000}"#).unwrap();
    assert_eq!(c.enchant_max_level, MAX_ENCHANT_LEVEL);
}

#[test]
fn bom_is_stripped() {
    let c = sample_config();
    let with = format!("\u{feff}{}", c.settings_json());
    assert_eq!(
        Config::from_settings_json(&with).unwrap().settings,
        c.settings
    );
    let with = format!("\u{feff}{}", c.groups_json());
    assert_eq!(Config::groups_from_json(&with).unwrap(), c.groups);
    assert!(PluginConfig::parse(&format!("\u{feff}{DEFAULT_CONFIG}")).is_ok());
    assert!(PluginConfig::parse_checked(&format!("\u{feff}{DEFAULT_CONFIG}")).is_ok());
}

#[test]
fn oversized_text_is_rejected_before_parsing() {
    let big = format!(
        "{{\"blocks\":[], \"x\":\"{}\"}}",
        "a".repeat(MAX_FILE_BYTES)
    );
    assert!(
        Config::from_settings_json(&big)
            .unwrap_err()
            .contains("too large")
    );
    assert!(
        Config::groups_from_json(&big)
            .unwrap_err()
            .contains("too large")
    );
    assert!(PluginConfig::parse(&big).unwrap_err().contains("too large"));
    assert!(
        PluginConfig::parse_checked(&big)
            .unwrap_err()
            .contains("too large")
    );
}

#[test]
fn hostile_json_is_an_error_not_a_panic() {
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    let deep_obj = format!("{}1{}", "{\"a\":".repeat(5000), "}".repeat(5000));
    let inputs = [
        "",
        "   ",
        "null",
        "true",
        "12",
        "\"s\"",
        "[",
        "{",
        "{\"settings\":null}",
        "{\"settings\":[]}",
        "{\"settings\":{\"cooldown\":-1}}",
        "{\"settings\":{\"cooldown\":1.5}}",
        "{\"settings\":{\"cooldown\":4294967296}}",
        "{\"settings\":{\"cooldown\":\"5\"}}",
        "{\"settings\":{\"mustSneak\":\"sometimes\"}}",
        "{\"settings\":{\"mustSneak\":true}}",
        "{\"blocks\":\"stone\"}",
        "{\"blocks\":[1]}",
        "{\"enabled\":\"yes\"}",
        "{\"settings\":{\"miningSpeedModifier\":NaN}}",
        deep.as_str(),
        deep_obj.as_str(),
        "\u{0}",
        "{\"a\":1}{\"b\":2}",
    ];
    for t in inputs {
        let r = Config::parse_settings_json(t);
        if let Ok((c, _)) = &r {
            assert!(c.settings.delay >= 1, "{t}");
        }
        let _ = Config::parse_groups_json(t);
    }
    assert!(Config::parse_settings_json("").is_err());
    assert!(Config::parse_settings_json("[1]").is_err());
    assert!(Config::parse_settings_json("null").is_err());
    assert!(Config::parse_settings_json("{\"settings\":{\"mustSneak\":true}}").is_err());
    assert!(Config::parse_groups_json("12").is_err());
    assert!(Config::parse_groups_json(&deep).is_err());
}

#[test]
fn json_property_random_valid_configs_round_trip() {
    let mut rng = Rng(7);
    for _ in 0..300 {
        let mut c = Config::default();
        for key in SETTING_KEYS {
            let text = rng.text(2);
            let _ = parse_settings_value(&mut c.settings, key, &text);
        }
        c.enabled = rng.below(2) == 0;
        c.enchant_max_level = 1 + rng.below(255) as u32;
        c.allow_client_groups = rng.below(2) == 0;
        for key in OVERRIDABLE_KEYS {
            let text = rng.text(2);
            let _ = c.client_overrides.set(key, &text);
        }
        for i in 0..rng.below(4) {
            let mut g = Group {
                name: format!("g{i}"),
                blocks: vec![format!("minecraft:b{}", rng.below(9))],
                tools: if rng.below(2) == 0 {
                    vec![]
                } else {
                    vec!["#minecraft:axes".to_owned()]
                },
                created: rng.below(2_000_000_000),
                ..Group::default()
            };
            for key in OVERRIDABLE_KEYS {
                let text = rng.text(2);
                let _ = g.overrides.set(key, &text);
            }
            c.groups.push(g);
        }
        let (mut back, w) = Config::parse_settings_json(&c.settings_json()).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let (groups, w) = Config::parse_groups_json(&c.groups_json()).unwrap();
        assert!(w.is_empty(), "{w:?}");
        back.groups = groups;
        assert_eq!(back, c);
        assert!(c.clone().sanitize().is_empty());
    }
}

#[test]
fn group_lookup_ignores_case() {
    let c = sample_config();
    assert!(c.group("ORES").is_some());
    assert!(c.group("ore").is_none());
}

// ---------------------------------------------------------------- validate

fn has(w: &[String], needle: &str) -> bool {
    w.iter().any(|m| m.contains(needle))
}

fn valid_config() -> Config {
    let mut c = Config::default();
    c.blocks = vec!["minecraft:stone".to_owned(), "#minecraft:logs".to_owned()];
    c.groups = vec![Group {
        name: "ores".to_owned(),
        blocks: vec!["minecraft:coal_ore".to_owned()],
        tools: vec![
            "#minecraft:pickaxes".to_owned(),
            "minecraft:iron_axe".to_owned(),
        ],
        ..Group::default()
    }];
    c
}

#[test]
fn a_clean_config_has_no_warnings() {
    let r = FakeRegistry::sample();
    assert!(Config::default().validate(&r).is_empty());
    assert_eq!(valid_config().validate(&r), Vec::<String>::new());
}

#[test]
fn unknown_ids_and_tags_warn() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.blocks.push("minecraft:nonsense".to_owned());
    c.blocks.push("#minecraft:nonsense".to_owned());
    c.groups[0].blocks.push("minecraft:iron_pickaxe".to_owned()); // an item, not a block
    c.groups[0].tools.push("minecraft:stone".to_owned()); // a block, not an item
    c.groups[0].tools.push("#minecraft:logs".to_owned()); // a block tag, not an item tag
    let w = c.validate(&r);
    assert_eq!(w.len(), 5, "{w:?}");
    assert!(has(&w, "unknown block `minecraft:nonsense`"));
    assert!(has(&w, "unknown block tag `#minecraft:nonsense`"));
    assert!(has(&w, "unknown block `minecraft:iron_pickaxe`"));
    assert!(has(&w, "unknown item `minecraft:stone`"));
    assert!(has(&w, "unknown item tag `#minecraft:logs`"));
}

#[test]
fn duplicate_and_empty_entries_warn() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.blocks = vec![
        "minecraft:stone".to_owned(),
        "minecraft:stone".to_owned(),
        String::new(),
        "  ".to_owned(),
        "#".to_owned(),
    ];
    let w = c.validate(&r);
    assert_eq!(w.len(), 4, "{w:?}");
    assert!(has(&w, "duplicate entry"));
    assert!(has(&w, "empty entry"));
}

#[test]
fn group_problems_warn() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.groups.push(Group {
        name: "ORES".to_owned(),
        blocks: vec!["minecraft:stone".to_owned()],
        ..Group::default()
    });
    c.groups.push(Group {
        name: String::new(),
        blocks: vec!["minecraft:stone".to_owned()],
        ..Group::default()
    });
    c.groups.push(Group {
        name: "has space".to_owned(),
        blocks: vec!["minecraft:stone".to_owned()],
        ..Group::default()
    });
    c.groups.push(Group {
        name: "hollow".to_owned(),
        ..Group::default()
    });
    let w = c.validate(&r);
    assert!(has(&w, "duplicate group name"), "{w:?}");
    assert!(has(&w, "empty name"), "{w:?}");
    assert!(has(&w, "whitespace"), "{w:?}");
    assert!(has(&w, "'hollow' has no blocks"), "{w:?}");
    assert_eq!(w.len(), 4, "{w:?}");
}

#[test]
fn bad_ranges_warn_in_validate() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.settings.search_radius = 8;
    c.settings.max_chain = 0;
    c.enchant_max_level = 0;
    c.client_overrides.delay = Some(0);
    c.groups[0].overrides.search_radius = Some(0);
    let w = c.validate(&r);
    assert_eq!(w.len(), 5, "{w:?}");
    assert!(has(&w, "`searchRadius`") && has(&w, "`maxChain`"));
    assert!(has(&w, "enchantMaxLevel"));
    assert!(has(&w, "client: override `delay`"));
    assert!(has(&w, "group 'ores': override `searchRadius`"));
}

#[test]
fn validate_does_not_modify_the_config() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.settings.search_radius = 8;
    let before = c.clone();
    let _ = c.validate(&r);
    assert_eq!(c, before);
}

#[test]
fn validate_messages_clip_hostile_names() {
    let r = FakeRegistry::sample();
    let mut c = valid_config();
    c.blocks.push(format!("{}\n\u{7}", "z".repeat(5000)));
    c.groups[0].name = format!("{}\n", "n".repeat(5000));
    let w = c.validate(&r);
    assert!(!w.is_empty());
    for m in &w {
        assert!(
            m.len() < 300 && !m.contains('\n') && !m.contains('\u{7}'),
            "{m}"
        );
    }
}

#[test]
fn validate_caps_warnings() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.blocks = (0..1000).map(|i| format!("minecraft:x{i}")).collect();
    let w = c.validate(&r);
    assert_eq!(w.len(), MAX_WARNINGS + 1);
}

#[test]
fn validate_never_panics_on_random_configs() {
    let r = FakeRegistry::sample();
    let mut rng = Rng(99);
    for _ in 0..300 {
        let mut c = Config::default();
        for _ in 0..rng.below(6) {
            c.blocks.push(rng.text(3));
        }
        for _ in 0..rng.below(4) {
            c.groups.push(Group {
                name: rng.text(2),
                blocks: (0..rng.below(3)).map(|_| rng.text(2)).collect(),
                tools: (0..rng.below(3)).map(|_| rng.text(2)).collect(),
                ..Group::default()
            });
        }
        let _ = c.validate(&r);
    }
}

// --------------------------------------------------------------- config.toml

#[test]
fn default_config_matches_the_defaults_exactly() {
    assert_eq!(
        PluginConfig::parse(DEFAULT_CONFIG).unwrap(),
        PluginConfig::default()
    );
    let (c, w) = PluginConfig::parse_checked(DEFAULT_CONFIG).unwrap();
    assert_eq!(c, PluginConfig::default());
    assert!(w.is_empty(), "{w:?}");
    assert!(PluginConfig::default().validate().is_empty());
}

#[test]
fn default_config_is_commented() {
    let comments = DEFAULT_CONFIG
        .lines()
        .filter(|l| l.trim_start().starts_with('#'))
        .count();
    assert!(comments >= 12, "{comments}");
    for key in [
        "language",
        "blocks_per_tick",
        "global_blocks_per_tick",
        "mspt_brake",
        "interval_ticks",
        "max_blocks",
        "highlight_block",
        "data_key",
        "lore",
    ] {
        assert!(DEFAULT_CONFIG.contains(key), "{key}");
    }
}

#[test]
fn empty_config_is_all_defaults() {
    assert_eq!(PluginConfig::parse("").unwrap(), PluginConfig::default());
    assert_eq!(
        PluginConfig::parse("# only a comment\n").unwrap(),
        PluginConfig::default()
    );
    let (c, w) = PluginConfig::parse_checked("").unwrap();
    assert_eq!(c, PluginConfig::default());
    assert!(w.is_empty());
}

#[test]
fn partial_config_keeps_other_defaults() {
    let (c, w) = PluginConfig::parse_checked("[engine]\nblocks_per_tick = 4\n").unwrap();
    assert_eq!(c.engine.blocks_per_tick, 4);
    assert_eq!(c.engine.global_blocks_per_tick, 256);
    assert_eq!(c.preview, PreviewConfig::default());
    assert!(w.is_empty());
}

#[test]
fn integer_mspt_brake_is_accepted() {
    let c = PluginConfig::parse("[engine]\nmspt_brake = 50\n").unwrap();
    assert!((c.engine.mspt_brake - 50.0).abs() < f64::EPSILON);
}

#[test]
fn unknown_toml_keys_warn_but_load() {
    let (c, w) = PluginConfig::parse_checked(
        "colour = 1\nmetrics = true\nlanguage = \"de\"\n[engine]\nblocks_per_tick = 2\nturbo = true\n[preview]\nglow = 1\n[enchant]\nx = 1\n[extra]\na = 1\n",
    )
    .unwrap();
    assert_eq!(c.language, "de");
    assert_eq!(c.engine.blocks_per_tick, 2);
    assert_eq!(w.len(), 5, "{w:?}");
    for needle in [
        "`colour`",
        "`engine.turbo`",
        "`preview.glow`",
        "`enchant.x`",
        "`extra`",
    ] {
        assert!(has(&w, needle), "{needle}: {w:?}");
    }
    assert!(!has(&w, "metrics"));
}

#[test]
fn wrong_toml_types_are_errors() {
    for t in [
        "language = 5",
        "[engine]\nblocks_per_tick = \"many\"",
        "[engine]\nblocks_per_tick = -1",
        "[engine]\nblocks_per_tick = 4294967296",
        "[preview]\nenabled = \"yes\"",
        "engine = 1",
        "[engine\n",
        "= 1",
        "\u{0}",
    ] {
        assert!(PluginConfig::parse(t).is_err(), "{t:?}");
        assert!(PluginConfig::parse_checked(t).is_err(), "{t:?}");
    }
}

#[test]
fn out_of_range_values_are_clamped_with_warnings() {
    let (c, w) = PluginConfig::parse_checked(
        "language = \"fr\"\n[engine]\nblocks_per_tick = 1000\nglobal_blocks_per_tick = 0\nmspt_brake = -5.0\n[preview]\ninterval_ticks = 0\nmax_blocks = 99999\nhighlight_block = \"Glass Block\"\n[enchant]\ndata_key = \"nocolon\"\n",
    )
    .unwrap();
    assert_eq!(c.language, "auto");
    assert_eq!(c.engine.blocks_per_tick, EngineConfig::HARD_CAP);
    assert_eq!(c.engine.global_blocks_per_tick, 1);
    assert_eq!(c.engine.mspt_brake, 40.0);
    assert_eq!(c.preview.interval_ticks, 1);
    assert_eq!(c.preview.max_blocks, 1024);
    assert_eq!(c.preview.highlight_block, "minecraft:glass");
    assert_eq!(c.enchant.data_key, "soulshale_veinminer:level");
    assert_eq!(w.len(), 8, "{w:?}");
    assert!(PluginConfig::default().clone().normalize().is_empty());
}

#[test]
fn validate_reports_without_changing() {
    let mut c = PluginConfig::default();
    c.engine.blocks_per_tick = 0;
    c.language = "xx".to_owned();
    let before = c.clone();
    assert_eq!(c.validate().len(), 2);
    assert_eq!(c, before);
}

#[test]
fn mspt_brake_edge_values() {
    for (v, ok) in [
        (f64::NAN, false),
        (f64::INFINITY, false),
        (f64::NEG_INFINITY, false),
        (0.0, false),
        (-1.0, false),
        (0.5, false),
        (1.0, true),
        (40.0, true),
        (1000.0, true),
        (1000.5, false),
        (1e300, false),
    ] {
        let mut c = PluginConfig::default();
        c.engine.mspt_brake = v;
        let w = c.normalize();
        assert_eq!(w.is_empty(), ok, "{v}: {w:?}");
        assert!(c.engine.mspt_brake.is_finite() && (1.0..=1000.0).contains(&c.engine.mspt_brake));
    }
}

#[test]
fn highlight_block_may_be_empty_for_particles() {
    let mut c = PluginConfig::default();
    c.preview.highlight_block = String::new();
    assert!(c.normalize().is_empty());
    assert!(c.preview.highlight_block.is_empty());
}

#[test]
fn language_is_case_and_space_tolerant() {
    for (v, want) in [("EN", "en"), (" de ", "de"), ("Auto", "auto")] {
        let mut c = PluginConfig::default();
        c.language = v.to_owned();
        assert!(c.normalize().is_empty(), "{v}");
        assert_eq!(c.language, want);
    }
    let mut c = PluginConfig::default();
    c.language = String::new();
    assert_eq!(c.normalize().len(), 1);
    assert_eq!(c.language, "auto");
}

#[test]
fn normalized_config_is_always_in_range_property() {
    let mut rng = Rng(2024);
    let nums = [
        0u32,
        1,
        2,
        63,
        64,
        65,
        200,
        201,
        1024,
        1025,
        4096,
        4097,
        u32::MAX,
    ];
    let floats = [
        f64::NAN,
        f64::INFINITY,
        -1.0,
        0.0,
        0.1,
        1.0,
        40.0,
        1000.0,
        1e9,
    ];
    let strs = [
        "",
        "en",
        "de",
        "auto",
        "x",
        "minecraft:glass",
        "a:b/c",
        "A:b",
        "nocolon",
        "\n",
    ];
    for _ in 0..2000 {
        let mut c = PluginConfig::default();
        let n = |rng: &mut Rng| nums[rng.below(nums.len() as u64) as usize];
        c.engine.blocks_per_tick = n(&mut rng);
        c.engine.global_blocks_per_tick = n(&mut rng);
        c.engine.mspt_brake = floats[rng.below(floats.len() as u64) as usize];
        c.preview.interval_ticks = n(&mut rng);
        c.preview.max_blocks = n(&mut rng);
        c.preview.highlight_block = strs[rng.below(strs.len() as u64) as usize].to_owned();
        c.enchant.data_key = strs[rng.below(strs.len() as u64) as usize].to_owned();
        c.language = strs[rng.below(strs.len() as u64) as usize].to_owned();
        let w = c.normalize();
        assert!(c.normalize().is_empty(), "not idempotent: {w:?}");
        assert!((1..=64).contains(&c.engine.blocks_per_tick));
        assert!((1..=4096).contains(&c.engine.global_blocks_per_tick));
        assert!((1..=200).contains(&c.preview.interval_ticks));
        assert!((1..=1024).contains(&c.preview.max_blocks));
        assert!(matches!(c.language.as_str(), "en" | "de" | "auto"));
    }
}

#[test]
fn plugin_config_serializes_back_to_toml() {
    let text = toml::to_string(&PluginConfig::default()).unwrap();
    assert_eq!(PluginConfig::parse(&text).unwrap(), PluginConfig::default());
}
