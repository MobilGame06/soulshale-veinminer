//! Edge-case probes of the model, the store, the commands and the messages (area C).

#![allow(clippy::field_reassign_with_default)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use crate::commands::*;
use crate::lang::{Lang, Msg, msg, slots, template};
use crate::model::*;
use crate::registry::FakeRegistry;
use crate::store;

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "vein-edgec-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn listing(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

// ---- model: settings keys with wrong types ----

#[test]
fn every_setting_key_with_a_wrong_json_type_is_an_error_not_a_panic() {
    for key in SETTING_KEYS {
        for bad in [
            "\"x\"", "[]", "{}", "null", "[1]", "-1", "1.5", "true", "1e999",
        ] {
            let text = format!("{{\"settings\":{{\"{key}\":{bad}}}}}");
            let _ = Config::parse_settings_json(&text);
        }
    }
}

#[test]
fn numeric_keys_reject_strings_and_fractions_in_json() {
    for key in [
        "cooldown",
        "delay",
        "maxChain",
        "searchRadius",
        "minEnchantLevel",
    ] {
        for bad in ["\"5\"", "1.5", "-1", "true", "null", "4294967296"] {
            let text = format!("{{\"settings\":{{\"{key}\":{bad}}}}}");
            assert!(
                Config::parse_settings_json(&text).is_err(),
                "{key}={bad} should be refused"
            );
        }
    }
}

#[test]
fn float_keys_are_clamped_not_trusted() {
    for (v, want) in [("-5.0", 0.0), ("1e300", MAX_FLOAT_SETTING), ("2.5", 2.5)] {
        let text =
            format!("{{\"settings\":{{\"miningSpeedModifier\":{v},\"hungerPerBlock\":{v}}}}}");
        let (c, _) = Config::parse_settings_json(&text).unwrap();
        assert_eq!(c.settings.mining_speed_modifier, want, "{v}");
        assert_eq!(c.settings.hunger_per_block, want, "{v}");
    }
}

#[test]
fn huge_and_zero_values_in_files_are_clamped() {
    let text = r#"{"settings":{"delay":0,"maxChain":0,"searchRadius":0}}"#;
    let (c, w) = Config::parse_settings_json(text).unwrap();
    assert_eq!(
        (
            c.settings.delay,
            c.settings.max_chain,
            c.settings.search_radius
        ),
        (1, 1, 1)
    );
    assert_eq!(w.len(), 3, "{w:?}");
    let text = r#"{"settings":{"delay":4000000000,"searchRadius":4000000000},"enchantMaxLevel":4000000000}"#;
    let (c, _) = Config::parse_settings_json(text).unwrap();
    assert_eq!(c.settings.delay, MAX_DELAY);
    assert_eq!(c.settings.search_radius, MAX_SEARCH_RADIUS);
    assert_eq!(c.enchant_max_level, MAX_ENCHANT_LEVEL);
    let (c, _) = Config::parse_settings_json(r#"{"enchantMaxLevel":0}"#).unwrap();
    assert_eq!(c.enchant_max_level, 1);
}

#[test]
fn duplicate_json_keys_do_not_panic() {
    let text = r#"{"settings":{"cooldown":5,"cooldown":6},"enabled":false,"enabled":true}"#;
    let _ = Config::parse_settings_json(text);
    let text = r#"{"settings":{"durabilityDecrease":false,"decreaseDurability":true}}"#;
    let _ = Config::parse_settings_json(text);
}

#[test]
fn empty_and_whitespace_files() {
    assert!(Config::parse_settings_json("").is_err());
    assert!(Config::parse_settings_json("   \n").is_err());
    assert!(Config::parse_settings_json("{}").unwrap().0 == Config::default());
    assert!(Config::parse_settings_json("[]").is_err());
    assert!(Config::parse_settings_json("null").is_err());
    assert!(Config::parse_settings_json("\u{feff}{}").is_ok());
    assert!(Config::parse_settings_json("\u{feff}\u{feff}{}").is_err());
    assert!(Config::parse_groups_json("").is_err());
    assert!(Config::parse_groups_json("\u{feff}[]").is_ok());
    assert!(Config::parse_groups_json("null").is_err());
    assert!(Config::parse_groups_json("5").is_err());
    assert!(Config::parse_groups_json("{}").unwrap().0.is_empty());
}

#[test]
fn json_comments_and_trailing_commas_are_errors() {
    assert!(Config::parse_settings_json("{/*c*/}").is_err());
    assert!(Config::parse_settings_json("{\"enabled\":true,}").is_err());
    assert!(Config::parse_settings_json("// x\n{}").is_err());
}

#[test]
fn oversized_text_is_refused_exactly_at_the_limit() {
    let at = format!("{{\"blocks\":[\"{}\"]}}", "a".repeat(MAX_FILE_BYTES - 15));
    assert_eq!(at.len(), MAX_FILE_BYTES);
    assert!(Config::parse_settings_json(&at).is_ok());
    let over = format!("{at} ");
    assert!(Config::parse_settings_json(&over).is_err());
    assert!(PluginConfig::parse(&"#".repeat(MAX_FILE_BYTES + 1)).is_err());
    assert!(PluginConfig::parse_checked(&"#".repeat(MAX_FILE_BYTES + 1)).is_err());
}

#[test]
fn deeply_nested_json_does_not_overflow_the_stack() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(Config::parse_settings_json(&deep).is_err());
    assert!(Config::parse_groups_json(&deep).is_err());
}

#[test]
fn unknown_keys_warn_with_their_scope_and_hostile_names_are_clipped() {
    let long = "k".repeat(500);
    let text = format!(
        "{{\"{long}\":1,\"settings\":{{\"bad\\u0007key\":1}},\"clientOverrides\":{{\"autoUpdate\":true}}}}"
    );
    let (_, w) = Config::parse_settings_json(&text).unwrap();
    assert_eq!(w.len(), 3, "{w:?}");
    assert!(w.iter().all(|x| x.len() < 200), "{w:?}");
    assert!(w.iter().all(|x| !x.contains('\u{7}')), "{w:?}");
}

#[test]
fn warnings_are_capped() {
    let fields: Vec<String> = (0..200).map(|i| format!("\"u{i}\":1")).collect();
    let text = format!("{{{}}}", fields.join(","));
    let (_, w) = Config::parse_settings_json(&text).unwrap();
    assert_eq!(w.len(), 26);
    assert!(w.last().unwrap().contains("175 more"), "{w:?}");
}

// ---- model: value parsing ----

#[test]
fn value_parsing_boundaries() {
    let mut s = Settings::default();
    let p = |s: &mut Settings, k: &str, v: &str| parse_settings_value(s, k, v);
    assert_eq!(p(&mut s, "cooldown", "0").unwrap(), "0");
    assert_eq!(p(&mut s, "cooldown", "4294967295").unwrap(), "4294967295");
    assert!(p(&mut s, "cooldown", "4294967296").is_err());
    assert!(p(&mut s, "cooldown", "+5").is_err());
    assert!(p(&mut s, "cooldown", "-0").is_err());
    assert!(p(&mut s, "cooldown", "").is_err());
    assert!(p(&mut s, "cooldown", "-").is_err());
    assert!(p(&mut s, "cooldown", "5 5").is_err());
    assert!(p(&mut s, "cooldown", "\u{663}").is_err());
    assert!(p(&mut s, "cooldown", "1_000").is_err());
    assert_eq!(p(&mut s, "cooldown", "  007 ").unwrap(), "7");
    assert!(p(&mut s, "delay", "201").is_err());
    assert!(p(&mut s, "delay", "200").is_ok());
    assert!(p(&mut s, "delay", "0").is_err());
    assert!(p(&mut s, "maxChain", "0").is_err());
    assert!(p(&mut s, "searchRadius", "6").is_err());
    assert!(p(&mut s, "searchRadius", "0").is_err());
    assert!(p(&mut s, "minEnchantLevel", "0").is_ok());
    for bad in [
        "nan", "NaN", "inf", "-inf", "infinity", "1e999", "-1", "-0.5", "abc", "", "1,5",
        "\u{ff11}",
    ] {
        assert!(p(&mut s, "hungerPerBlock", bad).is_err(), "{bad:?}");
    }
    assert_eq!(p(&mut s, "hungerPerBlock", "-0").unwrap(), "0");
    assert_eq!(p(&mut s, "hungerPerBlock", "-0.0").unwrap(), "0");
    assert_eq!(p(&mut s, "hungerPerBlock", "1e6").unwrap(), "1000000");
    assert!(p(&mut s, "hungerPerBlock", "1000000.0001").is_err());
    assert_eq!(p(&mut s, "miningSpeedModifier", ".5").unwrap(), "0.5");
    assert_eq!(
        p(&mut s, "miningSpeedModifier", "1e-7").unwrap(),
        "0.0000001"
    );
    for bad in ["yes", "1", "0", "ON!", "", "inverted"] {
        assert!(p(&mut s, "metrics", bad).is_err(), "{bad:?}");
    }
    assert!(p(&mut s, "mustSneak", "1").is_err());
    assert!(p(&mut s, "mustSneak", "INVERTED").is_ok());
}

#[test]
fn failed_parse_leaves_settings_untouched() {
    let mut s = Settings::default();
    let before = s.clone();
    assert!(parse_settings_value(&mut s, "cooldown", "x").is_err());
    assert!(parse_settings_value(&mut s, "nope", "1").is_err());
    assert_eq!(s, before);
}

#[test]
fn unknown_key_errors_are_clipped_and_clean() {
    let mut s = Settings::default();
    let e = parse_settings_value(&mut s, &"x\u{7}".repeat(100), "1").unwrap_err();
    match e {
        SettingError::UnknownKey(k) => {
            assert!(k.chars().count() <= 51);
            assert!(!k.contains('\u{7}'));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn setting_text_round_trips_for_every_key() {
    let mut s = Settings::default();
    for key in SETTING_KEYS {
        let text = get_setting_text(&s, key).unwrap();
        let mut again = Settings::default();
        assert_eq!(
            parse_settings_value(&mut again, key, &text).unwrap(),
            text,
            "{key}"
        );
        assert_eq!(again, s, "{key}");
    }
    s.metrics = true;
    assert_eq!(get_setting_text(&s, "METRICS").unwrap(), "on");
    assert!(get_setting_text(&s, "").is_none());
}

// ---- overrides ----

#[test]
fn overrides_refuse_global_only_keys_and_unknown_keys() {
    let mut o = Overrides::default();
    assert!(matches!(
        o.set("autoUpdate", "on"),
        Err(SettingError::NotOverridable(_))
    ));
    assert!(matches!(
        o.set("metrics", "on"),
        Err(SettingError::NotOverridable(_))
    ));
    assert!(matches!(
        o.set("zzz", "on"),
        Err(SettingError::UnknownKey(_))
    ));
    assert!(matches!(
        o.unset("autoUpdate"),
        Err(SettingError::NotOverridable(_))
    ));
    assert!(o.is_empty());
    assert_eq!(o.set("DECREASEDURABILITY", "off").unwrap(), "off");
    assert_eq!(o.durability_decrease, Some(false));
    assert!(o.unset("durabilityDecrease").unwrap());
    assert!(!o.unset("durabilityDecrease").unwrap());
    assert!(o.is_empty());
}

#[test]
fn overrides_apply_and_entries_agree() {
    let mut o = Overrides::default();
    for key in OVERRIDABLE_KEYS {
        let v = match *key {
            "mustSneak" => "inverted",
            "needCorrectTool"
            | "permissionRestricted"
            | "mergeItemDrops"
            | "durabilityDecrease"
            | "separateGroupMining" => "off",
            "miningSpeedModifier" | "hungerPerBlock" => "2.5",
            _ => "3",
        };
        o.set(key, v).unwrap_or_else(|e| panic!("{key}: {e:?}"));
    }
    assert_eq!(o.entries().len(), OVERRIDABLE_KEYS.len());
    let mut s = Settings::default();
    o.apply_to(&mut s);
    for (k, v) in o.entries() {
        assert_eq!(get_setting_text(&s, k).unwrap(), v, "{k}");
    }
}

#[test]
fn override_json_nulls_mean_unset_and_wrong_types_error() {
    let g = r#"{"groups":[{"name":"a","blocks":["minecraft:stone"],"overrides":{"cooldown":null,"delay":3}}]}"#;
    let (groups, _) = Config::parse_groups_json(g).unwrap();
    assert_eq!(groups[0].overrides.cooldown, None);
    assert_eq!(groups[0].overrides.delay, Some(3));
    let bad = r#"{"groups":[{"name":"a","overrides":{"cooldown":"x"}}]}"#;
    assert!(Config::parse_groups_json(bad).is_err());
    let hostile = r#"{"groups":[{"name":"a","overrides":{"searchRadius":99,"maxChain":0,"hungerPerBlock":-3}}]}"#;
    let (groups, w) = Config::parse_groups_json(hostile).unwrap();
    assert_eq!(groups[0].overrides.search_radius, Some(5));
    assert_eq!(groups[0].overrides.max_chain, Some(1));
    assert_eq!(groups[0].overrides.hunger_per_block, Some(0.0));
    assert_eq!(w.len(), 3, "{w:?}");
}

// ---- groups ----

#[test]
fn group_files_with_odd_shapes() {
    assert!(Config::parse_groups_json(r#"{"groups":5}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":null}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":[1]}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":[{"name":5}]}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":[{"blocks":"a"}]}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":[{"created":-1}]}"#).is_err());
    assert!(Config::parse_groups_json(r#"{"groups":[{"created":1.5}]}"#).is_err());
    let (g, _) = Config::parse_groups_json(r#"{"groups":[{}]}"#).unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].name, "");
}

#[test]
fn validate_flags_bad_group_names_and_entries() {
    let mut c = Config::default();
    let mk = |name: &str, blocks: &[&str]| Group {
        name: name.to_owned(),
        blocks: blocks.iter().map(|b| (*b).to_owned()).collect(),
        ..Group::default()
    };
    c.groups = vec![
        mk("", &["minecraft:stone"]),
        mk("   ", &["minecraft:stone"]),
        mk("two words", &["minecraft:stone"]),
        mk("Dup", &["minecraft:stone"]),
        mk("dUP", &["minecraft:stone"]),
        mk("tab\tname", &["minecraft:stone"]),
        mk("empty", &[]),
        mk(
            "uni",
            &[
                "minecraft:stone",
                "minecraft:stone",
                "",
                "#",
                "#nope",
                "nope:x",
            ],
        ),
        mk("\u{65e5}\u{672c}", &["minecraft:stone"]),
    ];
    let reg = FakeRegistry::default().with_block("minecraft:stone");
    let w = c.validate(&reg);
    let all = w.join("\n");
    assert!(all.contains("empty name"), "{all}");
    assert!(all.contains("duplicate group name"), "{all}");
    assert!(all.contains("whitespace"), "{all}");
    assert!(all.contains("has no blocks"), "{all}");
    assert!(all.contains("duplicate entry"), "{all}");
    assert!(all.contains("empty entry"), "{all}");
    assert!(all.contains("unknown block tag"), "{all}");
    assert!(all.contains("unknown block `nope:x`"), "{all}");
}

#[test]
fn group_lookup_is_case_insensitive_and_ascii_only() {
    let mut c = Config::default();
    c.groups = vec![
        Group {
            name: "Ores".into(),
            ..Group::default()
        },
        Group {
            name: "\u{c4}x".into(),
            ..Group::default()
        },
    ];
    assert!(c.group("ORES").is_some());
    assert!(c.group("oRES").is_some());
    assert!(c.group("\u{e4}x").is_none());
    assert!(c.group("\u{c4}x").is_some());
    assert!(c.group("").is_none());
}

#[test]
fn validate_of_a_huge_config_is_capped() {
    let mut c = Config::default();
    c.blocks = (0..5000).map(|i| format!("bad{i}")).collect();
    let w = c.validate(&FakeRegistry::default());
    assert_eq!(w.len(), 26);
}

// ---- config.toml ----

#[test]
fn toml_wrong_types_error_and_do_not_panic() {
    for text in [
        "language = 5",
        "[engine]\nblocks_per_tick = \"8\"",
        "[engine]\nblocks_per_tick = -1",
        "[engine]\nblocks_per_tick = 4294967296",
        "[engine]\nmspt_brake = \"x\"",
        "[preview]\nenabled = 1",
        "[preview]\nhighlight_block = 5",
        "engine = 5",
        "[enchant]\nlore = \"yes\"",
        "\u{feff}language = \"de\"\n\u{feff}",
    ] {
        assert!(PluginConfig::parse_checked(text).is_err(), "{text:?}");
    }
    assert!(PluginConfig::parse_checked("\u{feff}language = \"de\"").is_ok());
}

#[test]
fn toml_numeric_edge_values_are_normalized() {
    let text = "[engine]\nmspt_brake = nan\n[preview]\ninterval_ticks = 0\nmax_blocks = 4000000000";
    let (c, w) = PluginConfig::parse_checked(text).unwrap();
    assert_eq!(c.engine.mspt_brake, 40.0);
    assert_eq!(c.preview.interval_ticks, 1);
    assert_eq!(c.preview.max_blocks, 1024);
    assert_eq!(w.len(), 3, "{w:?}");
    let (c, _) = PluginConfig::parse_checked("[engine]\nmspt_brake = inf").unwrap();
    assert_eq!(c.engine.mspt_brake, 40.0);
    let (c, _) = PluginConfig::parse_checked("[engine]\nmspt_brake = -5.0").unwrap();
    assert_eq!(c.engine.mspt_brake, 40.0);
    let (c, _) = PluginConfig::parse_checked("[engine]\nmspt_brake = 5000.0").unwrap();
    assert_eq!(c.engine.mspt_brake, 1000.0);
}

#[test]
fn toml_integer_mspt_brake_is_accepted() {
    // `mspt_brake = 50` is natural to type; a TOML integer must not be refused.
    let (c, _) = PluginConfig::parse_checked("[engine]\nmspt_brake = 50").unwrap();
    assert_eq!(c.engine.mspt_brake, 50.0);
}

#[test]
fn toml_strings_are_checked() {
    let (c, w) = PluginConfig::parse_checked("language = \"  DE \"").unwrap();
    assert_eq!(c.language, "de");
    assert!(w.is_empty());
    let (c, w) = PluginConfig::parse_checked("language = \"\u{65e5}\u{672c}\"").unwrap();
    assert_eq!(c.language, "auto");
    assert_eq!(w.len(), 1);
    let (c, _) = PluginConfig::parse_checked("[preview]\nhighlight_block = \"\"").unwrap();
    assert_eq!(c.preview.highlight_block, "");
    for bad in [
        "Minecraft:Glass",
        "glass",
        "minecraft:",
        ":x",
        "a b:c",
        "minecraft:gl\u{e4}ss",
        "a:b:c",
    ] {
        let text = format!("[preview]\nhighlight_block = \"{bad}\"");
        let (c, w) = PluginConfig::parse_checked(&text).unwrap();
        assert_eq!(c.preview.highlight_block, "minecraft:glass", "{bad}");
        assert_eq!(w.len(), 1, "{bad}");
    }
    let (c, _) = PluginConfig::parse_checked("[enchant]\ndata_key = \"\"").unwrap();
    assert_eq!(c.enchant.data_key, "soulshale_veinminer:level");
}

#[test]
fn toml_unknown_keys_warn_per_section() {
    let text = "foo = 1\nmetrics = true\n[engine]\nbar = 2\n[preview]\nbaz = 3\n[enchant]\nqux = 4";
    let (_, w) = PluginConfig::parse_checked(text).unwrap();
    assert_eq!(w.len(), 4, "{w:?}");
}

#[test]
fn toml_duplicate_keys_error() {
    assert!(PluginConfig::parse_checked("language = \"en\"\nlanguage = \"de\"").is_err());
    assert!(PluginConfig::parse_checked("[engine]\n[engine]").is_err());
}

#[test]
fn toml_empty_file_is_the_default() {
    let (c, w) = PluginConfig::parse_checked("").unwrap();
    assert_eq!(c, PluginConfig::default());
    assert!(w.is_empty());
    assert_eq!(
        PluginConfig::parse("# only a comment").unwrap(),
        PluginConfig::default()
    );
}

#[test]
fn default_config_text_has_no_warnings_and_matches_the_defaults() {
    let (c, w) = PluginConfig::parse_checked(DEFAULT_CONFIG).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(c, PluginConfig::default());
    assert!(PluginConfig::default().validate().is_empty());
}

// ---- clip ----

#[test]
fn clip_handles_unicode_and_controls() {
    assert_eq!(clip(""), "");
    assert_eq!(clip("a\nb\u{0}c"), "a?b?c");
    assert_eq!(clip(&"x".repeat(48)), "x".repeat(48));
    assert_eq!(clip(&"x".repeat(49)), format!("{}...", "x".repeat(48)));
    assert_eq!(clip(&"\u{1f600}".repeat(60)).chars().count(), 51);
}

// ---- store ----

#[test]
fn store_truncated_and_wrong_typed_files_are_quarantined_once() {
    for (i, content) in [
        "{\"settings\":{\"cooldown\":",
        "[1,2",
        "{\"settings\":5}",
        "\u{0}\u{0}\u{0}",
    ]
    .iter()
    .enumerate()
    {
        let d = Tmp::new(&format!("quar{i}"));
        fs::write(d.0.join(store::SETTINGS_FILE), content).unwrap();
        let l = store::load(&d.0);
        assert_eq!(l.config, Config::default(), "{content:?}");
        assert_eq!(l.notes.len(), 1, "{content:?}");
        let names = listing(&d.0);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("settings.json.corrupt-"), "{names:?}");
        assert_eq!(fs::read_to_string(d.0.join(&names[0])).unwrap(), *content);
    }
}

#[test]
fn store_invalid_utf8_and_huge_files_are_quarantined() {
    let d = Tmp::new("utf8");
    fs::write(d.0.join(store::GROUPS_FILE), [0xff, 0xfe, 0x00]).unwrap();
    let l = store::load(&d.0);
    assert!(l.notes[0].contains("UTF-8"), "{:?}", l.notes);
    assert!(
        store::load_strict(&d.0).is_ok(),
        "moved aside, so now missing"
    );
    let d = Tmp::new("huge");
    fs::write(
        d.0.join(store::SETTINGS_FILE),
        vec![b' '; MAX_FILE_BYTES + 1],
    )
    .unwrap();
    let e = store::load_strict(&d.0).unwrap_err();
    assert_eq!(e.len(), 1);
    assert!(e[0].contains("too large"), "{e:?}");
    assert!(
        d.0.join(store::SETTINGS_FILE).exists(),
        "strict load never moves files"
    );
}

#[test]
fn store_quarantine_names_never_collide() {
    let d = Tmp::new("collide");
    for _ in 0..5 {
        fs::write(d.0.join(store::SETTINGS_FILE), "{broken").unwrap();
        let l = store::load(&d.0);
        assert!(l.notes[0].contains("moved it to"), "{:?}", l.notes);
    }
    let names = listing(&d.0);
    assert_eq!(names.len(), 5, "{names:?}");
}

#[test]
fn store_empty_file_is_reported_not_silently_defaulted() {
    let d = Tmp::new("empty");
    fs::write(d.0.join(store::SETTINGS_FILE), "").unwrap();
    let l = store::load(&d.0);
    assert_eq!(l.notes.len(), 1, "{:?}", l.notes);
}

#[test]
fn store_a_directory_in_place_of_a_file_does_not_panic() {
    let d = Tmp::new("dirfile");
    fs::create_dir(d.0.join(store::SETTINGS_FILE)).unwrap();
    let l = store::load(&d.0);
    assert_eq!(l.config, Config::default());
    assert_eq!(l.notes.len(), 1, "{:?}", l.notes);
    assert!(store::load_strict(&d.0).is_err());
    assert!(store::save(&d.0, &Config::default()).is_err());
    let (p, notes) = store::load_players(&d.0);
    assert!(p.is_empty() && notes.is_empty());
    fs::create_dir(d.0.join(store::PLAYERS_FILE)).unwrap();
    let (p, notes) = store::load_players(&d.0);
    assert!(p.is_empty());
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[test]
fn store_save_failure_leaves_no_temp_files() {
    let d = Tmp::new("tmpclean");
    fs::create_dir(d.0.join(store::SETTINGS_FILE)).unwrap();
    assert!(store::save(&d.0, &Config::default()).is_err());
    let names = listing(&d.0);
    assert!(names.iter().all(|n| !n.contains(".tmp-")), "{names:?}");
}

#[test]
fn store_save_into_a_file_path_fails_cleanly() {
    let d = Tmp::new("notdir");
    let file = d.0.join("plain");
    fs::write(&file, "x").unwrap();
    assert!(store::save(&file, &Config::default()).is_err());
    assert!(store::save_players(&file, &HashMap::new()).is_err());
}

#[test]
fn store_save_creates_missing_parents_and_is_idempotent() {
    let d = Tmp::new("mkdir");
    let nested = d.0.join("a").join("b");
    let mut c = Config::default();
    c.groups.push(Group {
        name: "g".into(),
        blocks: vec!["minecraft:stone".into()],
        ..Group::default()
    });
    store::save(&nested, &c).unwrap();
    store::save(&nested, &c).unwrap();
    assert_eq!(listing(&nested), ["default_groups.json", "settings.json"]);
    let l = store::load(&nested);
    assert_eq!(l.config, c);
    assert!(l.notes.is_empty());
}

#[test]
fn store_concurrent_saves_never_leave_a_torn_file() {
    let d = Tmp::new("conc");
    let dir = d.0.clone();
    let mut handles = Vec::new();
    for t in 0..8u32 {
        let dir = dir.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..25u32 {
                let mut c = Config::default();
                c.settings.max_chain = 1 + t * 100 + i;
                // On Windows a rename onto a file that is being read can fail; that is fine as
                // long as the final state is whole.
                let _ = store::save(&dir, &c);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let strict = store::load_strict(&d.0).unwrap();
    assert!(strict.config.settings.max_chain >= 1);
    let names = listing(&d.0);
    assert!(names.iter().all(|n| !n.contains(".tmp-")), "{names:?}");
}

#[test]
fn players_file_edge_cases() {
    let d = Tmp::new("players");
    let write = |t: &str| fs::write(d.0.join(store::PLAYERS_FILE), t).unwrap();
    write(
        r#"{"players":{"not-a-uuid":{"enabled":false},"00000000-0000-0000-0000-000000000001":{"enabled":false},"00000000-0000-0000-0000-000000000002":{}}}"#,
    );
    let (p, notes) = store::load_players(&d.0);
    assert_eq!(p.len(), 1);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("ignored 1 entry"), "{notes:?}");
    write(r#"{"players":[]}"#);
    let (p, notes) = store::load_players(&d.0);
    assert!(p.is_empty());
    assert!(notes[0].contains("unusable"), "{notes:?}");
    write("");
    let (_, notes) = store::load_players(&d.0);
    assert_eq!(notes.len(), 1);
    write("{}");
    let (p, notes) = store::load_players(&d.0);
    assert!(p.is_empty() && notes.is_empty());
}

#[test]
fn players_file_with_bom_is_accepted() {
    let d = Tmp::new("pbom");
    fs::write(
        d.0.join(store::PLAYERS_FILE),
        "\u{feff}{\"players\":{\"00000000-0000-0000-0000-000000000001\":{\"enabled\":false}}}",
    )
    .unwrap();
    let (p, notes) = store::load_players(&d.0);
    assert_eq!(p.len(), 1, "{notes:?}");
}

#[test]
fn players_save_load_round_trip_and_cap() {
    let d = Tmp::new("pcap");
    let mut m = HashMap::new();
    for i in 0..(store::MAX_PLAYER_ENTRIES as u128 + 50) {
        m.insert(
            i,
            store::Toggles {
                veinmining_off: true,
                preview_off: i % 2 == 0,
            },
        );
    }
    m.insert(u128::MAX, store::Toggles::default());
    store::save_players(&d.0, &m).unwrap();
    let (back, notes) = store::load_players(&d.0);
    assert_eq!(back.len(), store::MAX_PLAYER_ENTRIES);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(back.contains_key(&0) && !back.contains_key(&u128::MAX));
    assert_eq!(back[&0], m[&0]);
}

#[test]
fn players_all_default_saves_a_valid_empty_file() {
    let d = Tmp::new("pempty");
    store::save_players(&d.0, &HashMap::new()).unwrap();
    let (p, notes) = store::load_players(&d.0);
    assert!(p.is_empty() && notes.is_empty());
}

#[test]
fn uuid_text_round_trips_and_parse_is_strict() {
    for id in [
        0u128,
        1,
        u128::MAX,
        0x0123_4567_89ab_cdef_0123_4567_89ab_cdef,
    ] {
        assert_eq!(store::parse_uuid(&store::uuid_text(id)), Some(id));
    }
    assert_eq!(store::uuid_text(0), "00000000-0000-0000-0000-000000000000");
    assert_eq!(store::parse_uuid(&"F".repeat(32)), Some(u128::MAX));
    assert_eq!(store::parse_uuid(&"f".repeat(31)), None);
    assert_eq!(store::parse_uuid(&"f".repeat(33)), None);
    assert_eq!(store::parse_uuid(""), None);
    assert_eq!(store::parse_uuid(&"\u{e9}".repeat(16)), None);
    assert_eq!(store::parse_uuid(&format!("+{}", "f".repeat(31))), None);
    assert_eq!(store::parse_uuid(&format!("{} ", "f".repeat(31))), None);
}

// ---- lang ----

#[test]
fn all_messages_are_balanced_in_markup_and_start_clean() {
    for &m in Msg::ALL {
        for lang in [Lang::En, Lang::De] {
            let t = template(lang, m);
            assert_eq!(
                t.matches('<').count(),
                t.matches('>').count(),
                "{m:?} {lang:?}: {t}"
            );
            for tag in ["red", "green", "gray", "white", "gold", "yellow"] {
                assert_eq!(
                    t.matches(&format!("<{tag}>")).count(),
                    t.matches(&format!("</{tag}>")).count(),
                    "{m:?} {lang:?} {tag}: {t}"
                );
            }
            assert!(!t.contains('\u{a7}'), "{m:?}");
            assert!(!t.contains("  "), "{m:?} {lang:?} double space");
            assert_eq!(t, t.trim(), "{m:?}");
        }
    }
}

#[test]
fn en_and_de_share_the_same_tags_in_the_same_order() {
    let tags = |t: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = t;
        while let Some(i) = rest.find('<') {
            let Some(j) = rest[i..].find('>') else { break };
            out.push(rest[i..i + j + 1].to_owned());
            rest = &rest[i + j + 1..];
        }
        out
    };
    for &m in Msg::ALL {
        assert_eq!(
            tags(template(Lang::En, m)),
            tags(template(Lang::De, m)),
            "{m:?}"
        );
    }
}

#[test]
fn german_is_translated_where_it_should_be() {
    let neutral = [
        "SettingValue",
        "Failed",
        "ListEntry",
        "InfoTitle",
        "ReloadError",
        "HelpLine",
    ];
    for &m in Msg::ALL {
        if template(Lang::En, m) == template(Lang::De, m) {
            assert!(
                neutral.contains(&format!("{m:?}").as_str()),
                "{m:?} is not translated"
            );
        }
    }
}

#[test]
fn msg_never_panics_on_hostile_arguments() {
    let long = "x".repeat(100_000);
    let hostile = ["", "{}", "<", "\\", "\u{a7}c", "\u{0}", "\u{1f600}", &long];
    for &m in Msg::ALL {
        for lang in ["en", "de", "", "\u{1f600}", "DE"] {
            for h in hostile {
                let args = vec![h; slots(template(Lang::En, m))];
                let out = msg(lang, m, &args);
                assert!(!out.contains('\u{a7}'));
            }
        }
    }
}

#[test]
fn escaped_arguments_cannot_open_tags() {
    let out = msg("en", Msg::Failed, &["<click:run_command:/op x>hi"]);
    assert_eq!(out, "<red>\\<click:run_command:/op x>hi</red>");
    let out = msg("en", Msg::Failed, &["x\\"]);
    assert_eq!(out, "<red>x\\\\</red>");
}

// ---- commands: pure helpers ----

#[test]
fn spec_edge_cases() {
    for bad in [
        "#",
        "#:",
        "##x",
        "x:",
        ":x",
        "a:b:c",
        "a b",
        "\u{e4}",
        "\u{ff53}tone",
        "stone\u{0}",
        "\u{2029}",
        "stone[x=1]",
        "stone{x:1}",
        "",
        "   ",
    ] {
        assert!(normalize_spec(bad).is_err(), "{bad:?}");
    }
    assert_eq!(normalize_spec("STONE").unwrap(), "minecraft:stone");
    assert_eq!(normalize_spec("  #Logs ").unwrap(), "#minecraft:logs");
    assert_eq!(normalize_spec("mod:a/b/c").unwrap(), "mod:a/b/c");
    assert!(normalize_spec(&"a".repeat(MAX_SPEC_CHARS)).is_ok());
    assert!(normalize_spec(&"a".repeat(MAX_SPEC_CHARS + 1)).is_err());
    assert!(normalize_spec("a/b:c").is_err());
}

#[test]
fn spec_paths_with_empty_segments_are_refused() {
    for bad in [
        "minecraft:/",
        "minecraft:/x",
        "minecraft:x/",
        "minecraft:a//b",
        "/",
        "a/b/",
    ] {
        assert!(normalize_spec(bad).is_err(), "{bad:?} should be refused");
    }
}

#[test]
fn group_name_edge_cases() {
    assert_eq!(check_group_name("  ok  ").unwrap(), "ok");
    assert!(check_group_name(&"a".repeat(32)).is_ok());
    assert!(check_group_name(&"a".repeat(33)).is_err());
    assert!(check_group_name(&"\u{e4}".repeat(3)).is_err());
    assert!(check_group_name("a b").is_err());
    assert!(check_group_name("a\tb").is_err());
    assert!(check_group_name("\u{200b}").is_err());
    assert!(check_group_name("-").is_ok());
    assert_eq!(check_group_name("LIST"), Err(NameError::Reserved));
    assert_eq!(check_group_name(" Info "), Err(NameError::Reserved));
    assert_eq!(check_group_name("l\u{131}st"), Err(NameError::Invalid));
}

#[test]
fn value_edge_cases() {
    assert_eq!(check_value(" on ").unwrap(), "on");
    assert!(check_value(&"1".repeat(32)).is_ok());
    assert!(check_value(&"1".repeat(33)).is_err());
    assert!(check_value("a\u{0}b").is_err());
    assert!(check_value("a\nb").is_err());
    assert!(check_value(&"\u{1f600}".repeat(32)).is_ok());
}

#[test]
fn parse_blocks_edge_cases() {
    assert_eq!(parse_blocks("").unwrap(), Vec::<String>::new());
    assert_eq!(parse_blocks(" , ,, ").unwrap(), Vec::<String>::new());
    assert_eq!(
        parse_blocks("a,a A #a\t#A").unwrap(),
        ["minecraft:a", "#minecraft:a"]
    );
    let many: Vec<String> = (0..MAX_CREATE_BLOCKS).map(|i| format!("b{i}")).collect();
    assert_eq!(
        parse_blocks(&many.join(" ")).unwrap().len(),
        MAX_CREATE_BLOCKS
    );
    let too: Vec<String> = (0..=MAX_CREATE_BLOCKS).map(|i| format!("b{i}")).collect();
    assert_eq!(parse_blocks(&too.join(" ")), Err(BlocksError::TooMany));
    let dup = vec!["same"; 1000].join(" ");
    assert_eq!(parse_blocks(&dup).unwrap().len(), 1);
    assert_eq!(
        parse_blocks("ok bad!"),
        Err(BlocksError::Invalid("bad!".to_owned()))
    );
}

#[test]
fn page_of_edge_cases() {
    let items: Vec<u32> = (0..25).collect();
    assert_eq!(page_of(&items, i64::MIN).unwrap().1, 1);
    assert_eq!(page_of(&items, 0).unwrap().1, 1);
    assert_eq!(page_of(&items, 3).unwrap().0.len(), 5);
    assert_eq!(page_of(&items, 4).unwrap_err(), 3);
    assert_eq!(page_of(&items, i64::MAX).unwrap_err(), 3);
    let none: [u32; 0] = [];
    assert_eq!(page_of(&none, 1).unwrap(), (&[][..], 1, 1));
    assert_eq!(page_of(&none, 2).unwrap_err(), 1);
    let ten: Vec<u32> = (0..10).collect();
    assert_eq!(page_of(&ten, 1).unwrap().2, 1);
    assert_eq!(page_of(&ten, 2).unwrap_err(), 1);
}

#[test]
fn shorten_and_join_edge_cases() {
    assert_eq!(shorten("", 5), "");
    assert_eq!(shorten("abcdef", 5), "ab...");
    assert_eq!(shorten("abcde", 5), "abcde");
    assert_eq!(shorten("a\r\nb", 10), "a  b");
    assert!(shorten("abcdef", 3).chars().count() <= 6);
    assert!(shorten("abcdef", 0).chars().count() <= 3);
    assert_eq!(join_capped(&[], 5, 10), "");
    let items: Vec<String> = (0..20).map(|i| format!("item{i}")).collect();
    let j = join_capped(&items, 3, 200);
    assert_eq!(j, "item0, item1, item2 ... (+17)");
    assert!(join_capped(&items, 20, 10).chars().count() <= 10);
}

#[test]
fn complete_edge_cases() {
    let all = vec![
        "minecraft:stone".to_owned(),
        "#minecraft:logs".to_owned(),
        "mod:Stone_Brick".to_owned(),
        String::new(),
        "weird".to_owned(),
    ];
    assert_eq!(complete("", all.clone()).len(), 4);
    assert_eq!(complete("#", all.clone()), ["#minecraft:logs"]);
    assert_eq!(complete("#log", all.clone()), ["#minecraft:logs"]);
    assert_eq!(
        complete("STONE", all.clone()),
        ["minecraft:stone", "mod:Stone_Brick"]
    );
    assert_eq!(complete("  mod:", all.clone()), ["mod:Stone_Brick"]);
    assert!(complete("zzz", all.clone()).is_empty());
    assert!(complete("\u{1f600}", all.clone()).is_empty());
    assert!(complete("\u{0}", all).is_empty());
    let many: Vec<String> = (0..1000).map(|i| format!("minecraft:b{i}")).collect();
    assert_eq!(complete("b", many).len(), MAX_SUGGESTIONS);
}

#[test]
fn value_suggestions_cover_every_setting_key() {
    for key in SETTING_KEYS {
        assert!(!value_suggestions(key).is_empty(), "{key}");
        assert!(!value_suggestions(&key.to_uppercase()).is_empty(), "{key}");
        for v in value_suggestions(key) {
            let mut s = Settings::default();
            assert!(parse_settings_value(&mut s, key, &v).is_ok(), "{key}={v}");
        }
    }
    assert!(value_suggestions("nope").is_empty());
    assert!(value_suggestions("").is_empty());
    assert!(!value_suggestions("decreaseDurability").is_empty());
}

#[test]
fn resolve_key_edge_cases() {
    assert_eq!(resolve_key("  MAXCHAIN  "), Some("maxChain"));
    assert_eq!(resolve_key(""), None);
    assert_eq!(resolve_key("max chain"), None);
    assert_eq!(resolve_key("\u{212a}"), None);
    for k in SETTING_KEYS {
        assert_eq!(resolve_key(k), canonical_key(k));
    }
    assert_eq!(
        resolve_key("decreasedurability"),
        canonical_key("decreasedurability")
    );
}

#[test]
fn coords_and_hold_edge_cases() {
    assert!(parse_coords(Some(0), Some(0), Some(0)).is_ok());
    assert!(parse_coords(Some(30_000_000), Some(2048), Some(-30_000_000)).is_ok());
    assert!(parse_coords(Some(30_000_001), Some(0), Some(0)).is_err());
    assert!(parse_coords(Some(0), Some(-2049), Some(0)).is_err());
    assert!(parse_coords(Some(i64::MIN), Some(0), Some(0)).is_err());
    assert!(parse_coords(None, Some(0), Some(0)).is_err());
    assert!(parse_hold(Some("stone"), None).is_ok());
    assert!(parse_hold(Some("#logs"), None).is_err());
    assert!(parse_hold(None, None).is_err());
    assert!(parse_hold(Some("stone"), Some(0)).is_err());
    assert!(parse_hold(Some("stone"), Some(65)).is_err());
    assert!(parse_hold(Some("stone"), Some(i64::MIN)).is_err());
    assert_eq!(parse_hold(Some("stone"), Some(64)).unwrap().1, 64);
}

#[test]
fn within_reach_edge_cases() {
    assert!(within_reach((0.0, 0.0, 0.0), (0, 0, 0), 0.0));
    assert!(!within_reach((f64::NAN, 0.0, 0.0), (0, 0, 0), 128.0));
    assert!(!within_reach((f64::INFINITY, 0.0, 0.0), (0, 0, 0), 128.0));
    assert!(within_reach((0.0, 0.0, 0.0), (128, 0, 0), 128.0));
    assert!(!within_reach((0.0, 0.0, 0.0), (129, 0, 0), 128.0));
    assert!(!within_reach(
        (0.0, 0.0, 0.0),
        (i32::MAX, i32::MAX, i32::MAX),
        128.0
    ));
}

#[test]
fn help_table_is_consistent() {
    for e in HELP {
        assert!(e.usage.starts_with("/veinminer"), "{}", e.usage);
        assert!(!e.en.is_empty() && !e.de.is_empty());
        assert!(!e.en.ends_with('.') && !e.de.ends_with('.'), "{}", e.usage);
        assert!(
            crate::PERMISSIONS.iter().any(|(n, _)| *n == e.node),
            "{}",
            e.node
        );
        assert_ne!(e.en, e.de);
    }
    let all = visible_help(HELP, true, &|_| true);
    assert_eq!(all.len(), HELP.iter().filter(|e| !e.player_only).count());
}

#[test]
fn help_for_a_non_player_sender_without_permissions_shows_nothing() {
    // `/execute as <entity>` runs without a player but still has no permissions.
    assert!(visible_help(HELP, true, &|_| false).is_empty());
}

// ---- commands: execute() against a small recording control ----

mod exec {
    use std::sync::Mutex;

    use soulshale_plugin::abi::Uuid;

    use crate::commands::*;
    use crate::control::{Control, DebugReq, GroupList, Info, Layer, ReloadReport};
    use crate::model::{Group, SettingError};
    use crate::presets::Preset;
    use crate::rules::Resolved;

    #[derive(Default)]
    pub struct Mock {
        pub calls: Mutex<Vec<String>>,
        pub groups: Vec<Group>,
        pub blocks: Vec<String>,
    }

    impl Mock {
        fn log(&self, s: String) {
            self.calls.lock().unwrap().push(s);
        }
        pub fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Control for Mock {
        fn reload(&self) -> Result<ReloadReport, Vec<String>> {
            self.log("reload".into());
            Ok(ReloadReport::default())
        }
        fn info(&self) -> Info {
            Info::default()
        }
        fn toggle_enabled(&self) -> bool {
            self.log("toggle".into());
            true
        }
        fn set_player_enabled(&self, p: Uuid, on: bool) {
            self.log(format!("player {} {on}", p.to_u128()));
        }
        fn player_enabled(&self, _: Uuid) -> bool {
            true
        }
        fn set_preview(&self, p: Uuid, on: bool) {
            self.log(format!("preview {} {on}", p.to_u128()));
        }
        fn setting(&self, _: Layer, key: &str) -> Option<String> {
            Some(format!("v-{key}"))
        }
        fn set_setting(&self, l: Layer, k: &str, v: &str) -> Result<String, SettingError> {
            self.log(format!("set {l:?} {k} {v}"));
            Ok(v.to_owned())
        }
        fn set_allow_client_groups(&self, on: bool) {
            self.log(format!("allow {on}"));
        }
        fn set_enchant_max_level(&self, l: u32) -> Result<(), String> {
            self.log(format!("maxlevel {l}"));
            Ok(())
        }
        fn blocks(&self) -> Vec<String> {
            self.blocks.clone()
        }
        fn add_block(&self, s: &str) -> Result<(), String> {
            self.log(format!("add {s}"));
            Ok(())
        }
        fn remove_block(&self, s: &str) -> Result<(), String> {
            self.log(format!("remove {s}"));
            Ok(())
        }
        fn groups(&self) -> Vec<Group> {
            self.groups.clone()
        }
        fn group(&self, name: &str) -> Option<Group> {
            self.groups
                .iter()
                .find(|g| g.name.eq_ignore_ascii_case(name))
                .cloned()
        }
        fn create_group(&self, n: &str, b: &[String]) -> Result<(), String> {
            self.log(format!("create {n} {}", b.len()));
            Ok(())
        }
        fn delete_group(&self, n: &str) -> Result<(), String> {
            self.log(format!("delete {n}"));
            Ok(())
        }
        fn group_add(&self, n: &str, _: GroupList, s: &str) -> Result<(), String> {
            self.log(format!("gadd {n} {s}"));
            Ok(())
        }
        fn group_remove(&self, n: &str, _: GroupList, s: &str) -> Result<(), String> {
            self.log(format!("gremove {n} {s}"));
            Ok(())
        }
        fn group_override(&self, n: &str, k: &str, v: Option<&str>) -> Result<(), SettingError> {
            self.log(format!("override {n} {k} {v:?}"));
            Ok(())
        }
        fn presets(&self) -> Vec<Preset> {
            Vec::new()
        }
        fn apply_preset(&self, n: &str) -> Result<Vec<String>, String> {
            self.log(format!("preset {n}"));
            Ok(Vec::new())
        }
        fn enchant_give(&self, p: Uuid, l: u32) -> Result<(), String> {
            self.log(format!("give {} {l}", p.to_u128()));
            Ok(())
        }
        fn enchant_remove(&self, p: Uuid) -> Result<(), String> {
            self.log(format!("unmark {}", p.to_u128()));
            Ok(())
        }
        fn explain(&self, _: &str, _: Option<&str>) -> Option<Resolved> {
            None
        }
        fn suggest_blocks(&self) -> Vec<String> {
            Vec::new()
        }
        fn suggest_items(&self) -> Vec<String> {
            Vec::new()
        }
        fn language(&self) -> String {
            "en".to_owned()
        }
        fn debug(&self, r: DebugReq, _: Option<Uuid>) -> Result<(), String> {
            self.log(format!("debug {}", r.player().to_u128()));
            Ok(())
        }
    }

    pub fn run(
        m: &Mock,
        sender: Option<Uuid>,
        allowed: &dyn Fn(&str) -> bool,
        action: Action,
        args: Args,
    ) -> Reply {
        let name_of = |u: Uuid| format!("P{}", u.to_u128());
        let req = Req {
            sender,
            allowed,
            name_of: &name_of,
            args,
        };
        execute(m, &req, action)
    }

    pub fn op(m: &Mock, sender: Option<Uuid>, action: Action, args: Args) -> Reply {
        run(m, sender, &|_| true, action, args)
    }
}

fn args() -> Args {
    Args::default()
}

fn txt(s: &str) -> Option<String> {
    Some(s.to_owned())
}

#[test]
fn exec_every_action_with_no_arguments_never_panics_and_never_mutates() {
    let m = exec::Mock::default();
    for &action in Action::ALL {
        for sender in [None, Some(soulshale_plugin::abi::Uuid::from_u128(1))] {
            let r = exec::op(&m, sender, action, args());
            for line in &r.lines {
                assert!(!line.contains('\u{0}'));
            }
        }
    }
    let calls = m.calls();
    // Only argument-free actions may reach the control.
    for c in &calls {
        assert!(
            c.starts_with("toggle")
                || c.starts_with("reload")
                || c.starts_with("player ")
                || c.starts_with("preview "),
            "unexpected call without arguments: {c}"
        );
    }
}

#[test]
fn exec_garbage_arguments_are_refused_before_the_control() {
    let m = exec::Mock {
        groups: vec![Group {
            name: "g".into(),
            ..Group::default()
        }],
        ..exec::Mock::default()
    };
    let garbage = [
        "",
        " ",
        "\t",
        "\u{0}",
        "<red>",
        "\\",
        "{}",
        "\u{202e}x",
        "\u{1f600}",
        "\u{200b}",
        &"z".repeat(10_000),
    ];
    for g in garbage {
        for action in [
            Action::BlocksAdd,
            Action::BlocksRemove,
            Action::GroupsCreate,
            Action::GroupsDelete,
            Action::GroupsInfo,
            Action::GroupsAddBlock,
            Action::GroupsAddTool,
            Action::GroupsOverride,
            Action::GroupsUnset,
            Action::SettingSet,
            Action::SettingGet,
            Action::ClientOverrideSet,
        ] {
            let a = Args {
                name: txt(g),
                block: txt(g),
                tool: txt(g),
                blocks: txt(g),
                setting: txt(g),
                value: txt(g),
                ..args()
            };
            let r = exec::op(&m, None, action, a);
            assert_eq!(r.code, 0, "{action:?} accepted {g:?}");
            assert!(!r.lines.is_empty());
            for line in &r.lines {
                assert!(line.chars().count() < 600, "{action:?}: reply too long");
            }
        }
    }
    assert!(m.calls().is_empty(), "{:?}", m.calls());
}

#[test]
fn exec_preset_names_are_checked_for_shape() {
    let m = exec::Mock::default();
    for bad in ["", " ", "\u{0}", "a\nb", &"p".repeat(33)] {
        let a = Args {
            name: txt(bad),
            ..args()
        };
        assert_eq!(
            exec::op(&m, None, Action::PresetApply, a).code,
            0,
            "{bad:?}"
        );
    }
    assert!(m.calls().is_empty());
}

#[test]
fn exec_permission_denied_wins_over_bad_arguments() {
    let m = exec::Mock::default();
    for &action in Action::ALL {
        if action == Action::Help {
            continue;
        }
        let r = exec::run(&m, None, &|_| false, action, args());
        assert_eq!(r.code, 0, "{action:?}");
        assert!(r.lines[0].contains(action.node()), "{action:?}");
    }
    assert!(m.calls().is_empty());
}

#[test]
fn exec_player_toggles_need_a_player_and_a_value() {
    let m = exec::Mock::default();
    let on = Args {
        state: Some(true),
        ..args()
    };
    for action in [Action::PlayerToggle, Action::PreviewToggle] {
        let r = exec::op(&m, None, action, on.clone());
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("Only players"), "{:?}", r.lines);
        let uuid = soulshale_plugin::abi::Uuid::from_u128(5);
        let r = exec::op(&m, Some(uuid), action, args());
        assert_eq!(r.code, 0);
        let r = exec::op(&m, Some(uuid), action, on.clone());
        assert_eq!(r.code, 1);
    }
    assert_eq!(m.calls().len(), 2);
}

#[test]
fn exec_enchant_levels_and_unknown_players() {
    let m = exec::Mock::default();
    let uuid = soulshale_plugin::abi::Uuid::from_u128(9);
    let give = |level: Option<i64>, players: Vec<soulshale_plugin::abi::Uuid>| Args {
        level,
        players,
        player_text: txt("Nobody\u{0}<x>"),
        ..args()
    };
    for bad in [0, -1, 256, i64::MIN, i64::MAX] {
        let r = exec::op(&m, None, Action::EnchantGive, give(Some(bad), vec![uuid]));
        assert_eq!(r.code, 0, "{bad}");
        let r = exec::op(&m, None, Action::EnchantMaxLevel, give(Some(bad), vec![]));
        assert_eq!(r.code, 0, "{bad}");
    }
    assert!(m.calls().is_empty());
    let r = exec::op(&m, None, Action::EnchantGive, give(Some(1), vec![]));
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("was not found"), "{:?}", r.lines);
    assert!(!r.lines[0].contains('\u{0}'));
    let r = exec::op(&m, None, Action::EnchantRemove, give(None, vec![]));
    assert_eq!(r.code, 0);
    assert_eq!(
        exec::op(&m, None, Action::EnchantGive, give(None, vec![uuid])).code,
        1
    );
    assert_eq!(m.calls(), ["give 9 1"]);
    // 255 and 1 are the limits.
    assert_eq!(
        exec::op(&m, None, Action::EnchantMaxLevel, give(Some(255), vec![])).code,
        1
    );
    assert_eq!(
        exec::op(&m, None, Action::EnchantMaxLevel, give(Some(1), vec![])).code,
        1
    );
}

#[test]
fn exec_selector_matching_many_players_is_capped() {
    let m = exec::Mock::default();
    let players: Vec<_> = (0..500)
        .map(soulshale_plugin::abi::Uuid::from_u128)
        .collect();
    let r = exec::op(&m, None, Action::EnchantGive, Args { players, ..args() });
    assert_eq!(r.lines.len(), PAGE_SIZE);
    assert_eq!(m.calls().len(), PAGE_SIZE);
}

#[test]
fn exec_pages_out_of_range_are_refused_politely() {
    let m = exec::Mock {
        blocks: (0..25).map(|i| format!("minecraft:b{i}")).collect(),
        ..exec::Mock::default()
    };
    for page in [4, 100_000, i64::MAX] {
        let r = exec::op(
            &m,
            None,
            Action::BlocksList,
            Args {
                page: Some(page),
                ..args()
            },
        );
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("3 page"), "{:?}", r.lines);
    }
    for page in [0, -5, i64::MIN, 1] {
        let r = exec::op(
            &m,
            None,
            Action::BlocksList,
            Args {
                page: Some(page),
                ..args()
            },
        );
        assert_eq!(r.code, 1, "{page}");
        assert_eq!(r.lines.len(), 1 + PAGE_SIZE + 1);
    }
}

#[test]
fn exec_debug_with_bad_coordinates_does_not_claim_a_1_to_255_range() {
    let m = exec::Mock::default();
    let r = exec::op(
        &m,
        None,
        Action::DebugBreak,
        Args {
            players: vec![soulshale_plugin::abi::Uuid::from_u128(1)],
            x: Some(i64::MAX),
            y: Some(0),
            z: Some(0),
            ..args()
        },
    );
    assert_eq!(r.code, 0);
    assert!(!r.lines[0].contains("255"), "{:?}", r.lines);
    assert!(m.calls().is_empty());
}

#[test]
fn exec_german_replies_have_no_english_leftovers() {
    for &m in Msg::ALL {
        let de = template(Lang::De, m);
        for word in [
            "Only players",
            "You do not have",
            "was not found",
            "Invalid ",
        ] {
            assert!(!de.contains(word), "{m:?}: {de}");
        }
    }
}
